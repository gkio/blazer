//! Window arrangement latency. Budget: under 1 µs per press in the core.

use blazer_core::Engine;
use blazer_core::windows::{self, Context, History, Rect, Screen, Settings};

fn main() {
    divan::main();
}

const LAPTOP: Screen = Screen {
    frame: Rect::new(0.0, 0.0, 1512.0, 982.0),
    visible: Rect::new(0.0, 0.0, 1512.0, 949.0),
};
const MONITOR: Screen = Screen {
    frame: Rect::new(1512.0, 0.0, 2560.0, 1440.0),
    visible: Rect::new(1512.0, 0.0, 2560.0, 1415.0),
};
const SCREENS: [Screen; 2] = [LAPTOP, MONITOR];

fn settings() -> Settings {
    let config = blazer_core::config::Config::from_overlay(None, "bench").expect("defaults");
    Settings::from_config(&config.providers.windows).expect("valid settings")
}

/// The geometry alone, per action. Each press starts from the frame the
/// previous one produced, so repeat cycling is exercised too.
#[divan::bench(args = ["left-half", "first-third", "ninth-5", "center", "next-display"])]
fn arrange(bencher: divan::Bencher, id: &str) {
    let settings = settings();
    let history = History::new(512);
    let action = windows::Action::parse(id).expect("known action");
    let mut frame = Rect::new(200.0, 150.0, 800.0, 600.0);
    bencher.bench_local(|| {
        let context = Context {
            window: 42,
            frame,
            screens: &SCREENS,
            cursor_screen: None,
        };
        if let Some(target) = windows::arrange(action, &context, &settings, &history) {
            frame = target.frame;
        }
    });
}

/// Through the engine: id parsing and the catalog load included.
#[divan::bench(args = ["left-half", "sixteenth-11", "next-display"])]
fn engine_arrange_window(bencher: divan::Bencher, id: &str) {
    let dir = tempfile::tempdir().expect("temp dir");
    let engine = Engine::new(&dir.path().join("config.toml"), dir.path()).expect("engine");
    let mut frame = Rect::new(200.0, 150.0, 800.0, 600.0);
    bencher.bench_local(|| {
        let context = Context {
            window: 42,
            frame,
            screens: &SCREENS,
            cursor_screen: None,
        };
        if let Some(target) = engine.arrange_window(divan::black_box(id), &context) {
            frame = target.frame;
        }
    });
}

/// One drag event: the snap area (and preview frame) under the pointer.
/// Pointers: left edge, bottom edge (thirds), a corner, and open space.
#[divan::bench(args = [(2.0, 400.0), (700.0, 2.0), (2.0, 980.0), (700.0, 400.0)])]
fn snap(bencher: divan::Bencher, (x, y): (f64, f64)) {
    let settings = settings();
    let window = Rect::new(200.0, 150.0, 800.0, 600.0);
    bencher.bench_local(|| {
        windows::snap(
            divan::black_box(x),
            divan::black_box(y),
            window,
            &SCREENS,
            &settings,
        )
        .is_some()
    });
}
