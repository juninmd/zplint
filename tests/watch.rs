use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const BAD: &str = "public f()\n{\n\tabort()\n}\n";
const CLEAN: &str = "public f()\n{\n}\n";

/// `zplint watch plugins` running in a temp folder; killed and cleaned up when the test ends.
struct Watch {
    dir: PathBuf,
    child: Child,
    lines: Receiver<String>,
}

impl Watch {
    fn start(name: &str, config: &str, files: &[(&str, &str)]) -> Self {
        // Canonical: macOS reports events under /private/var, not /var.
        let dir = std::env::temp_dir().canonicalize().unwrap().join(format!("zplint-watch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("plugins")).unwrap();
        std::fs::write(dir.join("zplint.toml"), config).unwrap();
        for (path, text) in files {
            std::fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
            std::fs::write(dir.join(path), text).unwrap();
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_zplint"))
            .args(["--no-auto-update", "watch", "plugins"])
            .current_dir(&dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let (tx, lines) = channel();
        std::thread::spawn(move || out.lines().map_while(Result::ok).try_for_each(|l| tx.send(l)));
        Self { dir, child, lines }
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    /// Lines printed until one contains `needle`; panics after 10 seconds.
    fn until(&self, needle: &str) -> Vec<String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = Vec::new();
        while let Ok(line) = self.lines.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            seen.push(line);
            if seen.last().unwrap().contains(needle) {
                return seen;
            }
        }
        panic!("no line with {needle:?}; got {seen:#?}");
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn save_by_rename(target: &Path, text: &str) {
    let tmp = target.with_extension("tmp");
    std::fs::write(&tmp, text).unwrap();
    std::fs::rename(tmp, target).unwrap();
}

#[test]
fn lints_on_start_and_after_every_way_of_saving() {
    let watch = Watch::start("saves", "", &[("plugins/a.sma", BAD)]);
    watch.until("abort()");

    save_by_rename(&watch.path("plugins/a.sma"), CLEAN);
    watch.until("No issues");

    std::fs::write(watch.path("plugins/new.sma"), BAD).unwrap();
    watch.until("new.sma");
    watch.until("abort()");
}

#[test]
fn a_burst_reports_the_last_content() {
    let watch = Watch::start("burst", "", &[("plugins/a.sma", CLEAN)]);
    watch.until("No issues");

    // The first write is clean and the last one is not: linting on the first event says "No issues".
    for text in [CLEAN, CLEAN, BAD] {
        std::fs::write(watch.path("plugins/a.sma"), text).unwrap();
        std::thread::sleep(Duration::from_millis(60));
    }
    let seen = watch.until("abort()");
    assert!(!seen.iter().any(|l| l.contains("No issues")), "{seen:#?}");
}

#[test]
fn excluded_folders_stay_quiet() {
    let watch = Watch::start("exclude", "exclude = [\"archive\"]\n", &[("plugins/archive/old.sma", BAD), ("plugins/a.sma", CLEAN)]);
    let mut seen = watch.until("No issues");

    std::fs::write(watch.path("plugins/archive/old.sma"), BAD).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    std::fs::write(watch.path("plugins/a.sma"), BAD).unwrap();
    seen.extend(watch.until("abort()"));
    assert!(!seen.iter().any(|l| l.contains("old.sma")), "{seen:#?}");
}

#[test]
fn nothing_to_watch_is_an_error() {
    let out = Command::new(env!("CARGO_BIN_EXE_zplint"))
        .args(["--no-auto-update", "watch", "no-such-folder"])
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("nothing to watch"));
}
