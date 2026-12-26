//! Conservative Pawn formatter.
//!
//! This is the formatter slice of Biome parity: indentation from brace depth,
//! trailing whitespace, blank-line hygiene and `#include` ordering. It is
//! deliberately line-based and conservative:
//!
//! * preprocessor lines stay at column 0;
//! * block comments and multi-line strings are left alone;
//! * the rest of a statement that spans lines (open parentheses, a trailing operator or `\`)
//!   keeps its original indentation;
//! * semicolons are optional, as in the language: `if (x) return` ends with its line;
//! * no token re-spacing is attempted, so semantics cannot change.
//!
//! `zplint fmt --check` reports files that would change; `--write` applies the
//! result. The formatter is idempotent and tested on the official corpus.

use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::engine::{decode_source, encode_source};

pub fn format_source(src: &str) -> String {
    let mut lines: Vec<String> = src
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .split('\n')
        .map(str::to_string)
        .collect();
    // `split` leaves a trailing empty element for a file ending in `\n`.
    let trailing_newline = lines.last().is_some_and(|l| l.is_empty());
    if trailing_newline {
        lines.pop();
    }

    sort_leading_includes(&mut lines);

    let esc = if src.contains(r"#pragma ctrlchar '\'") { '\\' } else { '^' };
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    let mut scan = Scan::default();
    let mut layout = Layout::default();
    // The layout at every open `#if`: each branch starts from there, so two branches that open
    // the same function count as one brace.
    let mut branches: Vec<Layout> = Vec::new();
    let mut continuation = false;
    // The body of a multi-line `#define` is not part of the code around it.
    let mut in_macro = false;

    for raw in &lines {
        let trimmed_end = raw.trim_end();
        let trimmed_start = trimmed_end.trim_start();

        if trimmed_start.is_empty() {
            out.push(String::new());
            continuation = false;
            continue;
        }

        // Preprocessor directives are never indented.
        if trimmed_start.starts_with('#') && !scan.inside() && !continuation {
            out.push(trimmed_start.to_string());
            let directive = trimmed_start[1..].trim_start();
            if directive.starts_with("if") {
                branches.push(layout.clone());
            } else if directive.starts_with("else") {
                if let Some(before) = branches.last() {
                    layout = before.clone();
                }
            } else if directive.starts_with("endif") {
                branches.pop();
            }
            continuation = trimmed_end.ends_with('\\');
            in_macro = continuation;
            scan.code(trimmed_end, esc);
            scan.string = false;
            continue;
        }

        // Inside a block comment or a multi-line string the indentation is visible, and the
        // rest of an unfinished statement is aligned by hand: keep the line as-is (minus
        // trailing whitespace) but follow its braces.
        let keep = scan.inside() || continuation || layout.unfinished();
        let code = scan.code(trimmed_end, esc);
        if keep {
            out.push(trimmed_end.to_string());
        } else {
            let level = layout.level(code.trim());
            out.push(format!("{}{trimmed_start}", "\t".repeat(level)));
        }
        if !in_macro {
            layout.read(&code);
        }
        continuation = trimmed_end.ends_with('\\');
        in_macro &= continuation;
    }

    // Collapse runs of 3+ blank lines to one blank line.
    let mut compact: Vec<String> = Vec::with_capacity(out.len());
    let mut blanks = 0;
    for line in out {
        if line.is_empty() {
            blanks += 1;
            if blanks > 1 {
                continue;
            }
        } else {
            blanks = 0;
        }
        compact.push(line);
    }

    let mut text = compact.join("\n");
    if trailing_newline || !text.is_empty() {
        text.push('\n');
    }
    text
}

/// `format_source` with the line endings the source already uses.
pub fn format_keeping_eol(src: &str) -> String {
    let formatted = format_source(src);
    if src.contains("\r\n") {
        formatted.replace('\n', "\r\n")
    } else {
        formatted
    }
}

/// Sort the leading `#include` block: `<amxmodx>` first, then alphabetical.
/// Only a contiguous block at the top of the file is touched.
fn sort_leading_includes(lines: &mut Vec<String>) {
    let start = lines.iter().position(|l| {
        let t = l.trim();
        !t.is_empty() && !t.starts_with("//") && !t.starts_with("/*") && !t.starts_with('*')
    });
    let Some(start) = start else { return };
    if !lines[start].trim_start().starts_with("#include") {
        return;
    }
    let mut end = start;
    let mut includes: Vec<String> = Vec::new();
    // Only a contiguous run of `#include` lines is sorted; a comment or blank
    // line in the middle may be a deliberate grouping, so it ends the run.
    while end < lines.len() && lines[end].trim_start().starts_with("#include") {
        includes.push(lines[end].trim().to_string());
        end += 1;
    }
    if includes.len() < 2 {
        return;
    }
    includes.sort_by_key(|l| {
        let name = l
            .trim_start_matches("#include")
            .trim()
            .trim_start_matches(['<', '"'])
            .trim_end_matches(['>', '"'])
            .to_lowercase();
        (!name.starts_with("amxmodx"), name)
    });
    lines.splice(start..end, includes);
}

