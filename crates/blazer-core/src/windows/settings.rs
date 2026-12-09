//! Window-management configuration (`[providers.windows]`) and its
//! resolved, validated form.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::geometry::Rect;
use super::screens::ScreenOrder;

/// What pressing the same action again does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RepeatMode {
    /// Cycle sizes on halves and corners, positions on thirds and fourths.
    Resize,
    /// Nothing: the window stays put.
    None,
    /// A repeated left/right half moves to the adjacent display.
    AcrossDisplays,
    /// Like `across-displays`, but cycles sizes at the outermost display.
    AcrossAndResize,
    /// Any repeated action moves the window to the next display.
    CycleDisplays,
    /// A repeated half switches to the opposite side.
    SwitchSides,
}

impl RepeatMode {
    pub fn cycles_sizes(self) -> bool {
        matches!(self, Self::Resize | Self::AcrossAndResize)
    }
}

/// A user-defined area: fractions of the usable screen, origin top-left.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Layout {
    /// The area in `frame`. Each edge is rounded on its own, so layouts that
    /// share an edge in fractions share it in points too.
    pub fn frame_in(&self, frame: Rect) -> Rect {
        let left = frame.min_x() + (self.x * frame.width).round();
        let right = frame.min_x() + ((self.x + self.width) * frame.width).round();
        let top = frame.max_y() - (self.y * frame.height).round();
        let bottom = frame.max_y() - ((self.y + self.height) * frame.height).round();
        Rect::new(left, bottom, right - left, top - bottom)
    }

    fn is_valid(&self) -> bool {
        let unit = |v: f64| (0.0..=1.0).contains(&v);
        unit(self.x)
            && unit(self.y)
            && self.width > 0.0
            && self.height > 0.0
            && unit(self.x + self.width)
            && unit(self.y + self.height)
    }
}

/// `[providers.windows]` as written in the config.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowsConfig {
    pub weight: f32,
    pub section_title: String,
    pub kind: String,
    pub icon: String,
    pub horizontal_split: f64,
    pub vertical_split: f64,
    pub gap: f64,
    pub skip_top_gap: bool,
    pub gaps_on_maximize: bool,
    pub almost_maximize_width: f64,
    pub almost_maximize_height: f64,
    pub prominent_lift: f64,
    pub size_step: f64,
    pub min_size_fraction: f64,
    pub edge_stick: f64,
    pub display_edge_tolerance: f64,
    pub repeat: RepeatMode,
    pub screen_order: ScreenOrder,
    pub cycle_sizes: Vec<String>,
    pub remembered_windows: usize,
    pub hidden: Vec<String>,
    pub layouts: Vec<Layout>,
    /// Action id → title.
    pub titles: BTreeMap<String, String>,
    /// Grid family (`sixth`, `ninth`...) → title with `{n}` for the cell.
    pub grid_titles: BTreeMap<String, String>,
    /// Action id → SF Symbol; others use `icon`.
    pub icons: BTreeMap<String, String>,
    /// Drag-to-edge snap areas.
    pub snap: super::snap::SnapConfig,
}

/// Everything the calculations need, in ready-to-use form.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub horizontal_split: f64,
    pub vertical_split: f64,
    pub gap: f64,
    pub skip_top_gap: bool,
    pub gaps_on_maximize: bool,
    pub almost_maximize_width: f64,
    pub almost_maximize_height: f64,
    pub prominent_lift: f64,
    pub size_step: f64,
    pub min_size_fraction: f64,
    pub edge_stick: f64,
    pub display_edge_tolerance: f64,
    pub repeat: RepeatMode,
    pub screen_order: ScreenOrder,
    /// Sizes a repeated half or corner cycles through, in cycle order.
    cycle_sizes: Vec<f64>,
    pub layouts: Vec<Layout>,
    pub snap: super::snap::Snap,
}

/// The size a first press of a half produces; cycles start after it.
const FIRST_SIZE: f64 = 0.5;

/// A config value that doesn't make sense, by field and value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid {field}: {value}")]
pub struct InvalidSetting {
    pub field: &'static str,
    pub value: String,
}

