mod api;
mod api_check;
mod ast_lint;
mod config;
mod detectors;
mod compile_cmd;
mod disasm_cmd;
mod discover;
mod engine;
mod fix;
mod fmt;
mod lsp;
mod output;
mod rule_meta;
mod rules;
mod sema_lint;
mod self_update;
mod watch;

use clap::Parser;
use std::path::PathBuf;
use std::time::Instant;

#[derive(Parser)]
#[command(
    name = "zplint",
    version,
    about = "Lightning-fast linter for ZP5.0 AMXX plugins"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,

    /// Disable automatic self-update check for this run
    #[arg(long, global = true)]
    no_auto_update: bool,

    /// Specific .sma files to lint
    files: Vec<PathBuf>,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Lint .sma files (default)
    Lint {
        files: Vec<PathBuf>,
        /// Run only these rule ids (repeatable, comma-separated, or `all`)
        #[arg(long, value_name = "RULE", value_delimiter = ',')]
        only: Vec<String>,
        /// Skip these rule ids (repeatable, comma-separated, or `all`)
        #[arg(long, value_name = "RULE", value_delimiter = ',')]
        skip: Vec<String>,
        /// Exit with status 1 when only warnings are reported
        #[arg(long)]
        error_on_warnings: bool,
        /// Print at most N diagnostics (0 = unlimited)
        #[arg(long, default_value_t = 0, value_name = "N")]
        max_diagnostics: usize,
        /// Machine-readable JSON report (alias for --reporter=json)
        #[arg(long)]
        json: bool,
        /// Output format
        #[arg(long, value_enum, default_value_t = output::Reporter::Default)]
        reporter: output::Reporter,
        /// Lint only files changed relative to HEAD (or --since)
        #[arg(long, conflicts_with = "staged")]
        changed: bool,
        /// Lint only files staged for the next commit
        #[arg(long)]
        staged: bool,
        /// Base revision for --changed (default: HEAD)
        #[arg(long, value_name = "REV", requires = "changed")]
        since: Option<String>,
    },
    /// Language Server Protocol over stdio (diagnostics, hover, quick fixes)
    Lsp,
    /// Format .sma files (indentation, include order, whitespace)
    Fmt {
        files: Vec<PathBuf>,
        /// Only check; exit 1 when a file would change (default behavior)
        #[arg(long, conflicts_with = "write")]
        check: bool,
        /// Write the formatted result
        #[arg(long)]
        write: bool,
    },
    /// CI mode: read-only, warnings fail the run
    Ci {
        files: Vec<PathBuf>,
        #[arg(long, value_name = "RULE", value_delimiter = ',')]
        only: Vec<String>,
        #[arg(long, value_name = "RULE", value_delimiter = ',')]
        skip: Vec<String>,
        #[arg(long, default_value_t = 0, value_name = "N")]
        max_diagnostics: usize,
        #[arg(long)]
        json: bool,
        #[arg(long, value_enum, default_value_t = output::Reporter::Default)]
        reporter: output::Reporter,
        #[arg(long, conflicts_with = "staged")]
        changed: bool,
        #[arg(long)]
        staged: bool,
        #[arg(long, value_name = "REV", requires = "changed")]
        since: Option<String>,
    },
    /// Print the documentation entry for a rule id
    Explain {
        /// Rule id, e.g. `handle_leak`
        rule: String,
    },
    /// List every rule with its category, severity and description
    Rules {
        /// Machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Watch mode: re-lint on file changes
    Watch {
        /// Files or folders to watch (defaults to `paths` in zplint.toml)
        files: Vec<PathBuf>,
    },
    /// Update zplint to the latest GitHub release
    SelfUpdate {
        /// Only check; exit 1 when a newer release exists
        #[arg(long)]
        check: bool,
        /// Install this exact version instead of the latest (allows downgrade)
        #[arg(long, value_name = "VERSION")]
        version: Option<String>,
    },
    /// Apply auto-fixes (safe fixes by default)
    Fix {
        files: Vec<PathBuf>,
        /// Also apply fixes that change semantics (currently the ZP mode/class
        /// `if (x)` -> `if (x > 0)` rewrites)
        #[arg(long)]
        unsafe_fixes: bool,
    },
    /// Compile a .sma plugin to .amxx
    Compile {
        file: PathBuf,
        /// Output path (defaults to the input with a .amxx extension)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Directory to search for #include files (repeatable)
        #[arg(short = 'i', long = "include")]
        includes: Vec<PathBuf>,
        /// Print the generated assembly before writing the output
        #[arg(long)]
        emit_asm: bool,
    },
    /// Lint the given files twice - once through the regex engine, once through
    /// the zpc parser - and report the parse rate plus every migrated-rule
    /// finding the two paths disagree on
    AstCompare {
        files: Vec<PathBuf>,
    },
    /// Disassemble a compiled .amxx (or raw .amx) plugin
    Disasm {
        file: PathBuf,
        /// Drop addresses and label jump targets, so output is comparable
        /// between builds that differ only in code layout
        #[arg(long)]
        normalised: bool,
    },
}

