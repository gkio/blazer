//! Snap areas: drag a window to a screen edge or corner and it takes that
//! area, like Windows Snap and Magnet.
//!
//! While a window is dragged, the shell asks [`snap`] for the area under
//! the pointer on every drag event (it is pure and allocation-free) to show
//! a preview; on release it runs the area's action through
//! [`arrange`](super::arrange), so a snap behaves exactly like the hotkey.
//!
//! Each zone maps to a list of action ids. One id covers the whole zone;
//! several split an edge into equal segments along its length, so the
//! bottom edge can offer thirds by where along it the pointer is.

use serde::Deserialize;

use super::action::Action;
use super::calculate::{Input, calculate};
use super::gap_dimensions;
use super::geometry::{Edges, Rect, apply_gaps};
use super::screens::Screen;
use super::settings::{InvalidSetting, Settings};

/// `[providers.windows.snap]` as written in the config.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapConfig {
    pub enabled: bool,
    /// Points from a corner, along either edge, that count as the corner.
    pub corner_size: f64,
    /// Points from an edge that count as touching it.
    pub edge_margin: f64,
    pub zones: ZonesConfig,
}

/// Action ids per zone; an empty list disables the zone.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct ZonesConfig {
    pub top_left: Vec<String>,
    pub top_right: Vec<String>,
    pub bottom_left: Vec<String>,
    pub bottom_right: Vec<String>,
    pub top: Vec<String>,
    pub bottom: Vec<String>,
    pub left: Vec<String>,
    pub right: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Zone {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Top,
    Bottom,
    Left,
    Right,
}

const ZONES: usize = 8;

/// Snap settings, validated and ready to use.
#[derive(Debug, Clone, PartialEq)]
pub struct Snap {
    enabled: bool,
    corner_size: f64,
    edge_margin: f64,
    /// Per zone, in `Zone` order: (action id, action) segments.
    zones: [Vec<(String, Action)>; ZONES],
}

impl Snap {
    pub fn from_config(c: &SnapConfig) -> Result<Self, InvalidSetting> {
        let z = &c.zones;
        let lists = [
            &z.top_left,
            &z.top_right,
            &z.bottom_left,
            &z.bottom_right,
            &z.top,
            &z.bottom,
            &z.left,
            &z.right,
        ];
        let mut zones: [Vec<(String, Action)>; ZONES] = Default::default();
        for (slot, ids) in zones.iter_mut().zip(lists) {
            *slot = ids
                .iter()
                .map(|id| match Action::parse(id) {
                    // Moving to another display or restoring has no area
                    // to preview.
                    Some(action) if !action.is_display_move() && action != Action::Restore => {
                        Ok((id.clone(), action))
                    }
                    _ => Err(InvalidSetting {
                        field: "snap.zones",
                        value: id.clone(),
                    }),
                })
                .collect::<Result<_, _>>()?;
        }
        Ok(Self {
            enabled: c.enabled,
            corner_size: c.corner_size,
            edge_margin: c.edge_margin,
            zones,
        })
    }

    /// The zone under `(x, y)` on `frame`, and how far along the zone's
    /// edge the point is (0 at the left or top end, 1 at the other).
    fn zone(&self, x: f64, y: f64, frame: &Rect) -> Option<(Zone, f64)> {
        let (left, right) = (x - frame.min_x(), frame.max_x() - x);
        let (bottom, top) = (y - frame.min_y(), frame.max_y() - y);
        let on = |distance: f64| distance <= self.edge_margin;
        let near = |distance: f64| distance <= self.corner_size;
        let corner = match () {
            () if (on(left) && near(top)) || (on(top) && near(left)) => Some(Zone::TopLeft),
            () if (on(right) && near(top)) || (on(top) && near(right)) => Some(Zone::TopRight),
            () if (on(left) && near(bottom)) || (on(bottom) && near(left)) => {
                Some(Zone::BottomLeft)
            }
            () if (on(right) && near(bottom)) || (on(bottom) && near(right)) => {
                Some(Zone::BottomRight)
            }
            () => None,
        };
        if let Some(zone) = corner {
            return Some((zone, 0.0));
        }
        let across = (x - frame.min_x()) / frame.width;
        let down = (frame.max_y() - y) / frame.height;
        match () {
            () if on(top) => Some((Zone::Top, across)),
            () if on(bottom) => Some((Zone::Bottom, across)),
            () if on(left) => Some((Zone::Left, down)),
            () if on(right) => Some((Zone::Right, down)),
            () => None,
        }
    }
}

/// The area a window dragged to `(x, y)` would take.
#[derive(Debug, Clone, PartialEq)]
pub struct SnapTarget<'a> {
    /// The action to run on release (`arrange_window`).
    pub action: &'a str,
    /// Where the window would go, for the preview (Cocoa coordinates).
    pub frame: Rect,
    /// Index into the screens passed in.
    pub screen: usize,
}

