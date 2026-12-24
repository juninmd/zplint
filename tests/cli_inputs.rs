use std::path::PathBuf;
use std::process::{Command, Output};

/// A temp dir with one plugin that has a known error, removed when the test ends.
struct Project(PathBuf);

impl Project {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("zplint-inputs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("plugins")).unwrap();
        std::fs::write(dir.join("plugins/a.sma"), "public f()\n{\n\tabort()\n}\n").unwrap();
        Self(dir)
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_zplint"))
            .arg("--no-auto-update")
            .args(args)
            .current_dir(&self.0)
            .output()
            .expect("run zplint")
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

#[test]
fn a_path_that_does_not_exist_is_an_error_in_every_command() {
    let project = Project::new("missing");
    for command in [&["lint"][..], &["ci"], &["fmt", "--check"], &["fix"], &[]] {
        let out = project.run(&[command, &["plugins/a.sma", "plugns/b.sma"]].concat());
        assert_eq!(out.status.code(), Some(2), "{command:?}");
        assert!(stderr(&out).contains("path not found: plugns/b.sma"), "{command:?}");
    }
    assert!(project.run(&["lint", "plugins", "--only", "style"]).status.success());
}

#[test]
fn an_unknown_rule_id_is_an_error_with_a_suggestion() {
    let project = Project::new("rule");
    for flag in ["--only", "--skip"] {
        let out = project.run(&["ci", flag, "abort_cal", "plugins"]);
        assert_eq!(out.status.code(), Some(2), "{flag}");
        assert!(stderr(&out).contains("unknown rule 'abort_cal'"), "{}", stderr(&out));
        assert!(stderr(&out).contains("did you mean abort_call?"), "{}", stderr(&out));
    }
    // Ids, categories and the two keywords keep working.
    assert_eq!(project.run(&["ci", "--only", "abort_call", "plugins"]).status.code(), Some(1));
    assert_eq!(project.run(&["ci", "--only", "correctness", "plugins"]).status.code(), Some(1));
    assert_eq!(project.run(&["ci", "--skip", "all", "plugins"]).status.code(), Some(0));
}

#[cfg(unix)]
#[test]
fn a_file_that_cannot_be_read_does_not_count_as_clean() {
    let project = Project::new("unreadable");
    std::fs::remove_file(project.0.join("plugins/a.sma")).unwrap();
    std::os::unix::fs::symlink("gone.sma", project.0.join("plugins/b.sma")).unwrap();

    for command in ["lint", "fix"] {
        let out = project.run(&[command, "plugins"]);
        assert!(!out.status.success(), "{command}");
        assert!(stderr(&out).contains("b.sma"), "{command}: {}", stderr(&out));
        assert!(!String::from_utf8_lossy(&out.stdout).contains("No issues"), "{command}");
    }
}