fn should_auto_update(cli: &Cli) -> bool {
    if cli.no_auto_update {
        return false;
    }
    match &cli.command {
        None
        | Some(Command::Watch { .. })
        | Some(Command::Fix { .. })
        | Some(Command::Fmt { .. })
        | Some(Command::Explain { .. })
        | Some(Command::Compile { .. })
        | Some(Command::AstCompare { .. })
        | Some(Command::Disasm { .. }) => true,
        Some(Command::Lint { json, reporter, .. }) => {
            !*json && *reporter == output::Reporter::Default
        }
        Some(Command::Rules { json }) => !*json,
        Some(Command::Lsp) | Some(Command::Ci { .. }) | Some(Command::SelfUpdate { .. }) => false,
    }
}

/// A mistyped path or rule id would otherwise select nothing and report success.
fn check_arguments(root: &std::path::Path, cli: &Cli) -> Result<(), String> {
    let files = match &cli.command {
        None => &cli.files,
        Some(
            Command::Lint { files, .. }
            | Command::Ci { files, .. }
            | Command::Fmt { files, .. }
            | Command::Fix { files, .. }
            | Command::AstCompare { files },
        ) => files,
        _ => return Ok(()),
    };
    if let Some(path) = discover::missing_inputs(root, files).first() {
        return Err(format!("path not found: {}", path.display()));
    }
    if let Some(Command::Lint { only, skip, .. } | Command::Ci { only, skip, .. }) = &cli.command {
        for (flag, selectors) in [("--only", only), ("--skip", skip)] {
            if let Some(rule) = rule_meta::unknown_selectors(selectors).first() {
                let hints = suggest_rules(rule);
                let hint = if hints.is_empty() {
                    "run `zplint rules` to list every id".to_string()
                } else {
                    format!("did you mean {}?", hints.join(", "))
                };
                return Err(format!("unknown rule '{rule}' in {flag}; {hint}"));
            }
        }
    }
    Ok(())
}

fn main() {
    let cli = Cli::parse();
    let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let cfg = match config::Config::load(&root) {
        Ok(cfg) => cfg,
        // A broken config must not silently turn every rule setting back to defaults in CI.
        // Long-lived editor/watch sessions keep running on defaults instead of dying.
        Err(err) => {
            eprintln!("zplint: invalid {}: {err}", config::CONFIG_FILE);
            if matches!(cli.command, Some(Command::Lsp) | Some(Command::Watch { .. })) {
                config::Config::default()
            } else {
                std::process::exit(2);
            }
        }
    };

    if let Err(msg) = check_arguments(&root, &cli) {
        eprintln!("error: {msg}");
        std::process::exit(2);
    }

    if should_auto_update(&cli) {
        self_update::maybe_auto_update(&cfg.update);
    }

    match cli.command {
        Some(Command::Watch { files }) => {
            std::process::exit(watch::start_watch(&root, &cfg, &files));
        }
        Some(Command::SelfUpdate { check, version }) => {
            match self_update::run(check, version.as_deref()) {
                Ok(0) => {}
                Ok(code) => std::process::exit(code),
                Err(e) => {
                    eprintln!("self-update failed: {e:#}");
                    std::process::exit(2);
                }
            }
        }
        Some(Command::Fix { files, unsafe_fixes }) => {
            let code = run_fix(&root, &cfg, files, unsafe_fixes);
            if code != 0 {
                std::process::exit(code);
            }
        }
        Some(Command::Lint {
            files,
            only,
            skip,
            error_on_warnings,
            max_diagnostics,
            json,
            reporter,
            changed,
            staged,
            since,
        }) => {
            run_lint(
                &root,
                &cfg,
                files,
                LintOptions {
                    only,
                    skip,
                    error_on_warnings,
                    max_diagnostics,
                    reporter: if json { output::Reporter::Json } else { reporter },
                    changed,
                    staged,
                    since,
                    ci: false,
                },
            );
        }
        Some(Command::Lsp) => {
            std::process::exit(lsp::run(&cfg));
        }
        Some(Command::Fmt { files, check, write }) => {
            std::process::exit(fmt::run(&root, &cfg, files, check, write));
        }
        Some(Command::Ci {
            files,
            only,
            skip,
            max_diagnostics,
            json,
            reporter,
            changed,
            staged,
            since,
        }) => {
            run_lint(
                &root,
                &cfg,
                files,
                LintOptions {
                    only,
                    skip,
                    error_on_warnings: true,
                    max_diagnostics,
                    reporter: if json { output::Reporter::Json } else { reporter },
                    changed,
                    staged,
                    since,
                    ci: true,
                },
            );
        }
        Some(Command::Explain { rule }) => {
            std::process::exit(explain(&rule));
        }
        Some(Command::Rules { json }) => {
            std::process::exit(list_rules(json));
        }
        Some(Command::Compile { file, output, includes, emit_asm }) => {
            std::process::exit(compile_cmd::run(&file, output, includes, emit_asm));
        }
        Some(Command::AstCompare { files }) => {
            std::process::exit(run_ast_compare(&root, &cfg, files));
        }
        Some(Command::Disasm { file, normalised }) => {
            std::process::exit(disasm_cmd::run(&file, normalised));
        }
        None => {
            run_lint(&root, &cfg, cli.files, LintOptions::default());
        }
    }
}

