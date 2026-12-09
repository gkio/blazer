//! Window management across the FFI.
//!
//! # The shell's side
//!
//! On `Effect::ArrangeWindow { action }`:
//!
//! 1. **Find the window.** `AXUIElementCreateApplication(frontmost pid)` →
//!    `kAXFocusedWindowAttribute`. Its id is `_AXUIElementGetWindow`, which
//!    is stable per window; cache the element per pid.
//! 2. **Read its frame.** `kAXPositionAttribute` and `kAXSizeAttribute`
//!    give AX coordinates (origin top-left of the primary screen, y down).
//!    Convert to Cocoa: `cocoa.y = H0 − ax.y − height`, where
//!    `H0 = NSScreen.screens[0].frame.maxY` (the primary screen, not `main`).
//!    The same formula converts back.
//! 3. **Describe the screens.** `NSScreen.screens`, each with `frame` and
//!    `visibleFrame` (Cocoa already). The order doesn't matter.
//! 4. **Call [`Engine::arrange_window`].** `None` means do nothing (beep if
//!    you like).
//! 5. **Write only what changed**, in AX coordinates:
//!    - `settle`: size, then position, then size again. macOS clamps a size
//!      to the screen the window is on when it is set, so moving between
//!      screens or outgrowing the current one needs the second size.
//!    - otherwise: position if `set_position`, then size if `set_size`.
//!    - Apps with `AXEnhancedUserInterface` on (Chromium browsers, when no
//!      screen reader runs) animate every write: read it on the application
//!      element, set it false around the writes and restore it. Cache the
//!      value per pid to skip the read.
//! 6. **Optionally** call [`Engine::window_moved`] with the frame read back,
//!    only if you read it anyway. An app that refuses the exact size (a
//!    terminal snapping to its character grid) otherwise ends the repeat
//!    cycle, because the next press sees a frame Blazer didn't record.
//!
//! # Accessibility calls per press
//!
//! Reads, with the focused-window element cached per pid: position and
//! size (2), plus the focused window (1) when the cache is cold. Writes:
//!
//! | Target                                     | Writes |
//! |--------------------------------------------|--------|
//! | Already in place                           | 0      |
//! | Move only (center, move-*)                 | 1      |
//! | Resize only (maximize-height, cycling)     | 1      |
//! | Move and resize on the same screen         | 2      |
//! | Another screen, or larger than this one    | 3      |
//!
//! Add 2 writes (off and on again) for apps with `AXEnhancedUserInterface`.

use blazer_core::windows;

use crate::engine::Engine;

/// A frame in Cocoa screen coordinates (origin bottom-left of the primary
/// screen, y up), in points.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct WindowRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A display: `NSScreen.frame` and `NSScreen.visibleFrame`.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct WindowScreen {
    pub frame: WindowRect,
    pub visible_frame: WindowRect,
}

/// The snap area under the pointer while a window is dragged.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct WindowSnap {
    /// Action id to run with `arrange_window` when the drag ends here.
    pub action: String,
    /// Preview frame, Cocoa coordinates.
    pub frame: WindowRect,
    /// Index into `WindowContext::screens`.
    pub screen: u32,
}

/// The focused window and the displays.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct WindowContext {
    /// The window's `CGWindowID`.
    pub window_id: u64,
    pub frame: WindowRect,
    pub screens: Vec<WindowScreen>,
    /// Index of the screen under the pointer, for windows on no screen.
    pub cursor_screen: Option<u32>,
}

/// Where the window goes and which attributes to write.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct WindowTarget {
    pub frame: WindowRect,
    /// Index into `WindowContext::screens`.
    pub screen: u32,
    pub set_size: bool,
    pub set_position: bool,
    /// Write size, position, then size again.
    pub settle: bool,
}

#[uniffi::export]
impl Engine {
    /// Where window action `action` puts the window; recorded for repeats
    /// and restore. `None`: nothing to do.
    pub fn arrange_window(&self, action: String, context: WindowContext) -> Option<WindowTarget> {
        let screens: Vec<windows::Screen> = context
            .screens
            .iter()
            .map(|s| windows::Screen {
                frame: s.frame.into(),
                visible: s.visible_frame.into(),
            })
            .collect();
        let target = self.0.arrange_window(
            &action,
            &windows::Context {
                window: context.window_id,
                frame: context.frame.into(),
                screens: &screens,
                cursor_screen: context.cursor_screen.map(|i| i as usize),
            },
        )?;
        Some(WindowTarget {
            frame: target.frame.into(),
            screen: u32::try_from(target.screen).unwrap_or(u32::MAX),
            set_size: target.set_size,
            set_position: target.set_position,
            settle: target.settle,
        })
    }

    /// Drag-to-edge snapping. Call on every drag event of a window being
    /// moved, with the pointer in Cocoa coordinates and the window's frame
    /// from when the drag began: show `frame` as a preview while it is
    /// `Some`, hide it on `None`. On release over an area, run
    /// `arrange_window(snap.action, context)`. Pure and allocation-light.
    pub fn snap_window(&self, x: f64, y: f64, context: WindowContext) -> Option<WindowSnap> {
        let screens: Vec<windows::Screen> = context
            .screens
            .iter()
            .map(|s| windows::Screen {
                frame: s.frame.into(),
                visible: s.visible_frame.into(),
            })
            .collect();
        let (action, frame, screen) = self.0.snap_window(x, y, context.frame.into(), &screens)?;
        Some(WindowSnap {
            action,
            frame: frame.into(),
            screen: u32::try_from(screen).unwrap_or(u32::MAX),
        })
    }

    /// Optional: the frame read back after arranging, when an app may have
    /// refused the exact size. Keeps repeat cycling going for such apps.
    pub fn window_moved(&self, window_id: u64, frame: WindowRect) {
        self.0.window_moved(window_id, frame.into());
    }
}

impl From<WindowRect> for windows::Rect {
    fn from(r: WindowRect) -> Self {
        Self::new(r.x, r.y, r.width, r.height)
    }
}

impl From<windows::Rect> for WindowRect {
    fn from(r: windows::Rect) -> Self {
        Self {
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> WindowRect {
        WindowRect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn arranges_through_the_ffi() {
        let data = tempfile::tempdir().unwrap();
        let engine = Engine::new(
            data.path().join("config.toml").display().to_string(),
            data.path().display().to_string(),
        )
        .unwrap();
        let screen = rect(0.0, 0.0, 1441.0, 877.0);
        let target = engine.arrange_window(
            "left-half".into(),
            WindowContext {
                window_id: 7,
                frame: rect(100.0, 100.0, 500.0, 400.0),
                screens: vec![WindowScreen {
                    frame: screen,
                    visible_frame: screen,
                }],
                cursor_screen: None,
            },
        );
        assert_eq!(target.map(|t| t.frame), Some(rect(0.0, 0.0, 720.0, 877.0)));
    }

    #[test]
    fn unknown_actions_do_nothing() {
        let data = tempfile::tempdir().unwrap();
        let engine = Engine::new(
            data.path().join("config.toml").display().to_string(),
            data.path().display().to_string(),
        )
        .unwrap();
        let target = engine.arrange_window(
            "sideways".into(),
            WindowContext {
                window_id: 7,
                frame: rect(0.0, 0.0, 1.0, 1.0),
                screens: Vec::new(),
                cursor_screen: None,
            },
        );
        assert!(target.is_none());
    }
}
