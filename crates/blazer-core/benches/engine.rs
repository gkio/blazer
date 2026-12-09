//! Latency of the hot paths, on this machine's real data.
//! `cargo bench -p blazer-core` (or `make bench`).

use std::path::Path;
use std::sync::LazyLock;

use blazer_core::Engine;
use blazer_core::config::Config;
use blazer_core::providers::{apps, calculator, scripts};

fn main() {
    divan::main();
}

fn defaults() -> Config {
    Config::from_overlay(None, "bench").expect("built-in defaults are valid")
}

/// An engine over the real application folders, with built-in defaults.
static ENGINE: LazyLock<Engine> = LazyLock::new(|| {
    let data = std::env::temp_dir().join("blazer-bench");
    Engine::new(Path::new("/nonexistent/config.toml"), &data).expect("engine starts")
});

/// Rows a launcher shows at once: what the UI builds per keystroke.
const VISIBLE_ROWS: usize = 8;

/// What a keystroke costs: rank, then build the visible rows.
fn visible(results: &blazer_core::results::ResultSet) -> usize {
    (0..results.len().min(VISIBLE_ROWS))
        .filter_map(|i| results.item(i))
        .count()
}

/// Keystroke to ranked results with the visible rows built.
#[divan::bench(args = ["a", "ar", "saf", "system settings", "xyz", "1+2", "5 km to miles"])]
fn query(bencher: divan::Bencher, text: &str) {
    let engine = &*ENGINE;
    bencher.bench(|| visible(&engine.query(divan::black_box(text))));
}

/// Full scan of the application folders (startup and every change).
/// Inside the Emoji & Symbols scope: "" browses all ~3,800 glyphs.
#[divan::bench(args = ["", "s", "smile", "wave", "cmd", "arrow right"])]
fn query_glyphs(bencher: divan::Bencher, text: &str) {
    let engine = &*ENGINE;
    let _ = engine.query_scope("glyphs", text); // build the index first
    bencher.bench(|| visible(&engine.query_scope("glyphs", divan::black_box(text))));
}

#[divan::bench(sample_count = 30)]
fn index_apps(bencher: divan::Bencher) {
    let config = defaults();
    let settings =
        apps::Settings::from_config(&config.providers.apps, config.ranking.keyword_weight);
    bencher.bench(|| apps::scan(&settings));
}

/// Evaluation alone, without the engine.
#[divan::bench(args = ["1+2", "10% of 200", "5 km to miles", "ar"])]
fn calculate(bencher: divan::Bencher, text: &str) {
    let calculator = calculator::Calculator::new(&defaults().providers.calculator);
    bencher.bench(|| calculator.evaluate(divan::black_box(text)));
}

/// Indexing a folder of 1,000 generated script commands.
#[divan::bench(sample_count = 20)]
fn index_scripts(bencher: divan::Bencher) {
    let dir = tempfile::tempdir().expect("temp dir");
    for i in 0..1_000 {
        std::fs::write(
            dir.path().join(format!("script-{i}.sh")),
            format!(
                "#!/bin/sh\n# @blazer.schemaVersion 1\n# @blazer.title Script {i}\n\
                 # @blazer.mode silent\n# @blazer.package Bench\necho {i}\n"
            ),
        )
        .expect("write script");
    }
    let config = defaults();
    let mut settings =
        scripts::Settings::from_config(&config.providers.scripts, config.ranking.keyword_weight);
    settings.directories = vec![dir.path().to_owned()];
    bencher.bench(|| scripts::scan(&settings));
}