#[derive(Default)]
struct LintOptions {
    only: Vec<String>,
    skip: Vec<String>,
    error_on_warnings: bool,
    max_diagnostics: usize,
    reporter: output::Reporter,
    changed: bool,
    staged: bool,
    since: Option<String>,
    ci: bool,
}

fn run_lint(root: &std::path::Path, cfg: &config::Config, files: Vec<PathBuf>, opts: LintOptions) {
    let mut cfg = cfg.clone();
    cfg.rules.only = opts.only;
    cfg.rules.skip = opts.skip;
    if opts.ci {
        cfg.output.color = false;
    }
    let cfg = &cfg;

    let sma_files = if opts.staged {
        discover::staged_files(root, &cfg.exclude)
    } else if opts.changed {
        discover::changed_files(root, opts.since.as_deref(), &cfg.exclude)
    } else if files.is_empty() {
        discover::discover_files(root, &cfg.paths, &cfg.exclude)
    } else {
        discover::resolve_input_files(root, &files, &cfg.exclude)
    };

    if sma_files.is_empty() {
        eprintln!("No .sma files found");
        std::process::exit(0);
    }

    let start = Instant::now();
    use rayon::{iter::Either, prelude::*};
    let (results, unreadable): (Vec<_>, Vec<_>) =
        sma_files.par_iter().partition_map(|f| match std::fs::read(f) {
            Ok(bytes) => {
                let source = engine::decode_source(bytes).0;
                Either::Left((f.clone(), engine::lint_source(f, &source, &cfg.rules)))
            }
            Err(e) => Either::Right(format!("could not read {}: {e}", f.display())),
        });
    let elapsed = start.elapsed();

    let output_opts = output::OutputOptions {
        color: cfg.output.color,
        max_diagnostics: opts.max_diagnostics,
        error_on_warnings: opts.error_on_warnings,
        reporter: opts.reporter,
    };
    // Nothing could be read: "No issues" above the error would contradict it.
    let mut exit_code = if results.is_empty() && opts.reporter == output::Reporter::Default {
        0
    } else {
        output::print_results(&results, elapsed, &output_opts)
    };
    for msg in &unreadable {
        eprintln!("error: {msg}");
        exit_code = 2;
    }
    std::process::exit(exit_code);
}

/// `zplint explain <rule>`: the documentation is already curated in
/// `docs/KNOWLEDGE.md` (problem / consequence / sources) and the README rule
/// tables. Reading it at compile time keeps the two in lock-step without a
/// second hand-maintained copy.
fn list_rules(json: bool) -> i32 {
    let ids = rule_meta::all_rule_ids();
    if json {
        let mut out = String::from("{\"rules\":[");
        for (i, id) in ids.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let desc = rule_meta::description(id).unwrap_or_default();
            out.push_str(&format!(
                "{{\"id\":\"{}\",\"category\":\"{}\",\"severity\":\"{}\",\"recommended\":{},\"description\":\"{}\"}}",
                output::json_escape(id),
                rule_meta::category(id).as_str(),
                rule_meta::severity(id),
                rule_meta::recommended(id),
                output::json_escape(&desc),
            ));
        }
        out.push_str("]}");
        println!("{out}");
    } else {
        for id in &ids {
            let desc = rule_meta::description(id).unwrap_or_default();
            println!(
                "{:<34} {:<12} {:<8} {}",
                id,
                rule_meta::category(id).as_str(),
                rule_meta::severity(id),
                desc
            );
        }
    }
    0
}

