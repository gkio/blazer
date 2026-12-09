//! Query the engine from a terminal with the built-in defaults (or the config
//! at `$BLAZER_CONFIG`): `cargo run --release --example query -- ar "1+2"`.

use std::path::PathBuf;
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let config: PathBuf = std::env::var_os("BLAZER_CONFIG")
        .map_or_else(|| "/nonexistent/config.toml".into(), PathBuf::from);
    let data = std::env::temp_dir().join("blazer-example");
    let started = Instant::now();
    let engine = blazer_core::Engine::new(&config, &data)?;
    println!("engine ready in {:?}", started.elapsed());
    for query in std::env::args().skip(1) {
        let started = Instant::now();
        let results = engine.query(&query);
        let elapsed = started.elapsed();
        println!("\n\"{query}\" ({elapsed:?})");
        for section in results.materialised() {
            println!("  {}", section.title);
            for item in section.items.iter().take(8) {
                println!("    {:<32} {:<14} {}", item.title, item.kind, item.key);
            }
        }
    }
    Ok(())
}
