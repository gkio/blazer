//! Rectangles in Cocoa screen coordinates (origin bottom-left of the primary
//! screen, y up), plus the two geometric transforms every action shares:
//! gaps between windows and moving a frame from one display to another.

/// A frame in points, Cocoa coordinates (y grows upwards).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn min_x(&self) -> f64 {
        self.x
    }

    pub fn max_x(&self) -> f64 {
        self.x + self.width
    }

    pub fn min_y(&self) -> f64 {
        self.y
    }

    pub fn max_y(&self) -> f64 {
        self.y + self.height
    }

    pub fn mid_x(&self) -> f64 {
        self.x + self.width / 2.0
    }

    pub fn is_landscape(&self) -> bool {
        self.width > self.height
    }

    pub fn area(&self) -> f64 {
        self.width.max(0.0) * self.height.max(0.0)
    }

    pub fn contains(&self, other: &Self) -> bool {
        other.min_x() >= self.min_x()
            && other.max_x() <= self.max_x()
            && other.min_y() >= self.min_y()
            && other.max_y() <= self.max_y()
    }

    #[must_use]
    pub fn intersection(&self, other: &Self) -> Self {
        let x = self.min_x().max(other.min_x());
        let y = self.min_y().max(other.min_y());
        let width = (self.max_x().min(other.max_x()) - x).max(0.0);
        let height = (self.max_y().min(other.max_y()) - y).max(0.0);
        Self::new(x, y, width, height)
    }

    /// Whether the vertical ranges of the two rects overlap.
    pub fn overlaps_vertically(&self, other: &Self) -> bool {
        self.min_y() < other.max_y() && other.min_y() < self.max_y()
    }
}

/// Edges of a window that border another window rather than the screen;
/// they get half a gap so neighbours end up a full gap apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Edges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

impl Edges {
    pub const ALL: Self = Self {
        left: true,
        right: true,
        top: true,
        bottom: true,
    };

    /// Edges of `rect` that don't lie on the edges of `frame`. For every
    /// tiling action this is exactly the set of edges shared with a
    /// neighbouring tile (a left half's right edge, a centre third's sides).
    pub fn interior(rect: &Rect, frame: &Rect) -> Self {
        let near = |a: f64, b: f64| (a - b).abs() < 0.5;
        Self {
            left: !near(rect.min_x(), frame.min_x()),
            right: !near(rect.max_x(), frame.max_x()),
            top: !near(rect.max_y(), frame.max_y()),
            bottom: !near(rect.min_y(), frame.min_y()),
        }
    }
}

/// Which dimensions of a result take gaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GapDimensions {
    None,
    Vertical,
    Both,
}

/// Inset `rect` by `gap` on each applicable side, then give back half a gap
/// on shared edges, as Rectangle's `GapCalculation.applyGaps`.
pub fn apply_gaps(
    rect: Rect,
    dimensions: GapDimensions,
    shared: Edges,
    gap: f64,
    skip_top: bool,
) -> Rect {
    if gap <= 0.0 || dimensions == GapDimensions::None {
        return rect;
    }
    let half = gap / 2.0;
    let horizontal = dimensions == GapDimensions::Both;
    let mut out = rect;
    if horizontal {
        out.x += gap;
        out.width -= gap * 2.0;
        if shared.left {
            out.x -= half;
            out.width += half;
        }
        if shared.right {
            out.width += half;
        }
    }
    out.y += gap;
    out.height -= gap * 2.0;
    if shared.bottom {
        out.y -= half;
        out.height += half;
    }
    if shared.top {
        out.height += half;
    }
    if skip_top && !shared.top {
        out.height += gap;
    }
    out
}

/// Where a window lands when moved from `source` to `destination` (both
/// usable screen frames), as Rectangle's `DisplayTransfer`: on each axis an
/// edge-hugging window keeps hugging, a spanning window keeps spanning and a
/// floating window keeps its relative centre. Returns the frame and whether
/// it touched every edge (then the caller maximizes instead).
pub fn transfer(window: Rect, source: Rect, destination: Rect, tolerance: f64) -> (Rect, bool) {
    if source.width <= 0.0
        || source.height <= 0.0
        || destination.width <= 0.0
        || destination.height <= 0.0
    {
        return (window, false);
    }
    let mut horizontal = transfer_span(
        (window.x, window.width),
        (source.x, source.width),
        (destination.x, destination.width),
        tolerance,
    );
    let mut vertical = transfer_span(
        (window.y, window.height),
        (source.y, source.height),
        (destination.y, destination.height),
        tolerance,
    );
    let changes_orientation = (source.width > source.height
        && destination.height > destination.width)
        || (source.height > source.width && destination.width > destination.height);
    if changes_orientation {
        if horizontal.1 == Contact::Both && vertical.1.is_one_edge() {
            horizontal.0 = centered(
                window.width,
                horizontal.0,
                (destination.x, destination.width),
            );
        } else if vertical.1 == Contact::Both && horizontal.1.is_one_edge() {
            vertical.0 = centered(
                window.height,
                vertical.0,
                (destination.y, destination.height),
            );
        }
    }
    let all = horizontal.1 == Contact::Both && vertical.1 == Contact::Both;
    (
        Rect::new(horizontal.0.0, vertical.0.0, horizontal.0.1, vertical.0.1),
        all,
    )
}

