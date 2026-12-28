use regex::Regex;
use std::sync::LazyLock;

#[derive(Clone, Copy, PartialEq)]
pub enum Severity {
    Error,
    Warning,
}

/// What `zplint fix` may do with a diagnostic, mirroring Biome's safe/unsafe
/// split: safe fixes preserve semantics, unsafe fixes need review.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FixSafety {
    None,
    Safe,
    Unsafe,
}

impl FixSafety {
    pub fn is_some(self) -> bool {
        self != FixSafety::None
    }

    pub fn is_safe(self) -> bool {
        self == FixSafety::Safe
    }

    pub fn as_str(self) -> &'static str {
        match self {
            FixSafety::None => "none",
            FixSafety::Safe => "safe",
            FixSafety::Unsafe => "unsafe",
        }
    }
}

#[derive(Clone)]
pub struct LintIssue {
    pub lineno: usize,
    pub message: String,
    pub rule_id: &'static str,
    pub severity: Severity,
    pub fix: FixSafety,
}

pub static STOCK_SOUND_DIRS: &[&str] = &[
    "common", "items", "weapons", "player", "ambience", "buttons",
    "debris", "doors", "fvox", "hgrunt", "plats", "vox", "turret",
    "ambient", "misc", "scientist", "gunpickup", "wpn", "radio",
    "ars", "barney", "gman", "zombie", "materials", "tank", "combine",
];

pub static RISKY_NATIVES: &[&str] = &[
    "set_user_rendering", "set_user_health", "set_user_armor",
    "set_user_gravity", "set_user_maxspeed", "set_user_footsteps",
    "set_user_godmode", "cs_set_user_armor", "cs_set_user_maxspeed",
    "cs_reset_user_maxspeed", "cs_set_player_maxspeed",
    "cs_reset_player_maxspeed", "zp_ammopacks_set",
];

pub static DANGEROUS_FORWARDS: &[(&str, &str)] = &[
    ("client_disconnected", "id"),
    ("client_disconnect", "id"),
    ("fw_Spawn", "id"),
    ("fw_Killed", "victim"),
    ("Ham_Killed", "victim"),
];

/// Remove a `//` line comment while keeping string and character literals
/// intact. `esc` is the file's escape character (`^` by default, `\` after
/// `#pragma ctrlchar`). Used by rules that must see quoted callback names but
/// must not match registration calls that are commented out.
pub fn strip_line_comment_slice(line: &str, esc: char) -> &str {
    if !line.contains("//") {
        return line;
    }
    let mut chars = line.char_indices().peekable();
    let mut in_str = false;
    let mut in_char = false;
    while let Some((idx, c)) = chars.next() {
        if in_str {
            if c == esc {
                chars.next();
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        if in_char {
            if c == esc {
                chars.next();
            } else if c == '\'' {
                in_char = false;
            }
            continue;
        }
        if c == '"' { in_str = true; continue; }
        if c == '\'' { in_char = true; continue; }
        if c == '/' && chars.peek().is_some_and(|&(_, n)| n == '/') {
            return &line[..idx];
        }
    }
    line
}

/// Remove spaces/tabs so guard checks match regardless of formatting style
/// (`fclose( fp )` vs `fclose(fp)`). Newlines are kept.
pub fn squash(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for part in s.split([' ', '\t']) {
        out.push_str(part);
    }
    out
}

/// Check if `var` is guarded in `scope` using fast string matching (no regex).
pub fn has_guard(scope: &str, var: &str) -> bool {
    let s = squash(scope);
    // Range checks: var < 1, var <= 0, var == 0, var == -1
    if s.contains(&format!("{}<1", var))
        || s.contains(&format!("{}<=0", var))
        || s.contains(&format!("{}==0", var))
        || s.contains(&format!("{}==-1", var))
    {
        return true;
    }
    // is_user_connected/is_user_alive/pev_valid/is_user_valid
    if s.contains(&format!("is_user_connected({})", var))
        || s.contains(&format!("is_user_alive({})", var))
        || s.contains(&format!("pev_valid({})", var))
        || s.contains(&format!("is_user_valid({})", var))
    {
        return true;
    }
    // pev(var, ...
    if s.contains(&format!("pev({},", var)) {
        return true;
    }
    // get_players(...)
    if s.contains("get_players(") {
        return true;
    }
    false
}

static RE_PLAYER_NATIVE_ON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:set_user_\w+|cs_(?:re)?set_\w+)\s*\(\s*([A-Za-z_]\w*)").unwrap()
});

/// True if `body` calls a player-mutating native on `var` (set_user_*/cs_set_*).
pub fn uses_player_native_on(body: &str, var: &str) -> bool {
    RE_PLAYER_NATIVE_ON
        .captures_iter(body)
        .any(|c| c.get(1).is_some_and(|m| m.as_str() == var))
}

