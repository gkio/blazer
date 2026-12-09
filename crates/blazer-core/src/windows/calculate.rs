//! Target frames per action, replicating Rectangle's calculations,
//! including each family's rounding (halves floor `W·r + 0.0001`, centre
//! thirds absorb the remainder, grid cells are anchored to the far edge).
//!
//! Everything here is pure: a visible frame, the window and its history in;
//! a frame out.

use super::action::{Action, Corner, Direction, Segment, Side};
use super::geometry::Rect;
use super::history::Last;
use super::settings::{RepeatMode, Settings};

/// A computed arrangement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    pub frame: Rect,
    /// The action recorded for repeats (may differ from the one pressed).
    pub action: Action,
    /// Where in a cycle the window landed.
    pub position: Action,
}

impl Placement {
    fn at(frame: Rect, action: Action) -> Self {
        Self {
            frame,
            action,
            position: action,
        }
    }
}

/// Inputs to one calculation on one screen.
pub struct Input<'a> {
    pub action: Action,
    pub window: Rect,
    pub visible: Rect,
    /// The window's last arrangement if it was the same action.
    pub repeat: Option<&'a Last>,
    pub settings: &'a Settings,
}

/// Rectangle's halves rounding: floor with a tiny bias so 0.5 of an even
/// width is exact.
fn split(length: f64, fraction: f64) -> f64 {
    (length * fraction + 0.0001).floor()
}

/// A segment of `frame` along its split axis: X on landscape screens, Y
/// (counted from the top) on portrait ones. `offset` is from the first edge.
fn segment(frame: Rect, offset: f64, length: f64) -> Rect {
    if frame.is_landscape() {
        Rect::new(frame.min_x() + offset, frame.y, length, frame.height)
    } else {
        Rect::new(
            frame.x,
            frame.max_y() - offset - length,
            frame.width,
            length,
        )
    }
}

fn axis_length(frame: Rect) -> f64 {
    if frame.is_landscape() {
        frame.width
    } else {
        frame.height
    }
}

/// The next position after `last` in `cycle`, or the cycle's first.
fn next_in(cycle: &[Action], last: Option<&Last>) -> Action {
    last.and_then(|l| cycle.iter().position(|&a| a == l.position))
        .map_or(cycle[0], |i| cycle[(i + 1) % cycle.len()])
}

pub fn calculate(input: &Input<'_>) -> Option<Placement> {
    let (action, s) = (input.action, input.settings);
    if action.cycles_size() {
        let size = input
            .repeat
            .filter(|_| s.repeat.cycles_sizes())
            .map(|last| s.cycle_size(last.count));
        return Some(Placement::at(
            sized(input.visible, action, size, s)?,
            action,
        ));
    }
    let position = next_position(action, input.repeat, s.repeat);
    Some(Placement {
        frame: base(input.visible, position, input.window, s)?,
        action,
        position,
    })
}

/// Halves, the centre half and corners at the split ratio, or at the
/// `cycled` size on the axis that cycles (width for corners).
fn sized(frame: Rect, action: Action, cycled: Option<f64>, s: &Settings) -> Option<Rect> {
    Some(match action {
        Action::Half(side) => half(
            frame,
            side,
            cycled.unwrap_or_else(|| first_half_fraction(side, s)),
        ),
        Action::CenterHalf => {
            let width = (frame.width * cycled.unwrap_or(0.5)).round();
            let x = frame.min_x() + ((frame.width - width) / 2.0).round();
            Rect::new(x, frame.y, width, frame.height)
        }
        Action::Quarter(corner) => {
            let (left, top) = corner_sides(corner);
            let horizontal = cycled.unwrap_or_else(|| share(left, s.horizontal_split));
            quarter(frame, left, top, horizontal, share(top, s.vertical_split))
        }
        _ => return None,
    })
}

/// Where a repeated press of a position-cycling action lands (Rectangle's
/// thirds, fourths and grid cycles). `repeat` is set only when the last
/// press was the same action.
fn next_position(action: Action, repeat: Option<&Last>, mode: RepeatMode) -> Action {
    use Action::{Cell, CenterHalf, Fourth, Third, ThreeFourths, TwoThirds};
    use Segment::{Center, First, Last};
    let cycles = matches!(mode, RepeatMode::Resize | RepeatMode::AcrossAndResize);
    match action {
        Third(First) if cycles => next_in(&[action, Third(Center), Third(Last)], repeat),
        Third(Last) if cycles => next_in(&[action, Third(Center), Third(First)], repeat),
        TwoThirds(First) if cycles => next_in(&[action, TwoThirds(Last)], repeat),
        TwoThirds(Last) if cycles => next_in(&[action, TwoThirds(First)], repeat),
        ThreeFourths(First) if cycles => next_in(&[action, ThreeFourths(Last)], repeat),
        ThreeFourths(Last) if cycles => next_in(&[action, ThreeFourths(First)], repeat),
        Fourth(0) if cycles => next_in(&[action, Fourth(1), Fourth(2), Fourth(3)], repeat),
        Fourth(1) if cycles => next_in(&[action, ThreeFourths(Last), CenterHalf], repeat),
        Fourth(2) if cycles => next_in(&[action, ThreeFourths(First), CenterHalf], repeat),
        Fourth(3) if cycles => next_in(&[action, Fourth(2), Fourth(1), Fourth(0)], repeat),
        Cell(grid, _) if mode != RepeatMode::None => match repeat.map(|l| l.position) {
            Some(Cell(g, cell)) if g == grid => Cell(grid, (cell + 1) % grid.cells()),
            _ => action,
        },
        _ => action,
    }
}