/// What a line leaves open for the next one.
#[derive(Default)]
struct Scan {
    comment: bool,
    string: bool,
}

impl Scan {
    fn inside(&self) -> bool {
        self.comment || self.string
    }

    /// `line` with comments, strings and character literals blanked, so what is left can be
    /// searched for braces and keywords. `esc` is the file's escape character.
    fn code(&mut self, line: &str, esc: char) -> String {
        let mut out = String::with_capacity(line.len());
        let mut in_char = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if self.comment {
                if c == '*' && chars.next_if_eq(&'/').is_some() {
                    self.comment = false;
                }
                out.push(' ');
            } else if self.string || in_char {
                let quote = if in_char { '\'' } else { '"' };
                if c == esc {
                    chars.next();
                } else if c == quote {
                    (self.string, in_char) = (false, false);
                }
                // Not a blank: `case "x"` and `x = "y"` still hold a statement here.
                out.push('_');
            } else if c == '/' && chars.peek() == Some(&'/') {
                break;
            } else if c == '/' && chars.next_if_eq(&'*').is_some() {
                self.comment = true;
                out.push(' ');
            } else {
                match c {
                    '"' => self.string = true,
                    '\'' => in_char = true,
                    _ => {}
                }
                out.push(if matches!(c, '"' | '\'') { '_' } else { c });
            }
        }
        // Only a trailing `\` carries a string to the next line; without it the quote is a typo.
        self.string &= line.ends_with('\\');
        out
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// `{`, until its `}`.
    Block,
    If,
    Do,
    /// The body of a `do` ended and its `while (...)` is still to come.
    DoTail,
    /// `else`, a loop, `switch` or a function: a header with one body.
    Other,
}

/// The blocks and headers that are open at some point of the file, each with the indentation of
/// the line it is on.
#[derive(Clone, Default)]
struct Layout {
    open: Vec<(Kind, usize)>,
    /// `open` as it was before the last statement ended, where an `else` finds its `if`.
    before_end: Vec<(Kind, usize)>,
    /// Depth of `(` and `[`.
    parens: usize,
    /// `parens` belongs to the condition of a header, not to a statement.
    condition: bool,
    /// The last line ended in a binary operator or `\`.
    operator: bool,
}

impl Layout {
    /// The statement of the last line goes on in the next one.
    fn unfinished(&self) -> bool {
        self.parens > 0 || self.operator
    }

    fn inner(&self) -> usize {
        self.open.last().map_or(0, |(kind, at)| if *kind == Kind::DoTail { *at } else { at + 1 })
    }

    fn block(&self) -> usize {
        self.open.iter().rfind(|(kind, _)| *kind == Kind::Block).map_or(0, |(_, at)| *at)
    }

    /// The `if` that an `else` here belongs to.
    fn if_of_else(&self) -> Option<usize> {
        self.before_end.iter().rposition(|(kind, _)| *kind == Kind::If)
    }

    /// Indentation of a line that starts a statement or closes a block.
    fn level(&self, code: &str) -> usize {
        if code.starts_with('}') || is_label(code) {
            return self.block();
        }
        if keyword(code, "else").is_some()
            && let Some(i) = self.if_of_else()
        {
            return self.before_end[i].1;
        }
        match self.open.last() {
            // The braces of a body line up with its header.
            Some((kind, at)) if *kind != Kind::Block && code.starts_with('{') => *at,
            _ => self.inner(),
        }
    }

    /// Ends the current statement, and with it every header it was the body of.
    fn end_statement(&mut self) {
        self.before_end.clone_from(&self.open);
        while let Some((kind, at)) = self.open.last().copied() {
            match kind {
                Kind::Block | Kind::DoTail => break,
                Kind::Do => {
                    self.open.pop();
                    self.open.push((Kind::DoTail, at));
                    break;
                }
                Kind::If | Kind::Other => {
                    self.open.pop();
                }
            }
        }
    }

