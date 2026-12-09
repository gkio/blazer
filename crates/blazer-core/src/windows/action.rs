//! Every window action, identified by a stable kebab-case id
//! (`left-half`, `ninth-5`, `next-display`, `layout-2`) used in item keys,
//! hotkeys and the config's title table.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Position of a segment along the split axis (left/top first).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Segment {
    First,
    Center,
    Last,
}

/// A family of equal cells; cells are numbered 1.. in reading order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Grid {
    /// 3 × 2
    Sixths,
    /// 3 × 3
    Ninths,
    /// 4 × 2
    Eighths,
    /// 4 × 3
    Twelfths,
    /// 4 × 4
    Sixteenths,
}

impl Grid {
    pub const ALL: [Self; 5] = [
        Self::Sixths,
        Self::Ninths,
        Self::Eighths,
        Self::Twelfths,
        Self::Sixteenths,
    ];

    /// (columns, rows) on a landscape screen; portrait swaps them.
    pub const fn shape(self) -> (u8, u8) {
        match self {
            Self::Sixths => (3, 2),
            Self::Ninths => (3, 3),
            Self::Eighths => (4, 2),
            Self::Twelfths => (4, 3),
            Self::Sixteenths => (4, 4),
        }
    }

    pub const fn cells(self) -> u8 {
        let (c, r) = self.shape();
        c * r
    }

    /// Id prefix and key into the config's `grid_titles`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sixths => "sixth",
            Self::Ninths => "ninth",
            Self::Eighths => "eighth",
            Self::Twelfths => "twelfth",
            Self::Sixteenths => "sixteenth",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Half(Side),
    CenterHalf,
    Quarter(Corner),
    Third(Segment),
    TwoThirds(Segment),
    /// First, second, third or last fourth (0..=3).
    Fourth(u8),
    ThreeFourths(Segment),
    /// A cell (0-based, reading order) of a grid.
    Cell(Grid, u8),
    Maximize,
    AlmostMaximize,
    MaximizeHeight,
    Center,
    CenterProminently,
    Larger,
    Smaller,
    Move(Direction),
    NextDisplay,
    PreviousDisplay,
    Restore,
    /// A user layout from the config, by index.
    Layout(u16),
}

/// Built-in actions with fixed ids, in the order they are listed.
const NAMED: &[(&str, Action)] = &[
    ("left-half", Action::Half(Side::Left)),
    ("right-half", Action::Half(Side::Right)),
    ("top-half", Action::Half(Side::Top)),
    ("bottom-half", Action::Half(Side::Bottom)),
    ("center-half", Action::CenterHalf),
    ("top-left", Action::Quarter(Corner::TopLeft)),
    ("top-right", Action::Quarter(Corner::TopRight)),
    ("bottom-left", Action::Quarter(Corner::BottomLeft)),
    ("bottom-right", Action::Quarter(Corner::BottomRight)),
    ("first-third", Action::Third(Segment::First)),
    ("center-third", Action::Third(Segment::Center)),
    ("last-third", Action::Third(Segment::Last)),
    ("first-two-thirds", Action::TwoThirds(Segment::First)),
    ("center-two-thirds", Action::TwoThirds(Segment::Center)),
    ("last-two-thirds", Action::TwoThirds(Segment::Last)),
    ("first-fourth", Action::Fourth(0)),
    ("second-fourth", Action::Fourth(1)),
    ("third-fourth", Action::Fourth(2)),
    ("last-fourth", Action::Fourth(3)),
    ("first-three-fourths", Action::ThreeFourths(Segment::First)),
    (
        "center-three-fourths",
        Action::ThreeFourths(Segment::Center),
    ),
    ("last-three-fourths", Action::ThreeFourths(Segment::Last)),
    ("maximize", Action::Maximize),
    ("almost-maximize", Action::AlmostMaximize),
    ("maximize-height", Action::MaximizeHeight),
    ("center", Action::Center),
    ("center-prominently", Action::CenterProminently),
    ("larger", Action::Larger),
    ("smaller", Action::Smaller),
    ("move-left", Action::Move(Direction::Left)),
    ("move-right", Action::Move(Direction::Right)),
    ("move-up", Action::Move(Direction::Up)),
    ("move-down", Action::Move(Direction::Down)),
    ("next-display", Action::NextDisplay),
    ("previous-display", Action::PreviousDisplay),
    ("restore", Action::Restore),
];

const LAYOUT: &str = "layout";

impl Action {
    /// Parse an id; grid cells are `<grid>-<n>` (1-based), layouts
    /// `layout-<n>` (1-based).
    pub fn parse(id: &str) -> Option<Self> {
        if let Some(&(_, action)) = NAMED.iter().find(|(name, _)| *name == id) {
            return Some(action);
        }
        let (prefix, number) = id.rsplit_once('-')?;
        let n: u16 = number.parse().ok().filter(|&n| n >= 1)?;
        if prefix == LAYOUT {
            return Some(Self::Layout(n - 1));
        }
        let grid = Grid::ALL.into_iter().find(|g| g.name() == prefix)?;
        let cell = u8::try_from(n - 1).ok().filter(|&c| c < grid.cells())?;
        Some(Self::Cell(grid, cell))
    }

    /// Every built-in action (no layouts), in listing order.
    pub fn builtins() -> impl Iterator<Item = Self> {
        NAMED.iter().map(|&(_, a)| a).chain(
            Grid::ALL
                .into_iter()
                .flat_map(|g| (0..g.cells()).map(move |c| Self::Cell(g, c))),
        )
    }

    /// Whether repeating the action cycles window sizes (Rectangle's
    /// `RepeatedExecutionsCalculation`).
    pub fn cycles_size(self) -> bool {
        matches!(self, Self::Half(_) | Self::Quarter(_) | Self::CenterHalf)
    }

    pub fn is_display_move(self) -> bool {
        matches!(self, Self::NextDisplay | Self::PreviousDisplay)
    }
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cell(grid, cell) => write!(f, "{}-{}", grid.name(), cell + 1),
            Self::Layout(n) => write!(f, "{LAYOUT}-{}", n + 1),
            named => {
                let id = NAMED
                    .iter()
                    .find(|(_, a)| a == named)
                    .map_or("", |(id, _)| id);
                f.write_str(id)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_id_round_trips() {
        for action in Action::builtins() {
            assert_eq!(Action::parse(&action.to_string()), Some(action), "{action}");
        }
    }

    #[test]
    fn there_are_fifty_one_grid_cells() {
        let cells = Action::builtins()
            .filter(|a| matches!(a, Action::Cell(..)))
            .count();
        assert_eq!(cells, 6 + 9 + 8 + 12 + 16);
    }

    #[test]
    fn layouts_are_one_based() {
        assert_eq!(Action::parse("layout-1"), Some(Action::Layout(0)));
    }

    #[test]
    fn out_of_range_cells_are_rejected() {
        assert_eq!(Action::parse("ninth-10"), None);
    }
}