/// `ratio` for the first side (left, top), the rest for the other.
fn share(first: bool, ratio: f64) -> f64 {
    if first { ratio } else { 1.0 - ratio }
}

/// The frame of `action` with no repeat involved.
pub fn base(frame: Rect, action: Action, window: Rect, s: &Settings) -> Option<Rect> {
    Some(match action {
        Action::Half(_) | Action::CenterHalf | Action::Quarter(_) => sized(frame, action, None, s)?,
        Action::Third(_) | Action::TwoThirds(_) | Action::Fourth(_) | Action::ThreeFourths(_) => {
            segment_of(frame, action)?
        }
        Action::Cell(grid, index) => cell(frame, grid, index),
        Action::Maximize => frame,
        Action::AlmostMaximize => {
            let width = (frame.width * s.almost_maximize_width).round();
            let height = (frame.height * s.almost_maximize_height).round();
            Rect::new(
                frame.min_x() + ((frame.width - width) / 2.0).round(),
                frame.min_y() + ((frame.height - height) / 2.0).round(),
                width,
                height,
            )
        }
        Action::MaximizeHeight => Rect::new(window.x, frame.y, window.width, frame.height),
        Action::Center => center(frame, window),
        Action::CenterProminently => {
            let mut rect = center(frame, window);
            if rect.height < frame.height {
                rect.y += s.prominent_lift * (frame.height - rect.height);
            }
            rect
        }
        Action::Larger => resize(frame, window, s.size_step, s)?,
        Action::Smaller => resize(frame, window, -s.size_step, s)?,
        Action::Move(direction) => directional_move(frame, window, direction),
        Action::Layout(n) => s.layouts.get(usize::from(n))?.frame_in(frame),
        Action::NextDisplay | Action::PreviousDisplay | Action::Restore => return None,
    })
}

/// Thirds, two-thirds, fourths and three-fourths along the split axis,
/// each with Rectangle's rounding.
fn segment_of(frame: Rect, action: Action) -> Option<Rect> {
    let length = axis_length(frame);
    let third = (length / 3.0).floor();
    let two_thirds = (length * 2.0 / 3.0).floor();
    let fourth = (length / 4.0).floor();
    let three_fourths = (length * 3.0 / 4.0).floor();
    let (offset, len) = match action {
        Action::Third(Segment::First) => (0.0, third),
        // The centre third absorbs the remainder.
        Action::Third(Segment::Center) => (third, length - third * 2.0),
        Action::Third(Segment::Last) => (length - third, third),
        Action::TwoThirds(Segment::First) => (0.0, two_thirds),
        Action::TwoThirds(Segment::Last) => (length - two_thirds, two_thirds),
        Action::TwoThirds(Segment::Center) => {
            let len = third * 2.0;
            (((length - len) / 2.0).floor(), len)
        }
        Action::Fourth(k) if k >= 3 => (length - fourth, fourth),
        Action::Fourth(k) => (fourth * f64::from(k), fourth),
        Action::ThreeFourths(Segment::First) => (0.0, three_fourths),
        Action::ThreeFourths(Segment::Last) => (length - three_fourths, three_fourths),
        // Rectangle leaves the centre three-fourths unrounded.
        Action::ThreeFourths(Segment::Center) => (fourth / 2.0, length / 4.0 * 3.0),
        _ => return None,
    };
    Some(segment(frame, offset, len))
}

/// A grid cell (reading order). Columns and rows swap on portrait screens;
/// the last column and the lower rows are anchored to the far edges.
fn cell(frame: Rect, grid: super::action::Grid, index: u8) -> Rect {
    let (mut cols, mut rows) = grid.shape();
    if !frame.is_landscape() {
        (cols, rows) = (rows, cols);
    }
    let (col, row) = (index % cols, index / cols);
    let width = (frame.width / f64::from(cols)).floor();
    let height = (frame.height / f64::from(rows)).floor();
    let x = if col == cols - 1 {
        frame.max_x() - width
    } else {
        frame.min_x() + f64::from(col) * width
    };
    let y = if row == 0 {
        frame.max_y() - height
    } else {
        frame.min_y() + f64::from(rows - 1 - row) * height
    };
    Rect::new(x, y, width, height)
}

