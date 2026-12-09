//! Profiling driver: repeats one scoped query so a sampler can attribute time.
//! `cargo run --release --example profile_scope -- glyphs s 20000`
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (scope, text) = (
        args.first().map_or("glyphs", String::as_str),
        args.get(1).map_or("s", String::as_str),
    );
    let rounds: usize = args.get(2).and_then(|n| n.parse().ok()).unwrap_or(10_000);
    let data = std::env::temp_dir().join("blazer-profile");
    let engine =
        blazer_core::Engine::new(Path::new("/nonexistent/config.toml"), &data).expect("engine");
    let mut rows = 0;
    for _ in 0..rounds {
        let results = engine.query_scope(scope, text);
        rows += (0..results.len().min(8))
            .filter_map(|i| results.item(i))
            .count();
    }
    println!("{rows}");
}
