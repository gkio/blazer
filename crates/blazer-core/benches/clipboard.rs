//! Clipboard history hot paths: capturing a copy, and opening or searching
//! the history. `cargo bench -p blazer-core --bench clipboard`.

use std::path::Path;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicI64, Ordering};

use blazer_core::Engine;
use blazer_core::clipboard::{Capture, ClipboardStore, Data};
use blazer_core::config::Config;

fn main() {
    divan::main();
}

const HISTORY: usize = 1_000;

fn config() -> blazer_core::config::ClipboardConfig {
    let mut config = Config::from_overlay(None, "bench")
        .expect("built-in defaults are valid")
        .providers
        .clipboard;
    config.max_items = HISTORY;
    config
}

static CHANGE: AtomicI64 = AtomicI64::new(1);

fn copy(uti: &str, bytes: Vec<u8>) -> Capture {
    Capture {
        change_count: CHANGE.fetch_add(1, Ordering::Relaxed),
        source_app: Some("com.example.editor".into()),
        source_name: Some("Editor".into()),
        items: vec![vec![Data::bytes(uti, bytes)]],
    }
}

fn sentence(i: usize) -> String {
    format!(
        "Meeting notes {i}: invoice {} for project atlas, follow up Tuesday",
        i * 7
    )
}

/// A store already holding a full history, on disk.
fn full_store(dir: &Path) -> ClipboardStore {
    let store = ClipboardStore::open(Some(dir), &config(), 0).expect("store opens");
    for i in 0..HISTORY {
        store.capture(
            copy("public.utf8-plain-text", sentence(i).into_bytes()),
            i as u64,
        );
    }
    store.flush();
    store
}

/// Capturing a new text copy into a full history (persistence is queued).
#[divan::bench(sample_count = 2_000)]
fn capture_text(bencher: divan::Bencher) {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = full_store(dir.path());
    let mut n = HISTORY;
    bencher
        .with_inputs(|| {
            n += 1;
            copy("public.utf8-plain-text", sentence(n).into_bytes())
        })
        .bench_local_values(|capture| store.capture(capture, 10_000_000));
}

/// Copying text that is already in the history (moves it to the top).
#[divan::bench(sample_count = 2_000)]
fn capture_repeat(bencher: divan::Bencher) {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = full_store(dir.path());
    bencher
        .with_inputs(|| copy("public.utf8-plain-text", sentence(500).into_bytes()))
        .bench_local_values(|capture| store.capture(capture, 10_000_000));
}

/// Capturing a 10 MB image: hashed on the caller's thread, written later.
#[divan::bench(sample_count = 30)]
fn capture_image_10mb(bencher: divan::Bencher) {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = ClipboardStore::open(Some(dir.path()), &config(), 0).expect("store opens");
    let mut seed = 0u8;
    bencher
        .with_inputs(|| {
            seed = seed.wrapping_add(1);
            let mut image = vec![seed; 10 * 1024 * 1024];
            image[0] = 0x89; // never valid UTF-8
            copy("public.png", image)
        })
        .bench_local_values(|capture| store.capture(capture, 10_000_000));
}

/// An engine whose history holds `HISTORY` clips.
static ENGINE: LazyLock<(tempfile::TempDir, Engine)> = LazyLock::new(|| {
    let dir = tempfile::tempdir().expect("temp dir");
    let config = dir.path().join("config.toml");
    std::fs::write(
        &config,
        format!("[providers.clipboard]\nmax_items = {HISTORY}\n[providers.apps]\ndirectories = []\nextra = []\n"),
    )
    .expect("config written");
    let engine = Engine::new(&config, &dir.path().join("data")).expect("engine starts");
    for i in 0..HISTORY {
        engine.capture_clipboard(copy("public.utf8-plain-text", sentence(i).into_bytes()));
    }
    (dir, engine)
});

/// Opening Clipboard History: every clip, pinned then recent, materialised.
#[divan::bench]
fn browse_1000(bencher: divan::Bencher) {
    let engine = &ENGINE.1;
    bencher.bench(|| engine.query_scope("clipboard", ""));
}

/// Typing inside Clipboard History.
#[divan::bench(args = ["invoice", "atlas tue", "zzz"])]
fn search_1000(bencher: divan::Bencher, text: &str) {
    let engine = &ENGINE.1;
    bencher.bench(|| engine.query_scope("clipboard", divan::black_box(text)));
}

/// The preview pane shown again for a clip: a sentence, and 1 MB of text
/// (counted on its first preview; only the shown prefix is read again).
#[divan::bench(args = [64, 1_000_000])]
fn preview(bencher: divan::Bencher, bytes: usize) {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = ClipboardStore::open(Some(dir.path()), &config(), 0).expect("store opens");
    let text = "lorem ipsum ".repeat(bytes / 12 + 1);
    store.capture(copy("public.utf8-plain-text", text.into_bytes()), 1);
    store.flush();
    let id = store.index().entries[0].id;
    bencher.bench(|| store.details(divan::black_box(id), 20_000));
}

/// The first preview of each clip, as when arrowing through the history:
/// nothing about the clip has been counted yet.
#[divan::bench(args = [64, 1_000_000], sample_count = 30)]
fn preview_first(bencher: divan::Bencher, bytes: usize) {
    let dir = tempfile::tempdir().expect("temp dir");
    let store = ClipboardStore::open(Some(dir.path()), &config(), 0).expect("store opens");
    let text = "lorem ipsum ".repeat(bytes / 12 + 1);
    let n = AtomicI64::new(0);
    bencher
        .with_inputs(|| {
            let n = n.fetch_add(1, Ordering::Relaxed);
            store.capture(
                copy("public.utf8-plain-text", format!("{n} {text}").into_bytes()),
                1,
            );
            store.flush();
            store.index().entries[0].id
        })
        .bench_values(|id| store.details(id, 20_000));
}