impl Settings {
    pub fn from_config(c: &WindowsConfig) -> Result<Self, InvalidSetting> {
        let invalid = |field, value: String| InvalidSetting { field, value };
        let mut sizes = c
            .cycle_sizes
            .iter()
            .map(|s| parse_fraction(s).ok_or_else(|| invalid("cycle_sizes", s.clone())))
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(bad) = c.layouts.iter().find(|l| !l.is_valid()) {
            return Err(invalid("layouts", bad.name.clone()));
        }
        for (field, value) in [
            ("horizontal_split", c.horizontal_split),
            ("vertical_split", c.vertical_split),
            ("almost_maximize_width", c.almost_maximize_width),
            ("almost_maximize_height", c.almost_maximize_height),
        ] {
            if !(value > 0.0 && value <= 1.0) {
                return Err(invalid(field, value.to_string()));
            }
        }
        // Rectangle's order: the first size, then larger ones ascending,
        // then the smaller ones ascending (½ → ⅔ → ¾ → ¼ → ⅓).
        sizes.sort_by(f64::total_cmp);
        sizes.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        let pivot = sizes.partition_point(|&s| s < FIRST_SIZE - 1e-9);
        sizes.rotate_left(pivot);
        Ok(Self {
            horizontal_split: c.horizontal_split,
            vertical_split: c.vertical_split,
            gap: c.gap,
            skip_top_gap: c.skip_top_gap,
            gaps_on_maximize: c.gaps_on_maximize,
            almost_maximize_width: c.almost_maximize_width,
            almost_maximize_height: c.almost_maximize_height,
            prominent_lift: c.prominent_lift,
            size_step: c.size_step,
            min_size_fraction: c.min_size_fraction,
            edge_stick: c.edge_stick,
            display_edge_tolerance: c.display_edge_tolerance,
            repeat: c.repeat,
            screen_order: c.screen_order,
            cycle_sizes: sizes,
            layouts: c.layouts.clone(),
            snap: super::snap::Snap::from_config(&c.snap)?,
        })
    }

    /// The size for the `count`-th repeat (1 = the second press).
    pub fn cycle_size(&self, count: u32) -> f64 {
        let n = self.cycle_sizes.len();
        if n == 0 {
            return FIRST_SIZE;
        }
        let starts_at_first = (self.cycle_sizes[0] - FIRST_SIZE).abs() < 1e-9;
        let count = count as usize;
        let step = if starts_at_first {
            count
        } else {
            count.saturating_sub(1)
        };
        self.cycle_sizes[step % n]
    }
}

impl<'de> Deserialize<'de> for ScreenOrder {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        const NAMES: &[&str] = &["rows", "left-edge", "center"];
        match String::deserialize(deserializer)?.as_str() {
            "rows" => Ok(Self::Rows),
            "left-edge" => Ok(Self::LeftEdge),
            "center" => Ok(Self::Center),
            other => Err(serde::de::Error::unknown_variant(other, NAMES)),
        }
    }
}

/// `"2/3"` → 0.666…; also plain decimals. Must lie strictly inside (0, 1).
fn parse_fraction(text: &str) -> Option<f64> {
    let value = match text.split_once('/') {
        Some((n, d)) => n.trim().parse::<f64>().ok()? / d.trim().parse::<f64>().ok()?,
        None => text.trim().parse().ok()?,
    };
    (value > 0.0 && value < 1.0).then_some(value)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::config::Config;

    pub(crate) fn defaults() -> WindowsConfig {
        Config::from_overlay(None, "test")
            .unwrap()
            .providers
            .windows
    }

    #[test]
    fn defaults_are_valid() {
        Settings::from_config(&defaults()).unwrap();
    }

    #[test]
    fn cycle_runs_half_then_larger_then_smaller() {
        let mut c = defaults();
        c.cycle_sizes = ["1/3", "1/2", "2/3", "1/4", "3/4"]
            .map(String::from)
            .to_vec();
        let s = Settings::from_config(&c).unwrap();
        let order: Vec<f64> = (0..5).map(|n| s.cycle_size(n)).collect();
        assert_eq!(order, [0.5, 2.0 / 3.0, 0.75, 0.25, 1.0 / 3.0]);
    }

    #[test]
    fn invalid_fraction_is_reported() {
        let mut c = defaults();
        c.cycle_sizes = vec!["3/2".into()];
        assert_eq!(
            Settings::from_config(&c),
            Err(InvalidSetting {
                field: "cycle_sizes",
                value: "3/2".into()
            })
        );
    }

    #[test]
    fn adjacent_layouts_share_an_edge_exactly() {
        let frame = Rect::new(0.0, 0.0, 1441.0, 877.0);
        let layout = |x: f64, width: f64| Layout {
            name: String::new(),
            x,
            y: 0.0,
            width,
            height: 1.0,
        };
        assert_eq!(
            layout(0.0, 0.7).frame_in(frame).max_x(),
            layout(0.7, 0.3).frame_in(frame).min_x()
        );
    }
}
