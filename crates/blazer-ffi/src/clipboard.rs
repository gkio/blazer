//! Clipboard history capture, exported to the shell.
//!
//! macOS has no public pasteboard-change notification, so the shell polls
//! `NSPasteboard.changeCount` every `poll_interval_ms` (and, when the history
//! opens, at once and at each of `check_delays_ms`). When it changes:
//! 1. sends the type names per pasteboard item to `clipboard_plan` (no data
//!    read yet);
//! 2. if a plan comes back, reads only those types and sends them to
//!    `capture_clipboard`, from a background queue. Data larger than
//!    `inline_max_bytes` goes as a file written (0600) into `spool_dir`; the
//!    engine then owns that file (moves it into the history or deletes it).

use blazer_core::clipboard;

use crate::engine::Engine;

/// What the pasteboard offers: type names per pasteboard item.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ClipboardOffer {
    pub change_count: i64,
    /// Bundle id of the frontmost app.
    pub source_app: Option<String>,
    pub items: Vec<Vec<String>>,
}

/// The data read for a plan.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ClipboardCapture {
    pub change_count: i64,
    pub source_app: Option<String>,
    /// Display name of the frontmost app.
    pub source_name: Option<String>,
    pub items: Vec<Vec<PasteboardData>>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct PasteboardData {
    pub uti: String,
    pub content: PasteboardContent,
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum PasteboardContent {
    Bytes {
        bytes: Vec<u8>,
    },
    /// A file in `ClipboardSettings::spool_dir`.
    File {
        path: String,
    },
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ClipboardSettings {
    pub enabled: bool,
    /// After a trigger, check the pasteboard at each of these delays (ms)
    /// until its change count moves.
    pub check_delays_ms: Vec<u64>,
    /// How often the shell polls the pasteboard's change count.
    pub poll_interval_ms: u64,
    /// Larger data goes as a file in `spool_dir`.
    pub inline_max_bytes: u64,
    /// `None`: send everything inline.
    pub spool_dir: Option<String>,
}

#[uniffi::export]
impl Engine {
    pub fn clipboard_settings(&self) -> ClipboardSettings {
        let spool_dir = self
            .0
            .clipboard_spool_dir()
            .map(|d| d.display().to_string());
        self.0.with_config(|c| ClipboardSettings {
            enabled: c.providers.clipboard.enabled,
            check_delays_ms: c.providers.clipboard.capture_check_delays_ms.clone(),
            poll_interval_ms: c.providers.clipboard.capture_poll_interval_ms,
            inline_max_bytes: c.providers.clipboard.inline_capture_max_bytes as u64,
            spool_dir,
        })
    }

    /// The types to read per pasteboard item, or `None` to skip the copy.
    pub fn clipboard_plan(&self, offer: ClipboardOffer) -> Option<Vec<Vec<String>>> {
        self.0.clipboard_plan(&clipboard::Offer {
            change_count: offer.change_count,
            source_app: offer.source_app,
            items: offer.items,
        })
    }

    /// Record a copy; returns whether the history changed (listeners are
    /// told to refresh). Call from a background queue.
    pub fn capture_clipboard(&self, capture: ClipboardCapture) -> bool {
        self.0.capture_clipboard(clipboard::Capture {
            change_count: capture.change_count,
            source_app: capture.source_app,
            source_name: capture.source_name,
            items: capture
                .items
                .into_iter()
                .map(|item| {
                    item.into_iter()
                        .map(|d| clipboard::Data {
                            uti: d.uti,
                            content: match d.content {
                                PasteboardContent::Bytes { bytes } => {
                                    clipboard::Content::Bytes(bytes)
                                }
                                // Measured (and checked) by the engine.
                                PasteboardContent::File { path } => clipboard::Content::File {
                                    path: path.into(),
                                    len: 0,
                                },
                            },
                        })
                        .collect()
                })
                .collect(),
        })
    }

    pub fn set_clipboard_paused(&self, paused: bool) {
        self.0.set_clipboard_paused(paused);
    }

    pub fn clipboard_paused(&self) -> bool {
        self.0.clipboard_paused()
    }
}