    /// Follows the blocks, headers and statements of one line.
    fn read(&mut self, code: &str) {
        let mut level = self.level(code.trim());
        let mut rest = code.trim();
        let mut in_statement = self.unfinished();
        self.operator = false;
        if !in_statement && is_label(rest) {
            // `case 1: if (x)` holds a statement of its own.
            let body = rest.find(':').map_or("", |i| rest[i + 1..].trim_start());
            level += usize::from(!body.is_empty());
            rest = body;
        }
        while let Some(c) = rest.chars().next() {
            if !in_statement {
                if let Some(after) = self.header(rest, level) {
                    rest = after;
                    // `if (a) b` ends with `b`; a header alone waits for the next line.
                    if self.parens > 0 {
                        return;
                    }
                    continue;
                }
                in_statement = !matches!(c, '{' | '}' | ';');
            }
            match c {
                '(' | '[' => self.parens += 1,
                ')' | ']' => {
                    self.parens = self.parens.saturating_sub(1);
                    if self.parens == 0 && std::mem::take(&mut self.condition) {
                        in_statement = false; // the header is complete and its body may follow
                    }
                }
                '{' => {
                    let at = match self.open.last() {
                        Some((Kind::Block, at)) => level.max(at + 1),
                        Some((_, at)) => *at,
                        None => level,
                    };
                    self.open.push((Kind::Block, at));
                    in_statement = false;
                }
                '}' => {
                    if let Some(i) = self.open.iter().rposition(|(kind, _)| *kind == Kind::Block) {
                        self.open.truncate(i);
                    }
                    self.end_statement();
                    in_statement = false;
                }
                ';' if self.parens == 0 => {
                    self.end_statement();
                    in_statement = false;
                }
                _ => {}
            }
            rest = rest[c.len_utf8()..].trim_start();
        }
        if in_statement && self.parens == 0 {
            let line = code.trim_end();
            self.operator = line.ends_with(['+', '-', '*', '/', '|', '&', '?', '\\']) && !line.ends_with("++") && !line.ends_with("--");
            if !self.operator {
                self.end_statement();
            }
            // `stock f(x)` over a single statement: Pawn does not ask for braces there either.
            let function = keyword(code.trim_start(), "public").or_else(|| keyword(code.trim_start(), "stock"));
            if self.open.is_empty() && line.ends_with(')') && function.is_some_and(|f| !f.contains('=')) {
                self.open.push((Kind::Other, 0));
            }
        }
    }

    /// Opens the header `rest` starts with and returns what follows it.
    fn header<'a>(&mut self, rest: &'a str, level: usize) -> Option<&'a str> {
        if let Some(after) = keyword(rest, "else") {
            if let Some(i) = self.if_of_else() {
                self.open.clone_from(&self.before_end);
                self.open.truncate(i);
            }
            self.open.push((Kind::Other, level));
            return Some(after);
        }
        if let Some(after) = keyword(rest, "do") {
            self.open.push((Kind::Do, level));
            return Some(after);
        }
        let (word, after) = ["if", "for", "while", "switch"].iter().find_map(|w| Some((*w, keyword(rest, w)?)))?;
        if !after.starts_with('(') {
            return None;
        }
        if word == "while" && self.open.last().is_some_and(|(kind, _)| *kind == Kind::DoTail) {
            self.open.pop();
            return Some(after); // `(...)` is read as the last statement of the loop
        }
        self.open.push((if word == "if" { Kind::If } else { Kind::Other }, level));
        let mut depth = 0usize;
        for (i, c) in after.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                return Some(after[i + 1..].trim_start());
            }
        }
        (self.parens, self.condition) = (depth, true);
        Some("")
    }
}

/// What follows `word` when `code` starts with it as a whole word: `do_damage()` is no `do`.
fn keyword<'a>(code: &'a str, word: &str) -> Option<&'a str> {
    let rest = code.strip_prefix(word)?;
    let whole = !rest.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '_' | '@' | ':'));
    whole.then(|| rest.trim_start())
}

fn is_label(code: &str) -> bool {
    keyword(code, "case").is_some()
        || code.strip_prefix("default").is_some_and(|rest| rest.trim_start().starts_with(':'))
        || (code.ends_with(':') && !code.starts_with("::") && !code.contains(" ? "))
}

