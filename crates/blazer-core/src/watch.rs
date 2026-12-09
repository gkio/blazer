//! Debounced directory watching (FSEvents on macOS) and path helpers.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use notify::{RecursiveMode, Watcher};

/// Watches directories until dropped.
pub struct Watch {
    _watcher: notify::RecommendedWatcher,
}

/// Call `on_change` once per burst of file events under `paths`, after
/// `debounce` without further events. Paths that don't exist are skipped.
pub fn watch(
    paths: &[PathBuf],
    debounce: Duration,
    on_change: impl Fn() + Send + 'static,
) -> notify::Result<Watch> {
    let (events, signals) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.is_ok_and(|e| !e.kind.is_access()) {
            let _ = events.send(());
        }
    })?;
    for path in paths.iter().filter(|p| p.exists()) {
        watcher.watch(path, RecursiveMode::Recursive)?;
    }
    std::thread::Builder::new()
        .name("blazer-watch".into())
        .spawn(move || {
            // Ends when the watcher (and with it the sender) is dropped.
            while signals.recv().is_ok() {
                loop {
                    match signals.recv_timeout(debounce) {
                        Ok(()) => {}
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
                on_change();
            }
        })?;
    Ok(Watch { _watcher: watcher })
}

/// Expand a leading `~` to the home directory.
pub fn expand_home(path: &str) -> PathBuf {
    match (path.strip_prefix('~'), std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest.trim_start_matches('/')),
        _ => PathBuf::from(path),
    }
}

/// `path` relative to the first of `roots` containing it.
pub fn relative_to<'a>(path: &'a Path, roots: &[PathBuf]) -> Option<&'a Path> {
    roots.iter().find_map(|root| path.strip_prefix(root).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn expands_home() {
        let home = std::env::home_dir().unwrap();
        assert_eq!(expand_home("~/Applications"), home.join("Applications"));
    }

    #[test]
    fn leaves_absolute_paths() {
        assert_eq!(expand_home("/Applications"), PathBuf::from("/Applications"));
    }

    #[test]
    fn burst_of_changes_fires_once() {
        let dir = tempfile::tempdir().unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let seen = Arc::clone(&count);
        let (done, fired) = mpsc::channel();
        let _watch = watch(
            &[dir.path().canonicalize().unwrap()],
            Duration::from_millis(300),
            move || {
                seen.fetch_add(1, Ordering::SeqCst);
                let _ = done.send(());
            },
        )
        .unwrap();
        // Give FSEvents a moment to start streaming before writing.
        std::thread::sleep(Duration::from_millis(200));
        for i in 0..5 {
            std::fs::write(dir.path().join(format!("{i}.txt")), b"x").unwrap();
        }
        fired.recv_timeout(Duration::from_secs(10)).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
}
