//! Usage history: how often and how recently each item was used.
//!
//! Each key keeps one exponentially decayed visit counter, so updating and
//! reading are O(1) and the file stays tiny. Writes are coalesced on a
//! background thread and land atomically (temp file + rename).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};

const SECONDS_PER_DAY: f64 = 86_400.0;

#[derive(Debug, Clone, Copy)]
pub struct Params {
    pub half_life_days: f64,
    /// Decayed visits at which the bonus reaches ~63% of its maximum.
    pub saturation: f64,
    pub write_delay: Duration,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Visits {
    /// Decayed visit count as of `last`.
    weight: f64,
    /// Unix seconds of the latest visit.
    last: u64,
}

impl Visits {
    #[expect(
        clippy::cast_precision_loss,
        reason = "ages in seconds stay far below 2^52"
    )]
    fn decayed(self, now: u64, half_life_days: f64) -> f64 {
        let age_days = now.saturating_sub(self.last) as f64 / SECONDS_PER_DAY;
        self.weight * (-age_days / half_life_days).exp2()
    }
}

type Table = HashMap<String, Visits>;

pub struct Frecency {
    table: Arc<RwLock<Table>>,
    params: Params,
    dirty: Option<Sender<()>>,
    writer: Option<JoinHandle<()>>,
}

impl Frecency {
    /// Load history from `path` (missing or unreadable history starts empty)
    /// and start the background writer.
    pub fn open(path: &Path, params: Params) -> Self {
        let table: Table = std::fs::read(path)
            .ok()
            .and_then(|bytes| {
                serde_json::from_slice(&bytes)
                    .inspect_err(|e| {
                        log::warn!("ignoring unreadable usage history {}: {e}", path.display());
                    })
                    .ok()
            })
            .unwrap_or_default();
        let table = Arc::new(RwLock::new(table));
        let (dirty, signals) = mpsc::channel();
        let writer = {
            let table = Arc::clone(&table);
            let path = path.to_owned();
            std::thread::Builder::new()
                .name("blazer-frecency".into())
                .spawn(move || write_loop(&signals, &table, &path, params.write_delay))
                .inspect_err(|e| log::warn!("usage history will not be saved: {e}"))
                .ok()
        };
        Self {
            table,
            params,
            dirty: Some(dirty),
            writer,
        }
    }

    pub fn record(&self, key: &str, now: u64) {
        {
            let mut table = self.table.write().unwrap_or_else(PoisonError::into_inner);
            let weight = table
                .get(key)
                .map_or(0.0, |v| v.decayed(now, self.params.half_life_days))
                + 1.0;
            table.insert(key.to_owned(), Visits { weight, last: now });
        }
        if let Some(dirty) = &self.dirty {
            // The writer only exits when `self` drops, so a send cannot fail here.
            let _ = dirty.send(());
        }
    }

    /// A read view for scoring many keys under one lock.
    pub fn view(&self, now: u64) -> View<'_> {
        View {
            table: self.table.read().unwrap_or_else(PoisonError::into_inner),
            params: self.params,
            now,
        }
    }
}

impl Drop for Frecency {
    fn drop(&mut self) {
        // Closing the channel makes the writer flush and exit.
        self.dirty.take();
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

pub struct View<'a> {
    table: RwLockReadGuard<'a, Table>,
    params: Params,
    now: u64,
}

impl View<'_> {
    /// Usage bonus of `key` in `0..=1`.
    #[expect(clippy::cast_possible_truncation, reason = "the bonus is within 0..=1")]
    pub fn bonus(&self, key: &str) -> f32 {
        self.table.get(key).map_or(0.0, |v| {
            let visits = v.decayed(self.now, self.params.half_life_days);
            (1.0 - (-visits / self.params.saturation).exp()) as f32
        })
    }

    /// Unix seconds of the latest use of `key`.
    pub fn last_used(&self, key: &str) -> Option<u64> {
        self.table.get(key).map(|v| v.last)
    }

    pub fn is_empty(&self) -> bool {
        self.table.is_empty()
    }
}

fn write_loop(signals: &mpsc::Receiver<()>, table: &RwLock<Table>, path: &Path, delay: Duration) {
    // Block until something changes, then wait for a quiet `delay` so a
    // burst of visits becomes one write.
    while signals.recv().is_ok() {
        let closed = loop {
            match signals.recv_timeout(delay) {
                Ok(()) => {}
                Err(RecvTimeoutError::Timeout) => break false,
                Err(RecvTimeoutError::Disconnected) => break true,
            }
        };
        let bytes = serde_json::to_vec(&*table.read().unwrap_or_else(PoisonError::into_inner));
        match bytes {
            Ok(bytes) => {
                if let Err(e) = write_atomically(path, &bytes) {
                    log::warn!("cannot save usage history {}: {e}", path.display());
                }
            }
            Err(e) => log::warn!("cannot encode usage history: {e}"),
        }
        if closed {
            break;
        }
    }
}

/// Write via a sibling temp file and rename, so readers never see a torn file.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp: PathBuf = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400;

    fn params() -> Params {
        Params {
            half_life_days: 14.0,
            saturation: 4.0,
            write_delay: Duration::from_millis(10),
        }
    }

    #[test]
    fn unknown_key_has_no_bonus() {
        let dir = tempfile::tempdir().unwrap();
        let f = Frecency::open(&dir.path().join("f.json"), params());
        assert_eq!(f.view(0).bonus("apps:x"), 0.0);
    }

    #[test]
    fn more_visits_earn_more_bonus() {
        let dir = tempfile::tempdir().unwrap();
        let f = Frecency::open(&dir.path().join("f.json"), params());
        f.record("a", 0);
        f.record("b", 0);
        f.record("b", 0);
        let view = f.view(0);
        assert!(view.bonus("b") > view.bonus("a"));
    }

    #[test]
    fn visits_halve_after_half_life() {
        let v = Visits {
            weight: 2.0,
            last: 0,
        };
        assert!((v.decayed(14 * DAY, 14.0) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn bonus_stays_below_one() {
        let dir = tempfile::tempdir().unwrap();
        let f = Frecency::open(&dir.path().join("f.json"), params());
        for _ in 0..1000 {
            f.record("a", 0);
        }
        assert!(f.view(0).bonus("a") <= 1.0);
    }

    #[test]
    fn history_persists_across_instances() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.json");
        Frecency::open(&path, params()).record("apps:x", 10);
        assert!(Frecency::open(&path, params()).view(10).bonus("apps:x") > 0.0);
    }

    #[test]
    fn corrupt_history_starts_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f.json");
        std::fs::write(&path, b"{not json").unwrap();
        assert!(Frecency::open(&path, params()).view(0).is_empty());
    }
}