pub fn run(root: &Path, cfg: &Config, files: Vec<PathBuf>, check: bool, write: bool) -> i32 {
    let sma_files = if files.is_empty() {
        crate::discover::discover_files(root, &cfg.paths, &cfg.exclude)
    } else {
        crate::discover::resolve_input_files(root, &files, &cfg.exclude)
    };
    if sma_files.is_empty() {
        eprintln!("No .sma files found");
        return 0;
    }

    let mut changed = 0usize;
    let mut failed = 0usize;
    for path in &sma_files {
        let (src, utf8) = match std::fs::read(path) {
            Ok(bytes) => decode_source(bytes),
            Err(e) => {
                failed += 1;
                eprintln!("  x could not read {}: {}", path.display(), e);
                continue;
            }
        };
        let formatted = format_keeping_eol(&src);
        if formatted == src {
            continue;
        }
        if write {
            if let Err(e) = std::fs::write(path, encode_source(&formatted, utf8)) {
                failed += 1;
                eprintln!("  x could not reformat {}: {}", path.display(), e);
                continue;
            }
            changed += 1;
            eprintln!("  v reformatted {}", path.display());
        } else {
            changed += 1;
            eprintln!("  x would reformat {}", path.display());
        }
    }

    if failed > 0 {
        eprintln!("\n{} file(s) could not be reformatted", failed);
        return 1;
    }
    if changed == 0 {
        eprintln!("No formatting changes");
    } else if write {
        eprintln!("\n{} file(s) reformatted", changed);
    } else if check {
        eprintln!(
            "\n{} file(s) would be reformatted (run with --write)",
            changed
        );
    }
    if changed > 0 && !write { 1 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indents_braces_and_preserves_semantics() {
        let src = "public f()\n{\nnew x = 1\nif (x)\n{\nreturn x\n}\n}\n";
        let out = format_source(src);
        assert_eq!(
            out,
            "public f()\n{\n\tnew x = 1\n\tif (x)\n\t{\n\t\treturn x\n\t}\n}\n"
        );
        assert_eq!(format_source(&out), out, "idempotent");
    }

    /// Formats `src` and checks that only leading whitespace moved and a second run agrees.
    #[track_caller]
    fn check(src: &str, expected: &str) {
        let out = format_source(src);
        assert_eq!(out, expected, "\n--- got ---\n{out}\n--- expected ---\n{expected}");
        assert_eq!(format_source(&out), out, "idempotent");
        let text = |s: &str| s.lines().map(|l| l.trim().to_string()).collect::<Vec<_>>();
        assert_eq!(text(src), text(&out), "only indentation may change");
    }

    /// `check` for code that is already well indented; it must also be rebuilt from nothing.
    #[track_caller]
    fn check_stable(src: &str) {
        check(src, src);
        let flat: String = src.lines().map(|l| format!("{}\n", l.trim_start())).collect();
        check(&flat, src);
    }

    #[test]
    fn statements_without_semicolons_end_with_their_line() {
        check_stable(concat!(
            "public fire(id)\n{\n",
            "\tif (!is_user_alive(id)) return\n",
            "\tdo_damage(id)\n",
            "\tdownload_map()\n",
            "\telsewhere(id)\n",
            "\tfor (new i = 0; i < 3; i++) hit(i)\n",
            "\twhile (x) x--\n",
            "\tif (x) x = 1\n",
            "\telse if (y) x = 2\n",
            "\telse x = 3\n",
            "\treturn x\n}\n",
        ));
    }

    #[test]
    fn bodies_without_braces_are_indented_once_per_header() {
        check_stable(concat!(
            "stock first(id)\n\treturn id\n\n",
            "public f(id)\n{\n",
            "\tif (id) // why\n",
            "\t\t// because\n",
            "\t\tx = 1\n",
            "\telse\n",
            "\t\tx = 2\n",
            "\tfor (new i = 0; i < 3; i++)\n",
            "\t\tif (i)\n",
            "\t\t{\n",
            "\t\t\thit(i)\n",
            "\t\t}\n",
            "\t\telse\n",
            "\t\t\tmiss(i)\n",
            "\tdone()\n}\n",
        ));
    }

    #[test]
    fn a_do_loop_ends_at_its_while() {
        check_stable(concat!(
            "public f()\n{\n",
            "\tdo\n\t{\n\t\tx++\n\t}\n\twhile (x < 3)\n",
            "\tdo {\n\t\tx++\n\t} while (x < 6)\n",
            "\tdo\n\t\tx++\n\twhile (x < 9)\n",
            "\tdone()\n}\n",
        ));
    }

    #[test]
    fn braces_in_strings_chars_and_comments_do_not_count() {
        check_stable("public f()\n{\n\tnew a[] = \"x^\" { y\"\n\tnew b = '{'\n\tnew c = '^''\n\tg() // {\n\t/* { */ g()\n\tnew d[] = \"c:\\\"\n\tg()\n}\n");
        check_stable("#pragma ctrlchar '\\'\npublic f()\n{\n\tnew a[] = \"x\\\" { y^\"\n\tg()\n}\n");
        check_stable("public f()\n{\n\tif (x) { // open\n\t\tg()\n\t}\n\tg()\n}\n");
    }

    #[test]
    fn the_rest_of_an_open_statement_keeps_its_alignment() {
        let src = concat!(
            "public f()\n{\n",
            "\tclient_print(id, print_chat,\n\t             \"%s\",\n\t             name)\n",
            "\tnew x = one +\n\t        two\n",
            "\tif (one &&\n\t    two)\n\t\tg()\n",
            "\tif (one &&\n\t    two) {\n\t\tg()\n\t}\n",
            "\tx++\n\tg()\n}\n",
        );
        check(src, src);
    }

    #[test]
    fn both_sides_of_an_if_directive_may_open_the_same_block() {
        check_stable(concat!(
            "#if AMXX_VERSION_NUM < 183\npublic client_disconnect(id)\n{\n",
            "#else\npublic client_disconnected(id)\n{\n#endif\n",
            "\tg(id)\n}\n\npublic f()\n{\n\tg(1)\n}\n",
        ));
        // The brace of a macro body is not one of the function after it.
        check_stable("#define LOOP(%1) for (;;) { \\\n%1\n\npublic f()\n{\n\tg(1)\n}\n");
    }

    #[test]
    fn switch_cases_and_arrays() {
        check_stable(concat!(
            "new const NAMES[][] =\n{\n\t\"a\",\n\t{ 1, 2 },\n\t{\n\t\t3\n\t}\n}\n\n",
            "enum (+= 10)\n{\n\tONE = 1,\n\tTWO\n}\n\n",
            "public f(x)\n{\n\tswitch (x)\n\t{\n",
            "\tcase 1: g()\n",
            "\tcase 2, 3:\n\t\tg()\n",
            "\tcase 4:\n\t\t{\n\t\t\tg()\n\t\t}\n",
            "\tdefault: g()\n\t}\n\tg()\n}\n",
        ));
    }

    #[test]
    fn sorts_leading_includes_and_trims_trailing_space() {
        let src = "#include <cstrike>   \n#include <amxmodx>\n\npublic f() {}\n";
        let out = format_source(src);
        assert!(out.starts_with("#include <amxmodx>\n#include <cstrike>\n"));
        assert!(!out.contains("   \n"));
    }

    #[test]
    fn leaves_block_comments_and_preprocessor_alone() {
        let src = "/*\n   keep me\n*/\n#if defined X\npublic f() {}\n#endif\n";
        let out = format_source(src);
        assert!(out.contains("   keep me"));
        assert!(out.contains("#if defined X\n"));
    }

    #[test]
    fn keeps_crlf_and_windows_1252_when_writing() {
        let dir = std::env::temp_dir().join(format!("zplint_fmt_1252_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.sma");
        // 0xE9 is "é" in Windows-1252 and not valid UTF-8 on its own.
        let src = b"// Fun\xe7\xe3o do caf\xe9\r\npublic f()\r\n{\r\nreturn 1\r\n}\r\n";
        std::fs::write(&file, src).unwrap();

        assert_eq!(run(&dir, &Config::default(), vec![file.clone()], false, true), 0);
        let expected = b"// Fun\xe7\xe3o do caf\xe9\r\npublic f()\r\n{\r\n\treturn 1\r\n}\r\n";
        assert_eq!(std::fs::read(&file).unwrap(), expected);

        let src_crlf = "public f()\r\n{\r\n\treturn 1\r\n}\r\n";
        std::fs::write(&file, src_crlf).unwrap();
        assert_eq!(run(&dir, &Config::default(), vec![file.clone()], false, true), 0);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), src_crlf);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn read_failure_is_reported_and_fails_the_run() {
        let dir = std::env::temp_dir().join(format!("zplint_fmt_dir_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // A directory named `*.sma` is discovered as a file; reading it must fail the run
        // instead of being silently skipped as clean.
        std::fs::create_dir_all(dir.join("bad.sma")).unwrap();
        assert_eq!(
            run(&dir, &Config::default(), vec![PathBuf::from("bad.sma")], false, false),
            1
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn write_failure_is_reported_and_fails_the_run() {
        let dir = std::env::temp_dir().join(format!("zplint_fmt_ro_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.sma");
        let src = "public f()\n{\nreturn 1\n}\n";
        std::fs::write(&file, src).unwrap();
        let mut perms = std::fs::metadata(&file).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&file, perms.clone()).unwrap();

        // Root ignores file modes; the check only means something when the OS refuses the write.
        if std::fs::OpenOptions::new().write(true).open(&file).is_err() {
            assert_eq!(run(&dir, &Config::default(), vec![file.clone()], false, true), 1);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), src);
        }
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&file, perms).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
