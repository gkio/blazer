//! Expected frames are computed by hand from Rectangle's formulas on a
//! 1441 × 877 usable area (odd width, so every rounding rule shows).

use super::settings::tests::defaults;
use super::*;

const VISIBLE: Rect = Rect::new(0.0, 0.0, 1441.0, 877.0);
const SCREEN: Screen = Screen {
    frame: Rect::new(0.0, 0.0, 1441.0, 900.0),
    visible: VISIBLE,
};
/// A floating window for the actions that keep or nudge the current size.
const WINDOW: Rect = Rect::new(100.0, 100.0, 500.0, 400.0);

fn settings() -> Settings {
    Settings::from_config(&defaults()).unwrap()
}

fn run(
    history: &History,
    settings: &Settings,
    id: &str,
    frame: Rect,
    screens: &[Screen],
) -> Option<Target> {
    let context = Context {
        window: 1,
        frame,
        screens,
        cursor_screen: None,
    };
    arrange(Action::parse(id).expect(id), &context, settings, history)
}

fn once(id: &str) -> Option<Rect> {
    run(&History::new(8), &settings(), id, WINDOW, &[SCREEN]).map(|t| t.frame)
}

/// Press `id` repeatedly, each time from where the last press left the window.
fn presses(settings: &Settings, id: &str, times: usize) -> Vec<Rect> {
    let history = History::new(8);
    let mut frame = WINDOW;
    (0..times)
        .map(|_| {
            frame = run(&history, settings, id, frame, &[SCREEN]).unwrap().frame;
            frame
        })
        .collect()
}

fn r(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x, y, w, h)
}