/// The snap area under the pointer at `(x, y)` (Cocoa coordinates) for a
/// window currently at `window`, or `None` away from every edge.
pub fn snap<'a>(
    x: f64,
    y: f64,
    window: Rect,
    screens: &[Screen],
    settings: &'a Settings,
) -> Option<SnapTarget<'a>> {
    let snap = &settings.snap;
    if !snap.enabled {
        return None;
    }
    let screen = screens.iter().position(|s| {
        let f = &s.frame;
        x >= f.min_x() && x <= f.max_x() && y >= f.min_y() && y <= f.max_y()
    })?;
    let (zone, along) = snap.zone(x, y, &screens[screen].frame)?;
    let segments = &snap.zones[zone as usize];
    if segments.is_empty() {
        return None;
    }
    // Truncation is the intent: which equal segment `along` falls in.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "along is in 0..=1 and segment counts are tiny"
    )]
    let index = ((along * segments.len() as f64) as usize).min(segments.len() - 1);
    let (id, action) = &segments[index];
    let visible = screens[screen].visible;
    let placement = calculate(&Input {
        action: *action,
        window,
        visible,
        repeat: None,
        settings,
    })?;
    let frame = apply_gaps(
        placement.frame,
        gap_dimensions(placement.position, settings),
        Edges::interior(&placement.frame, &visible),
        settings.gap,
        settings.skip_top_gap,
    );
    Some(SnapTarget {
        action: id,
        frame,
        screen,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::windows::{Context, History, arrange};

    fn config() -> crate::windows::WindowsConfig {
        Config::from_overlay(None, "test")
            .unwrap()
            .providers
            .windows
    }

    fn settings() -> Settings {
        Settings::from_config(&config()).unwrap()
    }

    /// A 1440×900 display with a 25 pt menu bar; a second one to its right.
    fn screens() -> [Screen; 2] {
        let screen = |x: f64| Screen {
            frame: Rect {
                x,
                y: 0.0,
                width: 1440.0,
                height: 900.0,
            },
            visible: Rect {
                x,
                y: 0.0,
                width: 1440.0,
                height: 875.0,
            },
        };
        [screen(0.0), screen(1440.0)]
    }

    const WINDOW: Rect = Rect {
        x: 300.0,
        y: 200.0,
        width: 800.0,
        height: 500.0,
    };

    fn action_at(x: f64, y: f64) -> Option<String> {
        let settings = settings();
        snap(x, y, WINDOW, &screens(), &settings).map(|t| t.action.to_owned())
    }

    #[test]
    fn a_corner_takes_its_quarter() {
        assert_eq!(action_at(2.0, 898.0).as_deref(), Some("top-left"));
    }

    #[test]
    fn the_left_edge_takes_the_left_half() {
        let settings = settings();
        let target = snap(2.0, 450.0, WINDOW, &screens(), &settings).unwrap();
        assert_eq!(
            (target.action, target.frame),
            (
                "left-half",
                Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 720.0,
                    height: 875.0
                }
            )
        );
    }

    #[test]
    fn the_bottom_edge_picks_a_third_by_position() {
        let picks: Vec<Option<String>> = [100.0, 720.0, 1300.0].map(|x| action_at(x, 2.0)).into();
        assert_eq!(
            picks,
            [
                Some("first-third"),
                Some("center-third"),
                Some("last-third")
            ]
            .map(|a| a.map(str::to_owned))
        );
    }

    #[test]
    fn away_from_the_edges_nothing_snaps() {
        assert_eq!(action_at(700.0, 450.0), None);
    }

    #[test]
    fn the_second_display_snaps_on_its_own_edges() {
        let settings = settings();
        let target = snap(1442.0, 450.0, WINDOW, &screens(), &settings).unwrap();
        assert_eq!((target.action, target.screen), ("left-half", 1));
    }

    #[test]
    fn the_preview_is_where_the_window_goes() {
        let settings = settings();
        let screens = screens();
        let preview = snap(2.0, 450.0, WINDOW, &screens, &settings).unwrap();
        let context = Context {
            window: 1,
            frame: WINDOW,
            screens: &screens,
            cursor_screen: None,
        };
        let placed = arrange(
            Action::parse(preview.action).unwrap(),
            &context,
            &settings,
            &History::new(8),
        )
        .unwrap();
        assert_eq!(preview.frame, placed.frame);
    }

    #[test]
    fn snapping_can_be_turned_off() {
        let mut c = config();
        c.snap.enabled = false;
        let settings = Settings::from_config(&c).unwrap();
        assert!(snap(2.0, 450.0, WINDOW, &screens(), &settings).is_none());
    }

    #[test]
    fn unknown_zone_actions_are_rejected() {
        let mut c = config();
        c.snap.zones.left = vec!["sideways".into()];
        assert!(Settings::from_config(&c).is_err());
    }

    #[test]
    fn display_moves_cannot_be_snap_areas() {
        let mut c = config();
        c.snap.zones.top = vec!["next-display".into()];
        assert!(Settings::from_config(&c).is_err());
    }
}
