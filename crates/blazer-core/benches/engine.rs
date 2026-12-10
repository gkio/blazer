//! Latency of the hot paths, on this machine's real data.
//! `cargo bench -p blazer-core` (or `make bench`).

use std::fmt::Write;
use std::path::Path;
use std::sync::LazyLock;

use blazer_core::Engine;
use blazer_core::config::Config;
use blazer_core::model::Outcome;
use blazer_core::provider::Host;
use blazer_core::providers::{apps, calculator, scripts};
use blazer_core::snippets::expander::Input;
use blazer_core::snippets::{self, Snippets};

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
#[divan::bench(args = ["a", "ar", "saf", "system settings", "xyz", "1+2", "5 km to miles", "100 usd to eur", "days until dec 25", "now + 3 weeks", "time in tokyo", "3pm london in new york", "3pm london", "3 pst"])]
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
    let calculator = calculator::Calculator::new(&defaults().providers.calculator, None);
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

struct NoHost;

impl Host for NoHost {
    fn invalidated(&self) {}
    fn outcome(&self, _: Outcome) {}
}

/// A snippet store with 1,000 keywords (half whole-word, a quarter
/// case-propagating), in a temporary folder.
static SNIPPETS: LazyLock<(tempfile::TempDir, Snippets)> = LazyLock::new(|| {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut toml = String::new();
    for i in 0..1_000 {
        let _ = write!(
            toml,
            "[[snippets]]\nname = \"S{i}\"\nkeyword = \";k{i}x\"\ntext = \"expansion {i}\"\n\
             word = {}\npropagate_case = {}\n",
            i % 2 == 0,
            i % 4 == 0,
        );
    }
    std::fs::write(dir.path().join("bench.toml"), toml).expect("write snippets");
    let config = defaults();
    let mut settings = snippets::Settings::from_config(
        &config.providers.snippets,
        &config.placeholders,
        config.ranking.keyword_weight,
    )
    .expect("valid defaults");
    settings.directories = vec![dir.path().to_owned()];
    let store = Snippets::new(settings, std::sync::Arc::new(NoHost));
    (dir, store)
});

fn key(c: &str) -> Input<'_> {
    Input::Key {
        chars: Some(c),
        key_code: 0,
        command: false,
        secure: false,
    }
}

/// One keystroke of ordinary typing (nothing expands): the common case.
#[divan::bench]
fn snippet_keystroke(bencher: divan::Bencher) {
    let store = &SNIPPETS.1;
    let text: Vec<String> = "the quick brown fox; jumps over the lazy dog, k12 ;k9 "
        .chars()
        .map(String::from)
        .collect();
    let mut i = 0;
    bencher.bench_local(|| {
        let c = &text[i % text.len()];
        i += 1;
        store.handle(key(divan::black_box(c)))
    });
}

/// Typing a whole keyword: five keystrokes, the last one expands.
#[divan::bench]
fn snippet_expansion(bencher: divan::Bencher) {
    let store = &SNIPPETS.1;
    bencher.bench_local(|| {
        [" ", ";", "k", "5", "x"]
            .into_iter()
            .filter_map(|c| store.handle(key(divan::black_box(c))))
            .count()
    });
}

/// Bold-letter ranges for one visible row.
#[divan::bench(args = [("saf", "Safari"), ("vsc", "Visual Studio Code"), ("cr", "Café 🚀 Rust")])]
fn highlights(bencher: divan::Bencher, (query, title): (&str, &str)) {
    bencher.bench(|| blazer_core::query::highlights(divan::black_box(query), title));
}