/// Rule ids tagged on a KNOWLEDGE line, e.g. `[rule: a]` or `[rules: a, b]`.
fn knowledge_ids(line: &str) -> Vec<String> {
    let re = regex::Regex::new(r"\[rules?: ([a-z0-9_, ]+)\]").expect("static regex");
    re.captures_iter(line)
        .flat_map(|c| c[1].split(',').map(|s| s.trim().to_string()).collect::<Vec<_>>())
        .collect()
}

/// Up to three known ids that share a prefix with, or contain, the typo.
fn suggest_rules(rule: &str) -> Vec<String> {
    let all = rule_meta::all_rule_ids();
    let hit = |id: &&String| !rule.is_empty() && (id.starts_with(rule) || id.contains(rule) || rule.starts_with(id.as_str()));
    all.iter().filter(hit).take(3).cloned().collect()
}

fn print_explain_header(rule: &str) {
    println!(
        "Rule: {rule}\nCategory: {}\nSeverity: {}\nRecommended: {}",
        rule_meta::category(rule).as_str(),
        rule_meta::severity(rule),
        if rule_meta::recommended(rule) { "yes" } else { "no" }
    );
}

fn explain(rule: &str) -> i32 {
    if !rule_meta::all_rule_ids().iter().any(|id| id == rule) {
        eprintln!("unknown rule '{rule}'. Run `zplint rules` to list every id.");
        let hints = suggest_rules(rule);
        if !hints.is_empty() {
            eprintln!("did you mean: {}?", hints.join(", "));
        }
        return 1;
    }
    let knowledge = include_str!("../docs/KNOWLEDGE.md");
    let lines: Vec<&str> = knowledge.lines().collect();
    let hits: Vec<usize> = (0..lines.len())
        .filter(|&i| knowledge_ids(lines[i]).iter().any(|id| id == rule))
        .collect();

    for &hit in &hits {
        let start = (0..=hit)
            .rev()
            .find(|&i| lines[i].trim_start().starts_with("###"))
            .unwrap_or(hit);
        let end = (hit + 1..lines.len())
            .find(|&i| {
                let t = lines[i].trim_start();
                t.starts_with("###") || t == "---" || t.starts_with("## ")
            })
            .unwrap_or(lines.len());
        let section = lines[start..end].join("\n").trim().to_string();
        if !section.is_empty() {
            print_explain_header(rule);
            println!("\n{section}");
            return 0;
        }
    }

    // Fallback: the README tables cover the original 37 detectors.
    let readme = include_str!("../README.md");
    print_explain_header(rule);
    match readme.lines().find(|l| l.contains(&format!("`{rule}`"))) {
        Some(line) => println!("\n{}", line.trim()),
        None => println!("\nNo long-form documentation yet; see `zplint rules`."),
    }
    0
}

/// Corpus-level proof for the AST migration: how many files the parser can
/// actually handle, and whether it says anything different from the regex rules
/// on the ones it can.
fn run_ast_compare(root: &std::path::Path, cfg: &config::Config, files: Vec<PathBuf>) -> i32 {
    let sma_files = if files.is_empty() {
        discover::discover_files(root, &cfg.paths, &cfg.exclude)
    } else {
        discover::resolve_input_files(root, &files, &cfg.exclude)
    };

    let mut parsed = 0usize;
    let mut divergences = 0usize;
    for f in &sma_files {
        if file_parses_cleanly(f) {
            parsed += 1;
        }
        for d in ast_lint::compare(f, &cfg.rules) {
            divergences += 1;
            let side = if d.ast_only { "ast-only" } else { "regex-only" };
            println!("{}:{} {} [{}]", f.display(), d.lineno, d.rule_id, side);
        }
    }

    println!(
        "\n{}/{} file(s) parse cleanly ({:.1}%), {} divergence(s)",
        parsed,
        sma_files.len(),
        if sma_files.is_empty() { 0.0 } else { parsed as f64 * 100.0 / sma_files.len() as f64 },
        divergences
    );
    0
}