fn first_half_fraction(side: Side, s: &Settings) -> f64 {
    match side {
        Side::Left => s.horizontal_split,
        Side::Right => 1.0 - s.horizontal_split,
        Side::Top => s.vertical_split,
        Side::Bottom => 1.0 - s.vertical_split,
    }
}

fn half(frame: Rect, side: Side, fraction: f64) -> Rect {
    match side {
        Side::Left | Side::Right => {
            let width = split(frame.width, fraction);
            let x = if side == Side::Left {
                frame.min_x()
            } else {
                frame.max_x() - width
            };
            Rect::new(x, frame.y, width, frame.height)
        }
        Side::Top | Side::Bottom => {
            let height = split(frame.height, fraction);
            let y = if side == Side::Top {
                frame.max_y() - height
            } else {
                frame.min_y()
            };
            Rect::new(frame.x, y, frame.width, height)
        }
    }
}

const fn corner_sides(corner: Corner) -> (bool, bool) {
    match corner {
        Corner::TopLeft => (true, true),
        Corner::TopRight => (false, true),
        Corner::BottomLeft => (true, false),
        Corner::BottomRight => (false, false),
    }
}

fn quarter(frame: Rect, left: bool, top: bool, horizontal: f64, vertical: f64) -> Rect {
    let width = split(frame.width, horizontal);
    let height = split(frame.height, vertical);
    Rect::new(
        if left {
            frame.min_x()
        } else {
            frame.max_x() - width
        },
        if top {
            frame.max_y() - height
        } else {
            frame.min_y()
        },
        width,
        height,
    )
}

/// Keep the size and centre it; a window too tall or wide for the screen
/// takes the full height or width.
fn center(frame: Rect, window: Rect) -> Rect {
    let width = window.width.min(frame.width);
    let height = window.height.min(frame.height);
    Rect::new(
        frame.min_x() + ((frame.width - width) / 2.0).round(),
        frame.min_y() + ((frame.height - height) / 2.0).round(),
        width,
        height,
    )
}

/// Grow or shrink by `step` on both axes around the centre. Edges within
/// `edge_stick` of a screen edge stay on it ("curtain"); shrinking below
/// `min_size_fraction` of the screen does nothing.
fn resize(frame: Rect, window: Rect, step: f64, s: &Settings) -> Option<Rect> {
    let stick = s.gap.max(s.edge_stick);
    let near = |a: f64, b: f64| (a - b).abs() <= stick;
    let width = (window.width + step).min(frame.width);
    let height = (window.height + step).min(frame.height);
    if step < 0.0
        && (width < frame.width * s.min_size_fraction
            || height < frame.height * s.min_size_fraction)
    {
        return None;
    }
    let half_step = (step / 2.0).floor();
    let x = match (
        near(window.min_x(), frame.min_x()),
        near(window.max_x(), frame.max_x()),
    ) {
        (true, false) => frame.min_x(),
        (false, true) => frame.max_x() - width,
        _ => window.x - half_step,
    };
    let y = match (
        near(window.min_y(), frame.min_y()),
        near(window.max_y(), frame.max_y()),
    ) {
        (true, false) => frame.min_y(),
        (false, true) => frame.max_y() - height,
        _ => window.y - half_step,
    };
    let x = x.clamp(frame.min_x(), frame.max_x() - width);
    let y = y.clamp(frame.min_y(), frame.max_y() - height);
    Some(Rect::new(x, y, width, height))
}

/// Push to an edge, keeping the size and centring on the other axis.
fn directional_move(frame: Rect, window: Rect, direction: Direction) -> Rect {
    match direction {
        Direction::Left | Direction::Right => {
            let (y, height) = if window.height >= frame.height {
                (frame.y, frame.height)
            } else {
                (
                    frame.min_y() + ((frame.height - window.height) / 2.0).round(),
                    window.height,
                )
            };
            let x = if direction == Direction::Left {
                frame.min_x()
            } else {
                frame.max_x() - window.width
            };
            Rect::new(x, y, window.width, height)
        }
        Direction::Up | Direction::Down => {
            let (x, width) = if window.width >= frame.width {
                (frame.x, frame.width)
            } else {
                (
                    frame.min_x() + ((frame.width - window.width) / 2.0).round(),
                    window.width,
                )
            };
            let y = if direction == Direction::Up {
                frame.max_y() - window.height
            } else {
                frame.min_y()
            };
            Rect::new(x, y, width, window.height)
        }
    }
}
