//! Keeps an index fresh when file-system events can't be trusted alone.
//!
//! FSEvents streams can miss changes (across sleep/wake, on some volumes).
//! Queries `poke` the refresher; once the index is older than `max_age`, one
//! rescan runs in the background while queries keep using the current index.
//! Watcher events still refresh immediately through `refresh_now`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How an index follows the file system: watcher debounce, and the age
/// after which a query triggers a background rescan regardless.
#[derive(Debug, Clone, Copy)]
pub struct Freshness {
    pub debounce: Duration,
    pub max_age: Duration,
}

/// `fresh_at` of an index that must be refreshed whatever its age.
const NEVER: u64 = u64::MAX;

#[derive(Clone)]
pub struct Refresher {
    inner: Arc<Inner>,
}

struct Inner {
    refresh: Box<dyn Fn() + Send + Sync>,
    max_age: Duration,
    /// Reference point for `fresh_at`.
    epoch: Instant,
    /// Milliseconds after `epoch` at which the last refresh finished.
    fresh_at: AtomicU64,
    /// A background refresh has been started and not finished.
    pending: AtomicBool,
    /// Serialises refreshes from the watcher and from `poke`.
    running: Mutex<()>,
}

impl Refresher {
    /// `refresh` rebuilds the index; the index is considered fresh now.
    pub fn new(max_age: Duration, refresh: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            inner: Arc::new(Inner {
                refresh: Box::new(refresh),
                max_age,
                epoch: Instant::now(),
                fresh_at: AtomicU64::new(0),
                pending: AtomicBool::new(false),
                running: Mutex::new(()),
            }),
        }
    }

    /// Marks the index stale, so the next `poke` refreshes it whatever its age.
    pub fn expire(&self) {
        self.inner.fresh_at.store(NEVER, Ordering::Release);
    }

    /// Refresh on the calling thread (watcher events).
    pub fn refresh_now(&self) {
        self.inner.run();
    }

    /// Cheap enough for every query: starts one background refresh when the
    /// index is stale, otherwise does nothing.
    pub fn poke(&self) {
        if !self.inner.is_stale() || self.inner.pending.swap(true, Ordering::AcqRel) {
            return;
        }
        let inner = Arc::clone(&self.inner);
        let spawned = std::thread::Builder::new()
            .name("blazer-rescan".into())
            .spawn(move || {
                inner.run();
                inner.pending.store(false, Ordering::Release);
            });
        if let Err(e) = spawned {
            log::warn!("background rescan not started: {e}");
            self.inner.pending.store(false, Ordering::Release);
        }
    }
}

impl Inner {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn is_stale(&self) -> bool {
        let fresh_at = self.fresh_at.load(Ordering::Acquire);
        fresh_at == NEVER
            || Duration::from_millis(self.now_ms().saturating_sub(fresh_at)) > self.max_age
    }

    fn run(&self) {
        let _running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        (self.refresh)();
        self.fresh_at.store(self.now_ms(), Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn counting(max_age: Duration) -> (Refresher, Arc<AtomicUsize>) {
        let count = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&count);
        let refresher = Refresher::new(max_age, move || {
            std::thread::sleep(Duration::from_millis(20));
            counter.fetch_add(1, Ordering::SeqCst);
        });
        (refresher, count)
    }

    fn settle() {
        std::thread::sleep(Duration::from_millis(200));
    }

    #[test]
    fn fresh_index_is_not_refreshed() {
        let (refresher, count) = counting(Duration::from_secs(60));
        refresher.poke();
        settle();
        assert_eq!(count.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn stale_index_refreshes_once_however_often_it_is_poked() {
        let (refresher, count) = counting(Duration::ZERO);
        std::thread::sleep(Duration::from_millis(5));
        for _ in 0..100 {
            refresher.poke();
        }
        settle();
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn an_expired_index_refreshes_however_young() {
        let (refresher, count) = counting(Duration::from_secs(60));
        refresher.expire();
        refresher.poke();
        settle();
        assert_eq!(count.load(Ordering::SeqCst), 1);
        refresher.poke();
        settle();
        assert_eq!(
            count.load(Ordering::SeqCst),
            1,
            "fresh again after the refresh"
        );
    }

    #[test]
    fn refresh_now_resets_the_age() {
        let (refresher, count) = counting(Duration::from_secs(60));
        refresher.refresh_now();
        refresher.poke();
        settle();
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
}