/// Reads the file the way `lint` does (Windows-1252 included). An unreadable file used to be
/// parsed as "" and counted as clean, inflating the parity figure.
fn file_parses_cleanly(f: &std::path::Path) -> bool {
    match std::fs::read(f) {
        Ok(bytes) => ast_lint::parses_cleanly(f, &engine::decode_source(bytes).0),
        Err(e) => {
            eprintln!("  x could not read {}: {}", f.display(), e);
            false
        }
    }
}

fn run_fix(root: &std::path::Path, cfg: &config::Config, files: Vec<PathBuf>, unsafe_fixes: bool) -> i32 {
    let sma_files = if files.is_empty() {
        discover::discover_files(root, &cfg.paths, &cfg.exclude)
    } else {
        discover::resolve_input_files(root, &files, &cfg.exclude)
    };

    if sma_files.is_empty() {
        eprintln!("No .sma files found");
        return 0;
    }

    let mut total = 0i32;
    let mut failed = 0usize;
    for f in &sma_files {
        let rel = f.strip_prefix(root).unwrap_or(f);
        match fix::auto_fix(f, cfg, unsafe_fixes, cfg.output.color) {
            Ok(0) => {}
            Ok(fixes) => {
                total += fixes;
                eprintln!("  v {} fix(es) on {}", fixes, rel.display());
            }
            Err(e) => {
                failed += 1;
                eprintln!("  x could not fix {}: {}", rel.display(), e);
            }
        }
    }
    if total > 0 {
        eprintln!("\n{} total fix(es) applied", total);
    } else if failed == 0 {
        eprintln!("No fixes needed");
    }
    if failed > 0 {
        eprintln!("{} file(s) could not be fixed", failed);
        1
    } else {
        0
    }
}

#[cfg(test)]
mod explain_tests {
    use super::*;

    #[test]
    fn parity_does_not_count_unreadable_or_windows_1252_broken_files_as_clean() {
        let dir = std::env::temp_dir().join(format!("zplint_parity_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let broken = dir.join("broken.sma");
        // Windows-1252 accent (0xE9) plus a syntax error: read_to_string failed and "" parsed cleanly.
        std::fs::write(&broken, b"// caf\xe9\npublic f( {\n").unwrap();
        assert!(!file_parses_cleanly(&broken));
        assert!(!file_parses_cleanly(&dir.join("missing.sma")));
        let good = dir.join("good.sma");
        std::fs::write(&good, b"// caf\xe9\npublic f()\n{\n}\n").unwrap();
        assert!(file_parses_cleanly(&good));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn extracts_ids_exactly() {
        assert_eq!(knowledge_ids("x `[rule: handle_leak]`"), vec!["handle_leak"]);
        assert_eq!(
            knowledge_ids("[rules: set_task_int_interval, pev_float_int]"),
            vec!["set_task_int_interval", "pev_float_int"]
        );
        assert!(knowledge_ids("foo, handle").is_empty());
    }

    #[test]
    fn prefix_is_unknown_with_suggestion() {
        assert_eq!(explain("handle"), 1);
        assert!(suggest_rules("handle").contains(&"handle_leak".to_string()));
        assert_eq!(explain("a"), 1);
    }

    #[test]
    fn every_known_rule_explains() {
        for id in rule_meta::all_rule_ids() {
            assert_eq!(explain(&id), 0, "{id}");
        }
    }

    #[test]
    fn every_rule_has_a_description() {
        let missing: Vec<_> = rule_meta::all_rule_ids().into_iter().filter(|id| rule_meta::description(id).is_none_or(|d| d.is_empty())).collect();
        assert!(missing.is_empty(), "no row in the README rule tables: {missing:?}");
    }

    /// A finding whose id is not in the catalog cannot be explained or looked up.
    #[test]
    fn every_reported_id_is_in_the_catalog() {
        let known = rule_meta::all_rule_ids();
        let mut reported = 0;
        for source in [include_str!("detectors.rs"), include_str!("engine.rs"), include_str!("api_check.rs")] {
            for at in [", false)", ", true)"].iter().flat_map(|end| source.match_indices(end)).map(|(at, _)| at) {
                let Some(id) = source[..at].strip_suffix('"').and_then(|s| s.rsplit('"').next()) else { continue };
                if rule_meta::is_rule_id(id) {
                    reported += 1;
                    assert!(known.iter().any(|k| k == id), "{id} is reported but not documented");
                }
            }
        }
        assert!(reported > 100, "the pattern no longer finds the reports: {reported}");
    }
}
