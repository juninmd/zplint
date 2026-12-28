use crate::config::Config;
use crate::discover::resolve_input_files;
use crate::engine::lint_file;
use crate::output::print_realtime;
use notify::event::ModifyKind;
use notify::{Config as NotifyConfig, Event, EventKind, RecursiveMode, Watcher};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

/// How long a file has to stay untouched before it is linted. An editor save is a burst of
/// events, and the content is only final after the last one.
const QUIET: Duration = Duration::from_millis(300);

/// Changed files waiting for their burst of events to end.
#[derive(Default)]
struct Pending(HashMap<PathBuf, Instant>);

impl Pending {
    fn touch(&mut self, path: PathBuf, now: Instant) {
        self.0.insert(path, now);
    }

    /// Removes and returns the files whose last event is at least `QUIET` old.
    fn take_settled(&mut self, now: Instant) -> Vec<PathBuf> {
        let mut settled: Vec<PathBuf> = self
            .0
            .extract_if(|_, last| now.duration_since(*last) >= QUIET)
            .map(|(path, _)| path)
            .collect();
        settled.sort();
        settled
    }

    /// Time until the next file settles; `None` when nothing is waiting.
    fn next_wait(&self, now: Instant) -> Option<Duration> {
        self.0.values().map(|last| QUIET.saturating_sub(now.duration_since(*last))).min()
    }
}

/// Lints `inputs` (or the configured `paths`) once, then again on every save. Returns the exit
/// code when it cannot watch anything; otherwise it runs until interrupted.
pub fn start_watch(root: &Path, cfg: &Config, inputs: &[PathBuf]) -> i32 {
    let (tx, rx) = mpsc::channel::<Result<Event, notify::Error>>();
    let mut watcher = match notify::RecommendedWatcher::new(tx, NotifyConfig::default()) {
        Ok(watcher) => watcher,
        Err(e) => {
            eprintln!("error: cannot start watching: {e}");
            return 2;
        }
    };

    let wanted: Vec<PathBuf> = if inputs.is_empty() {
        cfg.paths.iter().map(|p| root.join(p)).collect()
    } else {
        inputs.iter().map(|p| root.join(p)).collect()
    };
    let mut watched = Vec::new();
    // Where events may come from: macOS reports the real path of a link or of `../plugins`.
    let mut roots = Vec::new();
    for path in wanted {
        // A save by rename replaces the file, and a watch on the old one goes quiet: watch its folder.
        let (dir, mode) = if path.is_file() {
            (path.parent().unwrap_or(root), RecursiveMode::NonRecursive)
        } else {
            (path.as_path(), RecursiveMode::Recursive)
        };
        match watcher.watch(dir, mode) {
            Ok(()) => {
                eprintln!("  Watching: {}", path.display());
                roots.extend(path.canonicalize());
                roots.push(path.clone());
                watched.push(path);
            }
            Err(e) => eprintln!("  x cannot watch {}: {e}", path.display()),
        }
    }
    if watched.is_empty() {
        eprintln!("error: nothing to watch; pass a folder (`zplint watch plugins/`) or set `paths` in zplint.toml");
        return 2;
    }

    let lint = |files: &[PathBuf]| {
        // The same discovery as `lint`: only existing .sma files, minus `exclude`.
        let mut files = resolve_input_files(root, files, &cfg.exclude);
        files.dedup();
        for file in files {
            print_realtime(&file, &lint_file(&file, &cfg.rules), cfg.output.color);
        }
    };
    lint(&watched);
    eprintln!("Watching... Ctrl+C to stop");

    let mut pending = Pending::default();
    loop {
        let event = match pending.next_wait(Instant::now()) {
            Some(wait) => rx.recv_timeout(wait),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match event {
            Ok(Ok(event)) if is_write(&event.kind) => {
                // A folder counts when it appears with files inside. Windows also reports the
                // parent folder on every save, which must not lint the whole folder again.
                let arrived = matches!(event.kind, EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_)));
                for path in event.paths {
                    if roots.iter().any(|r| path.starts_with(r)) && (arrived || !path.is_dir()) {
                        pending.touch(path, Instant::now());
                    }
                }
            }
            Ok(Ok(_)) | Err(RecvTimeoutError::Timeout) => {}
            Ok(Err(e)) => eprintln!("Watch error: {e}"),
            Err(RecvTimeoutError::Disconnected) => return 0,
        }
        lint(&pending.take_settled(Instant::now()));
    }
}

/// Everything that can leave new content under a path. Reading a file is an event too, and the
/// linter reads every file it reports on. Atomic saves by rename report `Remove` on the replaced
/// inode under kqueue (macOS); genuinely deleted files are filtered out by `resolve_input_files`.
fn is_write(kind: &EventKind) -> bool {
    !matches!(kind, EventKind::Access(_))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_burst_is_linted_once_after_its_last_event() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut pending = Pending::default();
        for ms in [0, 100, 200, 300, 400] {
            pending.touch("a.sma".into(), at(ms));
            assert!(pending.take_settled(at(ms)).is_empty(), "still saving at {ms} ms");
        }
        assert_eq!(pending.next_wait(at(450)), Some(Duration::from_millis(250)));
        assert!(pending.take_settled(at(699)).is_empty());
        assert_eq!(pending.take_settled(at(700)), [PathBuf::from("a.sma")]);
        assert_eq!(pending.next_wait(at(700)), None, "nothing is kept once it was linted");
    }

    #[test]
    fn files_settle_independently() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut pending = Pending::default();
        pending.touch("a.sma".into(), at(0));
        pending.touch("b.sma".into(), at(250));
        assert_eq!(pending.take_settled(at(300)), [PathBuf::from("a.sma")]);
        assert_eq!(pending.take_settled(at(550)), [PathBuf::from("b.sma")]);
    }
}