/// (origin, length) on one axis.
type Span = (f64, f64);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Contact {
    Neither,
    Start,
    End,
    Both,
}

impl Contact {
    fn is_one_edge(self) -> bool {
        matches!(self, Self::Start | Self::End)
    }
}

fn transfer_span(window: Span, source: Span, destination: Span, tolerance: f64) -> (Span, Contact) {
    let start_inset = window.0 - source.0;
    let end_inset = (source.0 + source.1) - (window.0 + window.1);
    let against_start = start_inset <= tolerance;
    let against_end = end_inset <= tolerance;
    if against_start && against_end {
        let start = start_inset.clamp(0.0, destination.1 / 2.0);
        let end = end_inset.clamp(0.0, destination.1 / 2.0);
        return (
            (destination.0 + start, destination.1 - start - end),
            Contact::Both,
        );
    }
    let length = window.1.min(destination.1);
    let slack = destination.1 - length;
    if against_start {
        return (
            (destination.0 + start_inset.clamp(0.0, slack), length),
            Contact::Start,
        );
    }
    if against_end {
        return (
            (
                destination.0 + destination.1 - length - end_inset.clamp(0.0, slack),
                length,
            ),
            Contact::End,
        );
    }
    let center = (window.0 + window.1 / 2.0 - source.0) / source.1;
    let origin = destination.0 + center * destination.1 - length / 2.0;
    (
        (origin.clamp(destination.0, destination.0 + slack), length),
        Contact::Neither,
    )
}

fn centered(length: f64, spanned: Span, destination: Span) -> Span {
    if length < spanned.1 {
        (destination.0 + (destination.1 - length) / 2.0, length)
    } else {
        spanned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect::new(0.0, 0.0, 1000.0, 800.0);

    #[test]
    fn interior_edges_of_a_left_half() {
        let left = Rect::new(0.0, 0.0, 500.0, 800.0);
        assert_eq!(
            Edges::interior(&left, &SCREEN),
            Edges {
                right: true,
                ..Edges::default()
            }
        );
    }

    #[test]
    fn neighbours_end_up_a_full_gap_apart() {
        let gap = 10.0;
        let left = apply_gaps(
            Rect::new(0.0, 0.0, 500.0, 800.0),
            GapDimensions::Both,
            Edges::interior(&Rect::new(0.0, 0.0, 500.0, 800.0), &SCREEN),
            gap,
            false,
        );
        let right = apply_gaps(
            Rect::new(500.0, 0.0, 500.0, 800.0),
            GapDimensions::Both,
            Edges::interior(&Rect::new(500.0, 0.0, 500.0, 800.0), &SCREEN),
            gap,
            false,
        );
        assert_eq!(
            (
                left.x,
                right.x - left.max_x(),
                SCREEN.max_x() - right.max_x()
            ),
            (gap, gap, gap)
        );
    }

    #[test]
    fn vertical_only_gaps_keep_the_width() {
        let r = apply_gaps(
            SCREEN,
            GapDimensions::Vertical,
            Edges::default(),
            8.0,
            false,
        );
        assert_eq!(r, Rect::new(0.0, 8.0, 1000.0, 784.0));
    }

    #[test]
    fn transferred_floating_window_keeps_its_relative_centre() {
        let (r, all) = transfer(
            Rect::new(400.0, 300.0, 200.0, 200.0),
            SCREEN,
            Rect::new(1000.0, 0.0, 2000.0, 1000.0),
            4.0,
        );
        assert_eq!((r, all), (Rect::new(1900.0, 400.0, 200.0, 200.0), false));
    }

    #[test]
    fn transferred_full_window_touches_every_edge() {
        let (_, all) = transfer(SCREEN, SCREEN, Rect::new(1000.0, 0.0, 1600.0, 900.0), 4.0);
        assert!(all);
    }

    #[test]
    fn transferred_left_half_hugs_the_left_edge() {
        let (r, _) = transfer(
            Rect::new(0.0, 0.0, 500.0, 800.0),
            SCREEN,
            Rect::new(1000.0, 0.0, 400.0, 600.0),
            4.0,
        );
        assert_eq!(r, Rect::new(1000.0, 0.0, 400.0, 600.0));
    }
}