#[test]
fn every_action_lands_where_rectangle_puts_it() {
    let table = [
        ("left-half", r(0.0, 0.0, 720.0, 877.0)),
        ("right-half", r(721.0, 0.0, 720.0, 877.0)),
        ("top-half", r(0.0, 439.0, 1441.0, 438.0)),
        ("bottom-half", r(0.0, 0.0, 1441.0, 438.0)),
        ("center-half", r(360.0, 0.0, 721.0, 877.0)),
        ("top-left", r(0.0, 439.0, 720.0, 438.0)),
        ("top-right", r(721.0, 439.0, 720.0, 438.0)),
        ("bottom-left", r(0.0, 0.0, 720.0, 438.0)),
        ("bottom-right", r(721.0, 0.0, 720.0, 438.0)),
        ("first-third", r(0.0, 0.0, 480.0, 877.0)),
        ("center-third", r(480.0, 0.0, 481.0, 877.0)),
        ("last-third", r(961.0, 0.0, 480.0, 877.0)),
        ("first-two-thirds", r(0.0, 0.0, 960.0, 877.0)),
        ("center-two-thirds", r(240.0, 0.0, 960.0, 877.0)),
        ("last-two-thirds", r(481.0, 0.0, 960.0, 877.0)),
        ("first-fourth", r(0.0, 0.0, 360.0, 877.0)),
        ("second-fourth", r(360.0, 0.0, 360.0, 877.0)),
        ("third-fourth", r(720.0, 0.0, 360.0, 877.0)),
        ("last-fourth", r(1081.0, 0.0, 360.0, 877.0)),
        ("first-three-fourths", r(0.0, 0.0, 1080.0, 877.0)),
        ("center-three-fourths", r(180.0, 0.0, 1080.75, 877.0)),
        ("last-three-fourths", r(361.0, 0.0, 1080.0, 877.0)),
        ("sixth-1", r(0.0, 439.0, 480.0, 438.0)),
        ("sixth-6", r(961.0, 0.0, 480.0, 438.0)),
        ("ninth-1", r(0.0, 585.0, 480.0, 292.0)),
        ("ninth-5", r(480.0, 292.0, 480.0, 292.0)),
        ("ninth-9", r(961.0, 0.0, 480.0, 292.0)),
        ("eighth-2", r(360.0, 439.0, 360.0, 438.0)),
        ("twelfth-7", r(720.0, 292.0, 360.0, 292.0)),
        ("sixteenth-16", r(1081.0, 0.0, 360.0, 219.0)),
        ("maximize", VISIBLE),
        ("almost-maximize", r(72.0, 44.0, 1297.0, 789.0)),
        ("maximize-height", r(100.0, 0.0, 500.0, 877.0)),
        ("center", r(471.0, 239.0, 500.0, 400.0)),
        ("center-prominently", r(471.0, 358.25, 500.0, 400.0)),
        ("larger", r(85.0, 85.0, 530.0, 430.0)),
        ("smaller", r(115.0, 115.0, 470.0, 370.0)),
        ("move-left", r(0.0, 239.0, 500.0, 400.0)),
        ("move-right", r(941.0, 239.0, 500.0, 400.0)),
        ("move-up", r(471.0, 477.0, 500.0, 400.0)),
        ("move-down", r(471.0, 0.0, 500.0, 400.0)),
    ];
    let wrong: Vec<_> = table
        .iter()
        .filter_map(|&(id, expected)| {
            let got = once(id);
            (got != Some(expected)).then_some((id, got, expected))
        })
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn repeated_left_half_cycles_half_two_thirds_third() {
    let widths: Vec<f64> = presses(&settings(), "left-half", 4)
        .iter()
        .map(|f| f.width)
        .collect();
    assert_eq!(widths, [720.0, 960.0, 480.0, 720.0]);
}

#[test]
fn repeated_first_third_walks_first_center_last() {
    let xs: Vec<f64> = presses(&settings(), "first-third", 4)
        .iter()
        .map(|f| f.x)
        .collect();
    assert_eq!(xs, [0.0, 480.0, 961.0, 0.0]);
}

#[test]
fn repeated_two_thirds_toggle_sides() {
    let xs: Vec<f64> = presses(&settings(), "first-two-thirds", 3)
        .iter()
        .map(|f| f.x)
        .collect();
    assert_eq!(xs, [0.0, 481.0, 0.0]);
}

#[test]
fn repeated_grid_cell_steps_in_reading_order() {
    let last = presses(&settings(), "ninth-9", 2)[1];
    assert_eq!(last, r(0.0, 585.0, 480.0, 292.0));
}

#[test]
fn no_repeat_mode_repeats_the_same_frame() {
    let mut c = defaults();
    c.repeat = RepeatMode::None;
    let frames = presses(&Settings::from_config(&c).unwrap(), "left-half", 2);
    assert_eq!(frames[0], frames[1]);
}

#[test]
fn moving_a_window_by_hand_ends_the_cycle() {
    let history = History::new(8);
    let s = settings();
    run(&history, &s, "left-half", WINDOW, &[SCREEN]);
    let moved = r(50.0, 0.0, 720.0, 877.0);
    let again = run(&history, &s, "left-half", moved, &[SCREEN]).unwrap();
    assert_eq!(again.frame.width, 720.0);
}

#[test]
fn read_back_frame_keeps_the_cycle_going() {
    let history = History::new(8);
    let s = settings();
    run(&history, &s, "left-half", WINDOW, &[SCREEN]);
    // The app snapped its width to a character grid.
    let snapped = r(0.0, 0.0, 714.0, 877.0);
    history.moved(1, snapped);
    let again = run(&history, &s, "left-half", snapped, &[SCREEN]).unwrap();
    assert_eq!(again.frame.width, 960.0);
}

#[test]
fn gaps_leave_a_full_gap_at_screen_edges_and_half_at_shared_ones() {
    let mut c = defaults();
    c.gap = 10.0;
    let s = Settings::from_config(&c).unwrap();
    let left = run(&History::new(8), &s, "left-half", WINDOW, &[SCREEN])
        .unwrap()
        .frame;
    assert_eq!(left, r(10.0, 10.0, 705.0, 857.0));
}

#[test]
fn maximize_takes_gaps_but_center_does_not() {
    let mut c = defaults();
    c.gap = 10.0;
    let s = Settings::from_config(&c).unwrap();
    let frame = |id| {
        run(&History::new(8), &s, id, WINDOW, &[SCREEN])
            .unwrap()
            .frame
    };
    assert_eq!(
        (frame("maximize"), frame("center")),
        (r(10.0, 10.0, 1421.0, 857.0), r(471.0, 239.0, 500.0, 400.0))
    );
}

#[test]
fn restore_returns_to_the_frame_before_arranging() {
    let history = History::new(8);
    let s = settings();
    let max = run(&history, &s, "maximize", WINDOW, &[SCREEN]).unwrap();
    let restored = run(&history, &s, "restore", max.frame, &[SCREEN]).unwrap();
    assert_eq!(restored.frame, WINDOW);
}

#[test]
fn restore_without_history_does_nothing() {
    assert_eq!(once("restore"), Some(WINDOW));
}

const EXTERNAL: Screen = Screen {
    frame: Rect::new(1441.0, 0.0, 1920.0, 1080.0),
    visible: Rect::new(1441.0, 0.0, 1920.0, 1080.0),
};

#[test]
fn next_display_keeps_a_left_half_against_the_left_edge() {
    let target = run(
        &History::new(8),
        &settings(),
        "next-display",
        r(0.0, 0.0, 720.0, 877.0),
        &[SCREEN, EXTERNAL],
    )
    .unwrap();
    assert_eq!(
        (target.frame, target.screen, target.settle),
        (r(1441.0, 0.0, 720.0, 1080.0), 1, true)
    );
}

#[test]
fn next_display_maximizes_a_window_filling_the_screen() {
    let target = run(
        &History::new(8),
        &settings(),
        "next-display",
        VISIBLE,
        &[SCREEN, EXTERNAL],
    )
    .unwrap();
    assert_eq!(target.frame, EXTERNAL.visible);
}

#[test]
fn next_display_needs_a_second_screen() {
    assert_eq!(once("next-display"), None);
}

#[test]
fn across_displays_sends_a_repeated_left_half_to_the_previous_screen() {
    let mut c = defaults();
    c.repeat = RepeatMode::AcrossDisplays;
    let s = Settings::from_config(&c).unwrap();
    let history = History::new(8);
    let screens = [SCREEN, EXTERNAL];
    let first = run(
        &history,
        &s,
        "left-half",
        r(1500.0, 100.0, 400.0, 400.0),
        &screens,
    )
    .unwrap();
    let second = run(&history, &s, "left-half", first.frame, &screens).unwrap();
    assert_eq!(
        (second.screen, second.frame),
        (0, r(721.0, 0.0, 720.0, 877.0))
    );
}

#[test]
fn switch_sides_moves_a_repeated_half_across() {
    let mut c = defaults();
    c.repeat = RepeatMode::SwitchSides;
    let xs: Vec<f64> = presses(&Settings::from_config(&c).unwrap(), "left-half", 2)
        .iter()
        .map(|f| f.x)
        .collect();
    assert_eq!(xs, [0.0, 721.0]);
}

#[test]
fn custom_layouts_use_top_left_fractions() {
    let mut c = defaults();
    c.layouts = vec![Layout {
        name: "Editor".into(),
        x: 0.0,
        y: 0.0,
        width: 0.7,
        height: 0.5,
    }];
    let s = Settings::from_config(&c).unwrap();
    let frame = run(&History::new(8), &s, "layout-1", WINDOW, &[SCREEN])
        .unwrap()
        .frame;
    assert_eq!(frame, r(0.0, 438.0, 1009.0, 439.0));
}

#[test]
fn already_in_place_means_nothing_to_write() {
    let target = run(
        &History::new(8),
        &settings(),
        "maximize",
        VISIBLE,
        &[SCREEN],
    )
    .unwrap();
    assert!(!target.set_size && !target.set_position && !target.settle);
}

#[test]
fn moving_without_resizing_writes_only_the_position() {
    let target = run(
        &History::new(8),
        &settings(),
        "move-left",
        WINDOW,
        &[SCREEN],
    )
    .unwrap();
    assert_eq!(
        (target.set_size, target.set_position, target.settle),
        (false, true, false)
    );
}

#[test]
fn portrait_screens_split_thirds_from_the_top() {
    let portrait = Screen {
        frame: r(0.0, 0.0, 900.0, 1600.0),
        visible: r(0.0, 0.0, 900.0, 1600.0),
    };
    let frame = run(
        &History::new(8),
        &settings(),
        "first-third",
        WINDOW,
        &[portrait],
    )
    .unwrap()
    .frame;
    assert_eq!(frame, r(0.0, 1067.0, 900.0, 533.0));
}

#[test]
fn icon_area_is_a_unit_rect_from_the_top_left() {
    let s = Settings::from_config(&defaults()).unwrap();
    let area =
        |id: &str| area(Action::parse(id).unwrap(), &s).map(|r| (r.x, r.y, r.width, r.height));
    assert_eq!(
        (area("left-half"), area("top-half"), area("center")),
        (Some((0.0, 0.0, 0.5, 1.0)), Some((0.0, 0.0, 1.0, 0.5)), None)
    );
}