/// True if `hay` contains `ident` as a whole identifier (`\bident\b`).
pub(crate) fn contains_ident(hay: &str, ident: &str) -> bool {
    if ident.is_empty() {
        return false;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut from = 0;
    while let Some(rel) = hay[from..].find(ident) {
        let start = from + rel;
        let end = start + ident.len();
        let before = hay[..start].chars().next_back();
        let after = hay[end..].chars().next();
        if !before.is_some_and(is_word) && !after.is_some_and(is_word) {
            return true;
        }
        from = end;
    }
    false
}

/// Count occurrences of `ident` as a whole identifier (`\bident\b`).
pub(crate) fn count_ident(hay: &str, ident: &str) -> usize {
    if ident.is_empty() {
        return 0;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut count = 0;
    let mut from = 0;
    while let Some(rel) = hay[from..].find(ident) {
        let start = from + rel;
        let end = start + ident.len();
        let before = hay[..start].chars().next_back();
        let after = hay[end..].chars().next();
        if !before.is_some_and(is_word) && !after.is_some_and(is_word) {
            count += 1;
        }
        from = end;
    }
    count
}

/// True if `hay` calls `ident` (`\bident\s*\(`).
pub(crate) fn contains_call(hay: &str, ident: &str) -> bool {
    if ident.is_empty() {
        return false;
    }
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut from = 0;
    while let Some(rel) = hay[from..].find(ident) {
        let start = from + rel;
        let end = start + ident.len();
        let before = hay[..start].chars().next_back();
        if !before.is_some_and(is_word) && hay[end..].trim_start().starts_with('(') {
            return true;
        }
        from = end;
    }
    false
}

pub fn enclosing_body(lines: &[&str], idx: usize) -> String {
    let mut start = 0;
    for j in (0..=idx).rev() {
        let raw = lines[j];
        let ln = raw.trim();
        if ln.is_empty() { continue; }
        // Skip indented lines (function calls, not definitions)
        if raw.starts_with(' ') || raw.starts_with('\t') { continue; }
        let c = ln.chars().next().unwrap();
        if "#*/}{;,".contains(c) { continue; }
        if ln.contains('(') && !ln.starts_with("new ") && !ln.starts_with("return")
            && !ln.starts_with("if ") && !ln.starts_with("while ") && !ln.starts_with("for ")
            && !ln.starts_with("switch ")
        {
            start = j;
            break;
        }
    }
    let mut depth = 0i32;
    let mut started = false;
    let mut body = Vec::new();
    for line in lines.iter().skip(start) {
        body.push(*line);
        depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
        if line.contains('{') { started = true; }
        if started && depth <= 0 { break; }
    }
    body.join("\n")
}

static RE_PUBLIC_DEF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\bpublic\s+([A-Za-z_]\w*)\s*\(").unwrap());
static RE_NONPUBLIC_DEF: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(?:(?:stock|static)\s+)*(?:[A-Za-z_]\w*:)?([A-Za-z_]\w*)\s*\([^;{]*\)\s*(?:\{)?\s*$").unwrap()
});

pub fn find_publics(raw: &str) -> Vec<&str> {
    RE_PUBLIC_DEF.captures_iter(raw).map(|c| c.get(1).unwrap().as_str()).collect()
}

pub fn find_nonpublics(raw: &str, publics: &[&str]) -> Vec<String> {
    // Bare definitions (`FinishingBlow(target, attacker)`) and `stock`/`static` ones, with an
    // optional return tag. Stock helpers must be in this list or enclosing_function_name
    // cannot recognise them and blames the function above instead.
    let all: Vec<String> = RE_NONPUBLIC_DEF
        .captures_iter(raw)
        .map(|c| c.get(1).unwrap().as_str().to_string())
        .collect();
    all.into_iter().filter(|n| !publics.contains(&n.as_str())).collect()
}

pub fn find_function_body_in(lines: &[&str], name: &str) -> String {
    for (i, ln) in lines.iter().enumerate() {
        if ln.contains("public")
            && ln.contains(name)
            && RE_PUBLIC_DEF
                .captures(ln)
                .is_some_and(|c| c.get(1).is_some_and(|m| m.as_str() == name))
        {
            return enclosing_body(lines, i);
        }
    }
    String::new()
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contains_ident_respects_word_boundaries() {
        assert!(contains_ident("foo bar", "bar"));
        assert!(contains_ident("bar(x)", "bar"));
        assert!(!contains_ident("foobar", "foo"));
        assert!(!contains_ident("foo_bar", "foo"));
    }

    #[test]
    fn player_native_check_matches_exact_variable() {
        assert!(uses_player_native_on("set_user_health(id, 100)", "id"));
        assert!(!uses_player_native_on("set_user_health(id2, 100)", "id"));
        assert!(uses_player_native_on("cs_set_user_money(player, 10)", "player"));
    }
}
