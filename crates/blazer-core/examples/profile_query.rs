//! Profiling driver: repeats one root query so a sampler can attribute time.
//! `cargo run --profile bench --example profile_query -- "1+2" 20000`
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let text = args.first().map_or("a", String::as_str);
    let rounds: usize = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(10_000);
    let data = std::env::temp_dir().join("blazer-profile");
    let engine =
        blazer_core::Engine::new(Path::new("/nonexistent/config.toml"), &data).expect("engine");
    let mut rows = 0;
    for _ in 0..rounds {
        let results = engine.query(text);
        rows += (0..results.len().min(8))
            .filter_map(|i| results.item(i))
            .count();
    }
    println!("{rows}");
}
