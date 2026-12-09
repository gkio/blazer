//! Window management: tile, resize and move the focused window, with the
//! geometry of Rectangle (halves, thirds, fourths, grids, repeat cycling,
//! display transfer, gaps) plus user-defined layouts.
//!
//! The shell reads the focused window and the screens through the
//! Accessibility API, calls [`arrange`], and writes back only what changed.
//! All frames are Cocoa coordinates (origin bottom-left of the primary
//! screen, y up).

pub mod action;
mod calculate;
pub mod geometry;
pub mod history;
pub mod screens;
pub mod settings;
pub mod snap;

pub use action::Action;
pub use geometry::Rect;
pub use history::History;
pub use screens::{Screen, ScreenOrder};
pub use settings::{Layout, RepeatMode, Settings, WindowsConfig};
pub use snap::{Snap, SnapConfig, SnapTarget, snap};

use action::Side;
use calculate::{Input, Placement, calculate};
use geometry::{Edges, GapDimensions, apply_gaps, transfer};
use history::Last;

/// What the shell knows about the window and the displays.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// Stable id of the window (its `CGWindowID`).
    pub window: u64,
    pub frame: Rect,
    pub screens: &'a [Screen],
    /// Screen under the pointer, used when the window is on no screen.
    pub cursor_screen: Option<usize>,
}

/// Where the window goes, and the least work to get it there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    pub frame: Rect,
    /// Index into the screens passed in.
    pub screen: usize,
    /// The size differs from the current one.
    pub set_size: bool,
    /// The origin differs from the current one.
    pub set_position: bool,
    /// Write size, then position, then size again: the window changes
    /// screen or outgrows the current one, and macOS clamps a size to the
    /// screen the window is on when it is set.
    pub settle: bool,
}

/// Frames closer than this are the same: no write is worth it.
const SAME_POINT: f64 = 1e-6;

impl Target {
    fn new(frame: Rect, screen: usize, context: &Context<'_>, current: usize) -> Self {
        let now = context.frame;
        let differs = |a: f64, b: f64| (a - b).abs() > SAME_POINT;
        let set_size = differs(frame.width, now.width) || differs(frame.height, now.height);
        let set_position = differs(frame.x, now.x) || differs(frame.y, now.y);
        let room = context.screens[current].visible;
        let settle = (set_size || set_position)
            && (screen != current || frame.width > room.width || frame.height > room.height);
        Self {
            frame,
            screen,
            set_size,
            set_position,
            settle,
        }
    }
}

/// The area `action` gives any window, as fractions of the usable screen
/// with the origin at the top left (for icons), or `None` when the result
/// depends on the window itself (center, larger, move, display moves...).
pub fn area(action: Action, settings: &Settings) -> Option<Rect> {
    // Any landscape screen works: the result is normalised.
    const SCREEN: Rect = Rect::new(0.0, 0.0, 1600.0, 1000.0);
    let place = |window: Rect| {
        calculate(&Input {
            action,
            window,
            visible: SCREEN,
            repeat: None,
            settings,
        })
        .map(|placement| placement.frame)
    };
    let frame = place(Rect::new(100.0, 100.0, 500.0, 300.0))?;
    let other = place(Rect::new(700.0, 400.0, 800.0, 500.0))?;
    (frame == other).then(|| {
        Rect::new(
            frame.x / SCREEN.width,
            (SCREEN.max_y() - frame.max_y()) / SCREEN.height,
            frame.width / SCREEN.width,
            frame.height / SCREEN.height,
        )
    })
}

