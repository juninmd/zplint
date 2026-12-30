use crate::config::Config;
use crate::engine::{decode_source, encode_source, lint_source};
use std::path::Path;

/// Errors when the fixed file cannot be read back or written, so the caller does not report it as fixed.
pub fn auto_fix(
    filepath: &Path,
    config: &Config,
    unsafe_fixes: bool,
    _use_color: bool,
) -> std::io::Result<i32> {
    // Read first: an unreadable file has no issues to report and would pass as "nothing to fix".
    let (raw, utf8) = decode_source(std::fs::read(filepath)?);
    let issues = lint_source(filepath, &raw, &config.rules);
    let fixable: Vec<_> = issues
        .iter()
        .filter(|i| i.fix.is_safe() || (unsafe_fixes && i.fix == crate::rules::FixSafety::Unsafe))
        .collect();
    if fixable.is_empty() { return Ok(0); }

    let mut lines: Vec<String> = raw.lines().map(|l| l.to_string()).collect();
    let mut fixes = 0i32;

    for iss in fixable.iter().rev() {
        let Some(idx) = iss.lineno.checked_sub(1) else { continue; };
        if idx >= lines.len() { continue; }
        let line = &lines[idx];
        let new = apply_fix(line, iss);
        if let Some(nl) = new {
            lines[idx] = nl;
            fixes += 1;
        }
    }

    if fixes > 0 {
        let fixed = rejoin(&raw, &lines);
        // A Windows-1252 plugin goes back byte for byte; re-encoding it as UTF-8 would garble its accents.
        write_atomic(filepath, &encode_source(&fixed, utf8))?;
    }
    Ok(fixes)
}

fn write_atomic(filepath: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let perms = std::fs::metadata(filepath)?.permissions();
    if perms.readonly() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "file is read-only",
        ));
    }
    let file_name = filepath
        .file_name()
        .map(|n| format!("{}.zplint-tmp", n.to_string_lossy()))
        .unwrap_or_else(|| "zplint-tmp".to_string());
    let tmp = filepath.with_file_name(file_name);
    let write_res = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        let _ = std::fs::set_permissions(&tmp, perms);
        std::fs::rename(&tmp, filepath)
    })();
    if write_res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    write_res
}

/// Joins edited lines with the file's own line ending and keeps its final newline, so a fix on a
/// CRLF plugin does not rewrite every line of it.
fn rejoin(raw: &str, lines: &[String]) -> String {
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = lines.join(eol);
    if raw.ends_with('\n') {
        out.push_str(eol);
    }
    out
}

