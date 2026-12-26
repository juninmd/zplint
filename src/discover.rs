use std::path::{Path, PathBuf};

pub fn discover_files(root: &Path, paths: &[String], exclude: &[String]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for p in paths {
        let base = root.join(p);
        push_sma_files(root, &base, exclude, &mut files);
    }
    files.sort();
    files
}

pub fn resolve_input_files(root: &Path, inputs: &[PathBuf], exclude: &[String]) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for input in inputs {
        let base = if input.is_absolute() { input.clone() } else { root.join(input) };
        push_sma_files(root, &base, exclude, &mut files);
    }
    files.sort();
    files
}

/// Inputs the user typed that do not exist. Skipping them silently made a typo in a CI job look
/// like a clean run.
pub fn missing_inputs<'a>(root: &Path, inputs: &'a [PathBuf]) -> Vec<&'a PathBuf> {
    inputs.iter().filter(|p| !root.join(p).exists()).collect()
}

fn push_sma_files(root: &Path, base: &Path, exclude: &[String], files: &mut Vec<PathBuf>) {
    if !base.exists() { return; }
    if base.is_file() {
        if is_sma(base) && !is_excluded(root, base, exclude) {
            files.push(base.to_path_buf());
        }
        return;
    }
    for entry in walkdir::WalkDir::new(base).into_iter().filter_map(|e| e.ok()) {
        let path = entry.path();
        if !is_sma(path) { continue; }
        if is_excluded(root, path, exclude) { continue; }
        files.push(path.to_path_buf());
    }
}

/// Files changed in the working tree (and staged) relative to `since`
/// (default `HEAD`), plus untracked files. Used by `--changed`.
pub fn changed_files(root: &Path, since: Option<&str>, exclude: &[String]) -> Vec<PathBuf> {
    let base = since.unwrap_or("HEAD");
    let mut out = git_names(root, &["diff", "--name-only", "--relative", "-z", "--diff-filter=ACMR", base]);
    out.extend(git_names(root, &["ls-files", "-z", "--others", "--exclude-standard"]));
    filter_sma(root, out, exclude)
}

/// Files staged for the next commit. Used by `--staged`.
pub fn staged_files(root: &Path, exclude: &[String]) -> Vec<PathBuf> {
    let out = git_names(root, &["diff", "--cached", "--name-only", "--relative", "-z", "--diff-filter=ACMR"]);
    filter_sma(root, out, exclude)
}

/// `args` must ask for cwd-relative (`--relative`, or `ls-files`) and NUL-separated (`-z`) names:
/// `root` may be a subdirectory of the repository, and `-z` keeps non-ASCII names unquoted.
fn git_names(root: &Path, args: &[&str]) -> Vec<PathBuf> {
    let Ok(out) = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|l| !l.is_empty())
        .map(|l| root.join(l))
        .collect()
}

fn filter_sma(root: &Path, paths: Vec<PathBuf>, exclude: &[String]) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = paths
        .into_iter()
        .filter(|p| is_sma(p))
        .filter(|p| !is_excluded(root, p, exclude))
        .collect();
    files.sort();
    files.dedup();
    files
}

/// `.SMA` is the same plugin source on Windows, where many old packs come from.
fn is_sma(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sma"))
}

fn is_excluded(root: &Path, path: &Path, exclude: &[String]) -> bool {
    let rel = path.strip_prefix(root).unwrap_or(path).to_string_lossy();
    exclude.iter().any(|e| matches_exclude(&rel, e))
}

/// An entry names whole folders or files, never part of a name: `old` skips `old/x.sma` but not
/// `bold.sma`. `*` stands for any run of characters inside one name, and `/` and `\` are the same.
fn matches_exclude(rel: &str, entry: &str) -> bool {
    fn names(s: &str) -> Vec<&str> {
        s.split(['/', '\\']).filter(|n| !matches!(*n, "" | "." | "**")).collect()
    }
    let (path, entry) = (names(rel), names(entry));
    !entry.is_empty() && path.windows(entry.len()).any(|w| w.iter().zip(&entry).all(|(name, pat)| matches_name(name, pat)))
}

