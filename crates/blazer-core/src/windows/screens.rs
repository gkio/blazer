//! Which screen a window is on, and the order "next/previous display" walks.

use super::geometry::Rect;

/// One display: its full frame and the part windows may use (without the
/// menu bar and Dock), both in Cocoa coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Screen {
    pub frame: Rect,
    pub visible: Rect,
}

/// How displays are ordered for next/previous display.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenOrder {
    /// Rows of vertically overlapping displays, top row first, each row left
    /// to right (Rectangle's default).
    Rows,
    /// By left edge.
    LeftEdge,
    /// By horizontal centre.
    Center,
}

/// More displays than anyone connects; beyond this, extra ones are ignored.
const MAX_SCREENS: usize = 16;

/// The screen showing the window: the one containing it entirely, else the
/// one covering the largest share of it, else `fallback` (cursor screen).
pub fn current(screens: &[Screen], window: &Rect, fallback: Option<usize>) -> usize {
    if let Some(i) = screens.iter().position(|s| s.frame.contains(window)) {
        return i;
    }
    screens
        .iter()
        .enumerate()
        .map(|(i, s)| (i, s.frame.intersection(window).area()))
        .filter(|&(_, a)| a > 0.0)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
        .or(fallback.filter(|&f| f < screens.len()))
        .unwrap_or(0)
}

/// Where a screen sits in the display order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Neighbours {
    pub previous: usize,
    pub next: usize,
    /// The current screen is the first in order (previous wraps around).
    pub is_first: bool,
    /// The current screen is the last in order (next wraps around).
    pub is_last: bool,
}

/// The screens before and after `current` in `order`. With two screens both
/// are the other one; with one there are none.
pub fn neighbours(screens: &[Screen], current: usize, order: ScreenOrder) -> Option<Neighbours> {
    let (ordered, at) = ordered(screens, current, order)?;
    let count = ordered.len();
    Some(Neighbours {
        previous: ordered[(at + count - 1) % count],
        next: ordered[(at + 1) % count],
        is_first: at == 0,
        is_last: at == count - 1,
    })
}

/// The screens before and after `current` in `order`. With two screens both
/// are the other one; with one there are none.
pub fn adjacent(screens: &[Screen], current: usize, order: ScreenOrder) -> Option<(usize, usize)> {
    neighbours(screens, current, order).map(|n| (n.previous, n.next))
}

/// Indices of `screens` in `order`, and where `current` is among them.
fn ordered(screens: &[Screen], current: usize, order: ScreenOrder) -> Option<(Ordered, usize)> {
    let count = screens.len().min(MAX_SCREENS);
    if count < 2 || current >= count {
        return None;
    }
    // Displays are few; a fixed buffer keeps this allocation-free.
    let mut buffer = [0usize; MAX_SCREENS];
    for (slot, i) in buffer.iter_mut().zip(0..count) {
        *slot = i;
    }
    let ordered = &mut buffer[..count];
    let frame = |i: usize| &screens[i].frame;
    match order {
        ScreenOrder::LeftEdge => {
            ordered.sort_by(|&a, &b| frame(a).min_x().total_cmp(&frame(b).min_x()));
        }
        ScreenOrder::Center => {
            ordered.sort_by(|&a, &b| frame(a).mid_x().total_cmp(&frame(b).mid_x()));
        }
        ScreenOrder::Rows => ordered.sort_by(|&a, &b| {
            row_top(screens, b)
                .total_cmp(&row_top(screens, a))
                .then(frame(a).min_x().total_cmp(&frame(b).min_x()))
        }),
    }
    let at = ordered.iter().position(|&i| i == current)?;
    Some((Ordered { buffer, count }, at))
}

/// A fixed-size list of screen indices (no allocation on the hot path).
struct Ordered {
    buffer: [usize; MAX_SCREENS],
    count: usize,
}

impl std::ops::Deref for Ordered {
    type Target = [usize];

    fn deref(&self) -> &[usize] {
        &self.buffer[..self.count]
    }
}

/// Identifies screen `i`'s row: the highest top edge among the screens that
/// overlap it vertically. Higher rows sort first.
fn row_top(screens: &[Screen], i: usize) -> f64 {
    let me = &screens[i].frame;
    screens
        .iter()
        .filter(|s| s.frame.overlaps_vertically(me))
        .map(|s| s.frame.max_y())
        .fold(me.max_y(), f64::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(x: f64, y: f64, w: f64, h: f64) -> Screen {
        let frame = Rect::new(x, y, w, h);
        Screen {
            frame,
            visible: frame,
        }
    }

    #[test]
    fn window_spanning_two_screens_belongs_to_the_larger_share() {
        let screens = [
            screen(0.0, 0.0, 1000.0, 800.0),
            screen(1000.0, 0.0, 1000.0, 800.0),
        ];
        assert_eq!(
            current(&screens, &Rect::new(900.0, 0.0, 400.0, 400.0), None),
            1
        );
    }

    #[test]
    fn two_screens_are_each_others_neighbours() {
        let screens = [
            screen(0.0, 0.0, 1000.0, 800.0),
            screen(1000.0, 0.0, 1000.0, 800.0),
        ];
        assert_eq!(adjacent(&screens, 0, ScreenOrder::Rows), Some((1, 1)));
    }

    #[test]
    fn rows_put_the_upper_displays_first() {
        // A laptop below two monitors side by side, listed out of order.
        let screens = [
            screen(0.0, 0.0, 1500.0, 900.0),
            screen(1000.0, 900.0, 1000.0, 600.0),
            screen(-500.0, 900.0, 1000.0, 600.0),
        ];
        // Order: upper-left (2), upper-right (1), laptop (0).
        assert_eq!(adjacent(&screens, 1, ScreenOrder::Rows), Some((2, 0)));
    }

    #[test]
    fn a_single_screen_has_no_neighbours() {
        assert_eq!(
            adjacent(&[screen(0.0, 0.0, 1.0, 1.0)], 0, ScreenOrder::Rows),
            None
        );
    }
}
