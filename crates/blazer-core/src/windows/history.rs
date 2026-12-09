//! What each window last did, for repeat cycling and restore. Owned by the
//! engine (not the provider), so a config reload keeps it.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::action::Action;
use super::geometry::Rect;

/// The last arrangement applied to a window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Last {
    /// The action that produced it, after any redirection (a repeated left
    /// half that moved to the previous display's right half).
    pub action: Action,
    /// Where it landed within a cycle (the centre third of a first-third
    /// cycle, a grid cell).
    pub position: Action,
    /// How many times in a row `action` ran.
    pub count: u32,
    /// The frame it ended with. A different current frame means the user
    /// moved the window, which ends the cycle.
    pub frame: Rect,
}

#[derive(Debug, Default)]
pub struct Entry {
    pub last: Option<Last>,
    /// The frame before Blazer started arranging the window.
    pub restore: Option<Rect>,
}

impl Entry {
    /// Forget a cycle the window no longer matches (it was moved by hand),
    /// and remember the current frame as the one to restore.
    pub fn reconcile(&mut self, frame: Rect) {
        let matches = self.last.is_some_and(|l| l.frame == frame);
        if !matches {
            self.last = None;
            self.restore = Some(frame);
        }
    }
}

pub struct History {
    windows: Mutex<HashMap<u64, Entry>>,
    capacity: usize,
}

impl History {
    /// Remembers at most `capacity` windows.
    pub fn new(capacity: usize) -> Self {
        Self {
            windows: Mutex::new(HashMap::new()),
            capacity: capacity.max(1),
        }
    }

    pub(crate) fn lock(&self) -> Windows<'_> {
        Windows {
            map: self.windows.lock().unwrap_or_else(PoisonError::into_inner),
            capacity: self.capacity,
        }
    }

    /// Optional: the frame the shell read back after a move, when an app
    /// refused the exact size. Without it the target frame is assumed.
    pub fn moved(&self, window: u64, frame: Rect) {
        let mut windows = self.lock();
        if let Some(last) = windows.map.get_mut(&window).and_then(|e| e.last.as_mut()) {
            last.frame = frame;
        }
    }
}

pub(crate) struct Windows<'a> {
    map: MutexGuard<'a, HashMap<u64, Entry>>,
    capacity: usize,
}

impl Windows<'_> {
    pub fn entry(&mut self, window: u64) -> &mut Entry {
        if self.map.len() >= self.capacity && !self.map.contains_key(&window) {
            // Window ids carry no age; dropping any one bounds the memory.
            if let Some(&old) = self.map.keys().next() {
                self.map.remove(&old);
            }
        }
        self.map.entry(window).or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn last(frame: Rect) -> Last {
        Last {
            action: Action::Maximize,
            position: Action::Maximize,
            count: 1,
            frame,
        }
    }

    #[test]
    fn a_window_moved_by_hand_ends_its_cycle() {
        let mut entry = Entry {
            last: Some(last(Rect::new(0.0, 0.0, 10.0, 10.0))),
            restore: None,
        };
        entry.reconcile(Rect::new(5.0, 0.0, 10.0, 10.0));
        assert_eq!(
            (entry.last, entry.restore),
            (None, Some(Rect::new(5.0, 0.0, 10.0, 10.0)))
        );
    }

    #[test]
    fn an_untouched_window_keeps_its_cycle_and_restore_frame() {
        let mut entry = Entry {
            last: Some(last(Rect::new(0.0, 0.0, 10.0, 10.0))),
            restore: Some(Rect::new(1.0, 1.0, 1.0, 1.0)),
        };
        entry.reconcile(Rect::new(0.0, 0.0, 10.0, 10.0));
        assert_eq!(entry.restore, Some(Rect::new(1.0, 1.0, 1.0, 1.0)));
    }

    #[test]
    fn capacity_bounds_the_windows_remembered() {
        let history = History::new(2);
        for id in 0..5 {
            history.lock().entry(id);
        }
        assert_eq!(history.lock().map.len(), 2);
    }
}