/// Compute `action` for the window, record it for repeats and restore, and
/// return the target. `None`: nothing to do (unknown layout, a single
/// screen for next display, restore with no history, smaller than allowed).
pub fn arrange(
    action: Action,
    context: &Context<'_>,
    settings: &Settings,
    history: &History,
) -> Option<Target> {
    let screens = context.screens;
    if screens.is_empty() {
        return None;
    }
    let current = screens::current(screens, &context.frame, context.cursor_screen);
    let mut windows = history.lock();
    let entry = windows.entry(context.window);
    entry.reconcile(context.frame);

    if action == Action::Restore {
        let frame = entry.restore?;
        entry.last = None;
        let screen = screens::current(screens, &frame, Some(current));
        return Some(Target::new(frame, screen, context, current));
    }

    let last = entry.last;
    let repeat = last.filter(|l| l.action == action);
    let (placement, screen) = plan(action, context, current, repeat.as_ref(), settings)?;
    let visible = screens[screen].visible;
    let frame = apply_gaps(
        placement.frame,
        gap_dimensions(placement.position, settings),
        Edges::interior(&placement.frame, &visible),
        settings.gap,
        settings.skip_top_gap,
    );
    let count = match last {
        Some(l) if l.action == placement.action => l.count.saturating_add(1),
        _ => 1,
    };
    entry.last = Some(Last {
        action: placement.action,
        position: placement.position,
        count,
        frame,
    });
    Some(Target::new(frame, screen, context, current))
}

/// The placement and its screen, after the repeat mode's redirections.
fn plan(
    action: Action,
    context: &Context<'_>,
    current: usize,
    repeat: Option<&Last>,
    settings: &Settings,
) -> Option<(Placement, usize)> {
    let screens = context.screens;
    let neighbours = screens::neighbours(screens, current, settings.screen_order);
    let on = |screen: usize, action: Action, repeat: Option<&Last>| {
        calculate(&Input {
            action,
            window: context.frame,
            visible: screens[screen].visible,
            repeat,
            settings,
        })
        .map(|p| (p, screen))
    };

    if action.is_display_move() {
        let n = neighbours?;
        let destination = if action == Action::NextDisplay {
            n.next
        } else {
            n.previous
        };
        let (frame, touches_all) = transfer(
            context.frame,
            screens[current].visible,
            screens[destination].visible,
            settings.display_edge_tolerance + settings.gap,
        );
        let placement = if touches_all {
            Placement {
                frame: screens[destination].visible,
                action: Action::Maximize,
                position: Action::Maximize,
            }
        } else {
            Placement {
                frame,
                action,
                position: action,
            }
        };
        return Some((placement, destination));
    }

    let Some(repeat) = repeat else {
        return on(current, action, None);
    };
    match (settings.repeat, action) {
        (RepeatMode::None, _) => on(current, action, None),
        (RepeatMode::CycleDisplays, _) => on(neighbours.map_or(current, |n| n.next), action, None),
        (RepeatMode::SwitchSides, Action::Half(side)) => {
            on(current, Action::Half(opposite(side)), None)
        }
        (
            RepeatMode::AcrossDisplays | RepeatMode::AcrossAndResize,
            Action::Half(side @ (Side::Left | Side::Right)),
        ) => {
            let resize_here = settings.repeat == RepeatMode::AcrossAndResize
                && neighbours.is_none_or(|n| {
                    if side == Side::Left {
                        n.is_first
                    } else {
                        n.is_last
                    }
                });
            match neighbours {
                Some(n) if !resize_here => {
                    let destination = if side == Side::Left {
                        n.previous
                    } else {
                        n.next
                    };
                    on(destination, Action::Half(opposite(side)), None)
                }
                _ if resize_here => on(current, action, Some(repeat)),
                _ => on(current, action, None),
            }
        }
        _ => on(current, action, Some(repeat)),
    }
}

const fn opposite(side: Side) -> Side {
    use Side::{Bottom, Left, Right, Top};
    match side {
        Left => Right,
        Right => Left,
        Top => Bottom,
        Bottom => Top,
    }
}

/// Which dimensions take gaps, as Rectangle's `gapsApplicable`.
fn gap_dimensions(position: Action, settings: &Settings) -> GapDimensions {
    match position {
        Action::Maximize if !settings.gaps_on_maximize => GapDimensions::None,
        Action::MaximizeHeight => GapDimensions::Vertical,
        Action::AlmostMaximize
        | Action::Center
        | Action::CenterProminently
        | Action::Larger
        | Action::Smaller
        | Action::Move(_)
        | Action::NextDisplay
        | Action::PreviousDisplay
        | Action::Restore => GapDimensions::None,
        _ => GapDimensions::Both,
    }
}

#[cfg(test)]
mod tests;