fn apply_fix(line: &str, issue: &crate::rules::LintIssue) -> Option<String> {
    if issue.rule_id == "zp_gamemode_if" || issue.rule_id == "zp_class_if" {
        static RE_LINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"^(\s*)if\s*\(\s*(\w+)\s*\)\s*(\{)?\s*$").unwrap()
        });
        if let Some(caps) = RE_LINE.captures(line) {
            let brace = if caps.get(3).is_some() { " {" } else { "" };
            return Some(format!(
                "{}if ({} > 0){}",
                caps.get(1).unwrap().as_str(),
                caps.get(2).unwrap().as_str(),
                brace
            ));
        }
    }
    if issue.rule_id == "buffer_size" {
        static RE_BUF: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"\b(get_user_name|get_user_authid|get_user_ip|get_user_team)\s*\(([^,]+),\s*(\w+),\s*(\d+)").unwrap()
        });
        if let Some(caps) = RE_BUF.captures(line) {
            let native = caps.get(1).unwrap().as_str();
            let id_var = caps.get(2).unwrap().as_str().trim();
            let buf_var = caps.get(3).unwrap().as_str().trim();
            let old = format!("{}({}, {}, {}", native, id_var, buf_var, caps.get(4).unwrap().as_str());
            let new = format!("{}({}, {}, charsmax({})", native, id_var, buf_var, buf_var);
            if line.contains(&old) {
                return Some(line.replace(&old, &new));
            }
        }
    }
    if issue.rule_id == "sizeof_string_len" {
        for (_, buf, sizeof_text) in crate::detectors::sizeof_len_sites(line) {
            // Only rewrite when the sizeof appears once on the line: the same text elsewhere
            // (a declaration `new other[sizeof buf]`) must not be touched.
            if line.matches(sizeof_text.as_str()).count() == 1 {
                return Some(line.replace(&sizeof_text, &format!("charsmax({})", buf)));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fix_keeps_crlf_and_the_final_newline() {
        let dir = std::env::temp_dir().join(format!("zplint_fix_eol_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.sma");
        let src = "#include <amxmodx>\r\n\r\npublic plugin_init()\r\n{\r\n\tnew name[32]\r\n\tget_user_name(1, name, 32)\r\n}\r\n";
        std::fs::write(&file, src).unwrap();

        assert_eq!(auto_fix(&file, &Config::default(), false, false).unwrap(), 1);

        let fixed = std::fs::read_to_string(&file).unwrap();
        assert_eq!(fixed, src.replace("name, 32)", "name, charsmax(name))"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fix_keeps_a_windows_1252_plugin_in_its_encoding() {
        let dir = std::env::temp_dir().join(format!("zplint_fix_1252_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.sma");
        // 0xE9 is "é" in Windows-1252 and not valid UTF-8 on its own.
        let src = b"// Fun\xe7\xe3o do caf\xe9\npublic plugin_init()\n{\n\tnew name[32]\n\tget_user_name(1, name, 32)\n}\n";
        std::fs::write(&file, src).unwrap();

        assert_eq!(auto_fix(&file, &Config::default(), false, false).unwrap(), 1);

        let expected: &[u8] = b"// Fun\xe7\xe3o do caf\xe9\npublic plugin_init()\n{\n\tnew name[32]\n\tget_user_name(1, name, charsmax(name))\n}\n";
        assert_eq!(std::fs::read(&file).unwrap(), expected);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fix_reports_a_write_failure_instead_of_success() {
        let dir = std::env::temp_dir().join(format!("zplint_fix_ro_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.sma");
        let src = "public plugin_init()\n{\n\tnew name[32]\n\tget_user_name(1, name, 32)\n}\n";
        std::fs::write(&file, src).unwrap();
        let mut perms = std::fs::metadata(&file).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&file, perms.clone()).unwrap();

        // Root ignores file modes; the check only means something when the OS refuses the write.
        if std::fs::OpenOptions::new().write(true).open(&file).is_err() {
            assert!(auto_fix(&file, &Config::default(), false, false).is_err());
            assert_eq!(std::fs::read_to_string(&file).unwrap(), src);
        }
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&file, perms).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn fix_leaves_an_unsized_array_parameter_alone() {
        let dir = std::env::temp_dir().join(format!("zplint_fix_unsized_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.sma");
        // `sizeof` of a `name[]` parameter is 0, so charsmax(name) would pass -1 as the length.
        let unsized_params = "stock load_name(id, name[])\n{\n\tget_user_name(id, name, 32)\n}\nstock load_ip(id,\n\tip[])\n{\n\tget_user_ip(id, ip, sizeof(ip))\n}\n";
        let sized = "public show(id)\n{\n\tnew name[33]\n\tget_user_name(id, name, 32)\n}\n";
        std::fs::write(&file, format!("{unsized_params}{sized}")).unwrap();

        assert_eq!(auto_fix(&file, &Config::default(), false, false).unwrap(), 1);

        let fixed = std::fs::read_to_string(&file).unwrap();
        assert_eq!(fixed, format!("{unsized_params}{}", sized.replace(", 32)", ", charsmax(name))")));
        let reported = crate::engine::lint_file(&file, &Config::default().rules);
        for rule in ["buffer_size", "sizeof_string_len"] {
            let hit = reported.iter().find(|i| i.rule_id == rule).expect(rule);
            assert!(!hit.fix.is_some(), "{rule} must not be offered as a fix");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejoin_keeps_lf_files_lf() {
        let lines = vec!["a".to_string(), "b".to_string()];
        assert_eq!(rejoin("a\nb\n", &lines), "a\nb\n");
        assert_eq!(rejoin("a\nb", &lines), "a\nb");
    }

    #[test]
    fn write_atomic_replaces_file_without_leaving_temp() {
        let dir = std::env::temp_dir().join(format!("zplint_fix_atomic_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.sma");
        std::fs::write(&file, b"old").unwrap();
        write_atomic(&file, b"new").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        assert!(!dir.join("a.sma.zplint-tmp").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