fn matches_name(name: &str, pattern: &str) -> bool {
    let Some((head, tail)) = pattern.split_once('*') else {
        return name == pattern;
    };
    let Some(rest) = name.strip_prefix(head) else {
        return false;
    };
    rest.char_indices()
        .map(|(i, _)| i)
        .chain([rest.len()])
        .any(|i| matches_name(&rest[i..], tail))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_input_files_expands_directories() {
        let root = std::env::temp_dir().join(format!("zplint_discover_{}", std::process::id()));
        let dir = root.join("plugins");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.sma"), "public plugin_init() {}\n").unwrap();
        std::fs::write(dir.join("notes.txt"), "skip\n").unwrap();

        let files = resolve_input_files(&root, &[PathBuf::from("plugins")], &[]);

        assert_eq!(files.len(), 1);
        assert_eq!(files[0].file_name().unwrap(), "a.sma");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn resolve_input_files_respects_exclude() {
        let root = std::env::temp_dir().join(format!("zplint_discover_exclude_{}", std::process::id()));
        let dir = root.join("plugins").join("00-Old_Archive");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("old.sma"), "public plugin_init() {}\n").unwrap();

        let files = resolve_input_files(&root, &[PathBuf::from("plugins")], &["00-Old_Archive".to_string()]);

        assert!(files.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn exclude_matches_whole_names_only() {
        for (path, entry) in [
            ("plugins/old/hud.sma", "old"),
            ("plugins/old.sma", "old.sma"),
            ("plugins/archive/old/hud.sma", "archive/old"),
            (r"plugins\archive\old\hud.sma", "archive/old"),
            ("plugins/archive/old/hud.sma", r"archive\old"),
            ("plugins/old/hud.sma", "./plugins/old/"),
            ("plugins/old/hud.sma", "**/old/**"),
            ("plugins/old_2009/hud.sma", "old_*"),
            ("plugins/test_ação.sma", "test_*.sma"),
        ] {
            assert!(matches_exclude(path, entry), "{entry} should exclude {path}");
        }
        for (path, entry) in [
            ("plugins/bold_hud.sma", "old"),
            ("golden/hud.sma", "old"),
            ("plugins/old_hud.sma", "old"),
            ("archive/new/old/hud.sma", "archive/old"),
            ("plugins/hud.sma", ""),
            ("plugins/hud.sma", "**"),
            ("plugins/latest.sma", "test*"),
        ] {
            assert!(!matches_exclude(path, entry), "{entry} should keep {path}");
        }
    }

    #[test]
    fn uppercase_extension_is_a_plugin_too() {
        let root = std::env::temp_dir().join(format!("zplint_discover_case_{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("HUD.SMA"), "public plugin_init() {}\n").unwrap();

        let from_dir = resolve_input_files(&root, &[PathBuf::from(".")], &[]);
        let by_name = resolve_input_files(&root, &[PathBuf::from("HUD.SMA")], &[]);

        assert_eq!((from_dir.len(), by_name.len()), (1, 1));
        std::fs::remove_dir_all(root).unwrap();
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .arg("-C").arg(dir)
            .args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false"])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn changed_and_staged_resolve_from_a_subdirectory() {
        let repo = std::env::temp_dir().join(format!("zplint_changed_sub_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        let sub = repo.join("plugins");
        std::fs::create_dir_all(&sub).unwrap();
        git(&repo, &["init", "-q"]);
        std::fs::write(sub.join("a.sma"), "public plugin_init() {}\n").unwrap();
        std::fs::write(repo.join("outside.sma"), "public plugin_init() {}\n").unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "init"]);
        std::fs::write(sub.join("a.sma"), "public plugin_init() { }\n").unwrap();
        std::fs::write(repo.join("outside.sma"), "public plugin_init() { }\n").unwrap();

        // `zplint lint --changed` run from plugins/: root is the cwd, not the repo top level.
        let changed = changed_files(&sub, None, &[]);
        assert_eq!(changed, vec![sub.join("a.sma")]);
        assert!(changed.iter().all(|p| p.exists()));

        git(&repo, &["add", "."]);
        assert_eq!(staged_files(&sub, &[]), vec![sub.join("a.sma")]);
        std::fs::remove_dir_all(repo).unwrap();
    }
}
