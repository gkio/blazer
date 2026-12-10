//! End-to-end behaviour of the engine through its public interface.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use blazer_core::model::{Accessory, Effect, Outcome, ScopeLayout, ToastStyle};
use blazer_core::snippets::expander::Input as KeyboardInput;
use blazer_core::snippets::{Expansion, ExpansionBody, Injection, Method};
use blazer_core::{Engine, EngineError, Listener};

struct Fixture {
    root: tempfile::TempDir,
    engine: Engine,
}

impl Fixture {
    fn new() -> Self {
        Self::with_apps(&[
            "Arc",
            "Archive Utility",
            "Safari",
            "Activity Monitor",
            "Calendar",
            "Contacts",
        ])
    }

    fn with_apps(apps: &[&str]) -> Self {
        Self::with_apps_config(apps, "")
    }

    /// `apps_config`: extra keys for the `[providers.apps]` table.
    fn with_apps_config(apps: &[&str], apps_config: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let apps_dir = root.path().join("Applications");
        for name in apps {
            make_bundle(&apps_dir, name);
        }
        let scripts_dir = root.path().join("scripts");
        std::fs::create_dir_all(&scripts_dir).unwrap();
        write_script(
            &scripts_dir.join("hello.sh"),
            "Say Hello",
            "silent",
            "echo hello from blazer",
        );
        let snippets_dir = root.path().join("snippets");
        std::fs::create_dir_all(&snippets_dir).unwrap();
        std::fs::write(snippets_dir.join("mail.toml"), SNIPPETS).unwrap();
        let config = format!(
            "[providers.apps]\ndirectories = [{apps:?}]\nextra = []\n{apps_config}\
             [providers.scripts]\ndirectories = [{scripts:?}]\n\
             [providers.snippets]\ndirectories = [{snippets:?}]\nwatch_debounce_ms = 50\n\
             [ranking]\nfrecency_write_delay_ms = 10\n",
            apps = apps_dir.display().to_string(),
            scripts = scripts_dir.display().to_string(),
            snippets = snippets_dir.display().to_string(),
        );
        std::fs::write(root.path().join("config.toml"), config).unwrap();
        let engine =
            Engine::new(&root.path().join("config.toml"), &root.path().join("data")).unwrap();
        Self { root, engine }
    }

    fn titles(&self, query: &str) -> Vec<String> {
        self.engine
            .query(query)
            .materialised()
            .into_iter()
            .flat_map(|s| s.items)
            .map(|i| i.title)
            .collect()
    }

    /// Key of `title` once the background watcher has indexed it.
    fn indexed_key(&self, title: &str) -> String {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !self.titles(title).iter().any(|t| t == title) {
            assert!(
                std::time::Instant::now() < deadline,
                "{title} never indexed"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        self.key_of(title)
    }

    fn key_of(&self, title: &str) -> String {
        self.engine.query(title).materialised()[0]
            .items
            .iter()
            .find(|i| i.title == title)
            .unwrap()
            .key
            .clone()
    }

    fn config_path(&self) -> PathBuf {
        self.root.path().join("config.toml")
    }

    /// The engine shared and watching its config, with every event recorded.
    fn watching(self) -> (tempfile::TempDir, Arc<Engine>, mpsc::Receiver<Event>) {
        let (tx, rx) = mpsc::channel();
        let engine = Arc::new(self.engine);
        engine.set_listener(Some(Arc::new(Record(Mutex::new(tx)))));
        engine.watch_config(Duration::from_millis(50)).unwrap();
        (self.root, engine, rx)
    }
}

#[derive(Debug)]
enum Event {
    Invalidated,
    Outcome(Outcome),
    ConfigChanged,
}

struct Record(Mutex<Sender<Event>>);

impl Listener for Record {
    fn invalidated(&self) {
        let _ = self.0.lock().unwrap().send(Event::Invalidated);
    }
    fn outcome(&self, outcome: Outcome) {
        let _ = self.0.lock().unwrap().send(Event::Outcome(outcome));
    }
    fn config_changed(&self) {
        let _ = self.0.lock().unwrap().send(Event::ConfigChanged);
    }
}

/// The first event matching `pred` within `limit`, skipping others.
fn next_event(
    rx: &mpsc::Receiver<Event>,
    limit: Duration,
    pred: impl Fn(&Event) -> bool,
) -> Option<Event> {
    let deadline = std::time::Instant::now() + limit;
    loop {
        let left = deadline.checked_duration_since(std::time::Instant::now())?;
        match rx.recv_timeout(left) {
            Ok(event) if pred(&event) => return Some(event),
            Ok(_) => {}
            Err(_) => return None,
        }
    }
}

fn append(path: &Path, text: &str) {
    let mut current = std::fs::read_to_string(path).unwrap();
    current.push_str(text);
    std::fs::write(path, current).unwrap();
}

/// Snippet definitions every fixture starts with.
const SNIPPETS: &str = r#"
[[snippets]]
name = "Signature"
keyword = ";sig"
text = "Best,\n{cursor}G"

[[snippets]]
name = "Greeting"
keyword = ";hi"
text = "Hello {argument name=\"who\"}!"

[[snippets]]
name = "Paste Clipboard"
keyword = ";cb"
text = "pasted: {clipboard}"

[[snippets]]
name = "Previous Copy"
keyword = ";old"
text = "{clipboard offset=1}"

[[snippets]]
name = "Shrug"
keyword = "shrug"
word = true
text = "¯\\_(ツ)_/¯"
"#;

fn make_bundle(dir: &Path, name: &str) {
    let contents = dir.join(format!("{name}.app/Contents"));
    std::fs::create_dir_all(&contents).unwrap();
    let mut dict = plist::Dictionary::new();
    dict.insert(
        "CFBundleIdentifier".into(),
        format!("test.{}", name.replace(' ', "")).into(),
    );
    plist::to_file_xml(contents.join("Info.plist"), &dict).unwrap();
}

fn write_script(path: &Path, title: &str, mode: &str, body: &str) {
    write_script_with(path, title, mode, "", body);
}

/// A script command; `metadata` holds extra `# @blazer.*` lines.
fn write_script_with(path: &Path, title: &str, mode: &str, metadata: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let source = format!(
        "#!/bin/sh\n# @blazer.schemaVersion 1\n# @blazer.title {title}\n# @blazer.mode {mode}\n{metadata}{body}\n"
    );
    std::fs::write(path, source).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

struct Collect(Mutex<Sender<Outcome>>);

impl Listener for Collect {
    fn invalidated(&self) {}
    fn outcome(&self, outcome: Outcome) {
        let _ = self.0.lock().unwrap().send(outcome);
    }
}

struct Invalidated(Mutex<Sender<()>>);

impl Listener for Invalidated {
    fn invalidated(&self) {
        let _ = self.0.lock().unwrap().send(());
    }
    fn outcome(&self, _: Outcome) {}
}

#[test]
fn prefix_matches_rank_before_fuzzy_matches() {
    let titles = Fixture::new().titles("ar");
    assert_eq!(&titles[..2], ["Arc", "Archive Utility"]);
}

/// A match that starts a word ("Activity Monitor") ranks above a mid-word
/// one ("Safari") for "ar".
#[test]
fn word_anchored_matches_rank_before_mid_word_ones() {
    let titles = Fixture::new().titles("ar");
    let position = |t: &str| {
        titles
            .iter()
            .position(|x| x == t)
            .unwrap_or_else(|| panic!("{t} missing from {titles:?}"))
    };
    assert!(
        position("Activity Monitor") < position("Safari"),
        "{titles:?}"
    );
}

#[test]
fn exact_match_ranks_first() {
    assert_eq!(Fixture::new().titles("safari")[0], "Safari");
}

#[test]
fn empty_query_has_no_sections() {
    assert!(Fixture::new().engine.query("  ").materialised().is_empty());
}

#[test]
fn generations_increase() {
    let f = Fixture::new();
    let (a, b) = (
        f.engine.query("a").generation,
        f.engine.query("a").generation,
    );
    assert!(b > a);
}

#[test]
fn calculator_answer_is_pinned_in_its_own_section() {
    let sections = Fixture::new().engine.query("1+2").materialised();
    assert_eq!(
        (
            sections[0].title.as_str(),
            sections[0].items[0].title.as_str()
        ),
        ("Calculator", "3")
    );
}

fn section_titles(f: &Fixture, query: &str) -> Vec<(String, Vec<String>)> {
    f.engine
        .query(query)
        .materialised()
        .into_iter()
        .map(|s| (s.title, s.items.into_iter().map(|i| i.title).collect()))
        .collect()
}

#[test]
fn root_results_start_with_a_single_top_hit() {
    let f = grouped();
    let sections = section_titles(&f, "safari");
    assert_eq!(
        sections[0],
        ("Top Hit".to_owned(), vec!["Safari".to_owned()])
    );
}

#[test]
fn remaining_results_are_grouped_by_provider_in_order_of_their_best_hit() {
    let f = grouped();
    // "a": an app is the top hit, and the other apps (prefix matches) are
    // the best remaining results, so Applications comes next. Every
    // provider gets exactly one section.
    let sections = section_titles(&f, "a");
    let titles: Vec<&str> = sections.iter().map(|(t, _)| t.as_str()).collect();
    let mut unique = titles.clone();
    unique.sort_unstable();
    unique.dedup();
    assert!(
        titles.starts_with(&["Top Hit", "Applications"]) && unique.len() == titles.len(),
        "{titles:?}"
    );
}

#[test]
fn pinned_answers_stay_above_the_top_hit() {
    let f = grouped();
    let titles: Vec<String> = section_titles(&f, "1+2")
        .into_iter()
        .map(|(title, _)| title)
        .collect();
    assert_eq!(titles.first().map(String::as_str), Some("Calculator"));
}

/// A fixture with Spotlight-style grouping turned on.
fn grouped() -> Fixture {
    let f = Fixture::new();
    append(&f.config_path(), "[search]\ngroup_by_provider = true\n");
    f.engine.reload().unwrap();
    f
}

#[test]
fn results_are_one_ranked_list_by_default() {
    let f = Fixture::new();
    let titles: Vec<String> = section_titles(&f, "sa")
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    assert_eq!(titles, ["Results"]);
}

#[test]
fn app_names_are_not_calculated() {
    assert!(
        Fixture::new()
            .engine
            .query("ar")
            .materialised()
            .iter()
            .all(|s| s.title != "Calculator")
    );
}

#[test]
fn opening_an_app_launches_and_dismisses() {
    let f = Fixture::new();
    let outcome = f.engine.activate(&f.key_of("Safari"), "open", &[]).unwrap();
    assert!(
        outcome.dismiss && matches!(&outcome.effects[0], Effect::LaunchApp { toggle: false, .. })
    );
}

#[test]
fn usage_reorders_within_a_tier() {
    let f = Fixture::new();
    let calendar = f.key_of("Calendar");
    for _ in 0..3 {
        f.engine.activate(&calendar, "open", &[]).unwrap();
    }
    // "c" is a prefix of both Calendar and Contacts; usage breaks the tie.
    assert_eq!(f.titles("c")[0], "Calendar");
}

#[test]
fn usage_never_beats_a_better_tier() {
    let f = Fixture::new();
    let monitor = f.key_of("Activity Monitor");
    for _ in 0..50 {
        f.engine.activate(&monitor, "open", &[]).unwrap();
    }
    assert_eq!(f.titles("ar")[0], "Arc");
}

#[test]
fn assigned_hotkey_is_listed_shown_and_persisted() {
    let f = Fixture::new();
    let arc = f.key_of("Arc");
    f.engine
        .set_hotkey(&arc, Some("hyper+a".parse().unwrap()))
        .unwrap();
    let item = f.engine.query("arc").materialised()[0].items[0].clone();
    let saved = std::fs::read_to_string(f.config_path()).unwrap();
    assert_eq!(
        (
            f.engine.hotkeys()[0].action_id.as_str(),
            item.accessories.len(),
            saved.contains("hyper+a")
        ),
        ("toggle", 1, true)
    );
    assert!(matches!(item.accessories[0], Accessory::Hotkey { .. }));
}

#[test]
fn a_shortcut_can_belong_to_one_item_only() {
    let f = Fixture::new();
    let shortcut = "hyper+s".parse().unwrap();
    f.engine
        .set_hotkey(&f.key_of("Safari"), Some(shortcut))
        .unwrap();
    let err = f
        .engine
        .set_hotkey(&f.key_of("Arc"), Some(shortcut))
        .unwrap_err();
    assert!(matches!(err, EngineError::ShortcutTaken { key } if key.ends_with("Safari")));
}

#[test]
fn the_launcher_shortcut_cannot_be_reused() {
    let f = Fixture::new();
    let err = f
        .engine
        .set_hotkey(&f.key_of("Arc"), Some("opt+space".parse().unwrap()))
        .unwrap_err();
    assert!(matches!(err, EngineError::ShortcutTaken { key } if key == "launcher"));
}

#[test]
fn removing_a_hotkey_unbinds_it() {
    let f = Fixture::new();
    let arc = f.key_of("Arc");
    f.engine
        .set_hotkey(&arc, Some("hyper+a".parse().unwrap()))
        .unwrap();
    f.engine.activate(&arc, "remove-hotkey", &[]).unwrap();
    assert_eq!(f.engine.hotkeys(), Vec::new());
}

#[test]
fn bound_items_offer_change_and_remove_hotkey() {
    let f = Fixture::new();
    let arc = f.key_of("Arc");
    f.engine
        .set_hotkey(&arc, Some("hyper+a".parse().unwrap()))
        .unwrap();
    let ids: Vec<_> = f.engine.actions(&arc).into_iter().map(|a| a.id).collect();
    assert_eq!(
        ids,
        [
            "open",
            "reveal",
            "copy-path",
            "assign-hotkey",
            "remove-hotkey"
        ]
    );
}

#[test]
fn calculator_answers_cannot_have_hotkeys() {
    let f = Fixture::new();
    let err = f
        .engine
        .set_hotkey("calculator:3", Some("hyper+3".parse().unwrap()))
        .unwrap_err();
    assert!(matches!(err, EngineError::NoHotkeys { .. }));
}

#[test]
fn unknown_items_are_errors() {
    assert!(matches!(
        Fixture::new().engine.activate("nope:x", "open", &[]),
        Err(EngineError::UnknownItem(_))
    ));
}

#[test]
fn silent_script_dismisses_then_reports_its_last_line() {
    let f = Fixture::new();
    let (tx, rx) = mpsc::channel();
    f.engine
        .set_listener(Some(Arc::new(Collect(Mutex::new(tx)))));
    let key = f.key_of("Say Hello");
    let started = f.engine.activate(&key, "run", &[]).unwrap();
    let finished = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(
        (started.dismiss, finished.effects),
        (
            true,
            vec![Effect::Hud {
                text: "hello from blazer".into()
            }]
        )
    );
}

#[test]
fn new_apps_appear_without_a_restart() {
    let f = Fixture::with_apps(&["Safari"]);
    let (tx, rx) = mpsc::channel();
    f.engine
        .set_listener(Some(Arc::new(Invalidated(Mutex::new(tx)))));
    std::thread::sleep(Duration::from_millis(300));
    make_bundle(&f.root.path().join("Applications"), "Zed");
    // A rescan can run while the bundle is half written; wait for the one
    // that sees it.
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while f.titles("zed") != ["Zed"] {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        rx.recv_timeout(left).expect("Zed was never indexed");
    }
}

/// Waits up to `limit` for `path` to exist.
fn appears(path: &Path, limit: Duration) -> bool {
    let deadline = std::time::Instant::now() + limit;
    while std::time::Instant::now() < deadline {
        if path.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn script_needing_confirmation_asks_instead_of_running() {
    let f = Fixture::new();
    let marker = f.root.path().join("ran");
    write_script_with(
        &f.root.path().join("scripts/danger.sh"),
        "Empty Trash",
        "silent",
        "# @blazer.needsConfirmation true\n",
        &format!("touch {}", marker.display()),
    );
    let key = f.indexed_key("Empty Trash");
    let outcome = f.engine.activate(&key, "run", &[]).unwrap();
    let asked = matches!(
        outcome.effects.as_slice(),
        [Effect::Confirm { key: k, .. }] if *k == key
    );
    assert!(asked && !appears(&marker, Duration::from_millis(300)));
}

#[test]
fn confirmed_script_runs() {
    let f = Fixture::new();
    let marker = f.root.path().join("ran");
    write_script_with(
        &f.root.path().join("scripts/danger.sh"),
        "Empty Trash",
        "silent",
        "# @blazer.needsConfirmation true\n",
        &format!("touch {}", marker.display()),
    );
    let key = f.indexed_key("Empty Trash");
    let Effect::Confirm { action_id, .. } = f
        .engine
        .activate(&key, "run", &[])
        .unwrap()
        .effects
        .remove(0)
    else {
        panic!("expected a confirmation");
    };
    f.engine.activate(&key, &action_id, &[]).unwrap();
    assert!(appears(&marker, Duration::from_secs(10)));
}

#[test]
fn script_refuses_to_run_without_a_required_argument() {
    let f = Fixture::new();
    let marker = f.root.path().join("ran");
    write_script_with(
        &f.root.path().join("scripts/greet.sh"),
        "Greet Someone",
        "silent",
        "# @blazer.argument1 { \"type\": \"text\", \"placeholder\": \"Name\" }\n",
        &format!("touch {}", marker.display()),
    );
    let key = f.indexed_key("Greet Someone");
    let outcome = f.engine.activate(&key, "run", &[]).unwrap();
    let refused = matches!(
        outcome.effects.as_slice(),
        [Effect::Toast {
            style: ToastStyle::Failure,
            ..
        }]
    );
    assert!(refused && !appears(&marker, Duration::from_millis(300)));
}

#[test]
fn stale_index_is_rescanned_when_file_events_are_missed() {
    // The watcher waits an hour, so only the staleness rescan can find Zed.
    let f = Fixture::with_apps_config(
        &["Arc"],
        "watch_debounce_ms = 3600000\nrescan_after_seconds = 0\n",
    );
    make_bundle(&f.root.path().join("Applications"), "Zed");
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !f.titles("zed").contains(&"Zed".to_owned()) {
        assert!(std::time::Instant::now() < deadline, "Zed never appeared");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn saved_config_edits_apply_without_a_restart() {
    let f = Fixture::new();
    let config = f.config_path();
    let (_root, engine, rx) = f.watching();
    append(&config, "[search]\nmax_results = 1\n");
    let changed = next_event(&rx, Duration::from_secs(10), |e| {
        matches!(e, Event::ConfigChanged)
    });
    let shown: usize = engine
        .query("a")
        .materialised()
        .iter()
        .map(|s| s.items.len())
        .sum();
    assert!(
        changed.is_some() && shown == 1,
        "changed={changed:?} shown={shown}"
    );
}

#[test]
fn a_broken_config_keeps_the_last_good_one() {
    let f = Fixture::new();
    let config = f.config_path();
    let (_root, engine, rx) = f.watching();
    append(&config, "[search\n");
    let reported = next_event(
        &rx,
        Duration::from_secs(10),
        |e| matches!(e, Event::Outcome(o) if matches!(o.effects.as_slice(), [Effect::Toast { style: ToastStyle::Failure, .. }])),
    );
    assert!(reported.is_some() && !engine.query("arc").materialised().is_empty());
}

#[test]
fn assigning_a_hotkey_is_not_reported_as_an_external_change() {
    let f = Fixture::new();
    let key = f.key_of("Safari");
    let (_root, engine, rx) = f.watching();
    engine
        .set_hotkey(&key, Some("hyper+s".parse().unwrap()))
        .unwrap();
    let changed = next_event(&rx, Duration::from_millis(800), |e| {
        matches!(e, Event::ConfigChanged)
    });
    assert!(changed.is_none(), "{changed:?}");
}

#[test]
fn dropping_the_engine_stops_its_watchers() {
    let f = Fixture::new();
    let apps = f.root.path().join("Applications");
    let (_root, engine, rx) = f.watching();
    drop(engine);
    make_bundle(&apps, "Zed");
    let event = next_event(&rx, Duration::from_millis(1500), |_| true);
    assert!(event.is_none(), "{event:?}");
}

fn scope_titles(f: &Fixture, scope: &str, query: &str) -> Vec<String> {
    f.engine
        .query_scope(scope, query)
        .materialised()
        .into_iter()
        .flat_map(|s| s.items)
        .map(|i| i.title)
        .collect()
}

#[test]
fn emoji_picker_is_opened_from_root_search() {
    let f = Fixture::new();
    let key = f.key_of("Search Emoji & Symbols");
    let outcome = f.engine.activate(&key, "open", &[]).unwrap();
    assert!(matches!(
        outcome.effects.as_slice(),
        [Effect::EnterScope { scope, layout: ScopeLayout::Grid, .. }] if scope == "glyphs"
    ));
}

#[test]
fn emoji_are_found_by_keyword_inside_their_scope() {
    let titles = scope_titles(&Fixture::new(), "glyphs", "wave");
    assert_eq!(titles.first().map(String::as_str), Some("Waving Hand"));
}

#[test]
fn key_symbols_are_found_by_what_they_mean() {
    let titles = scope_titles(&Fixture::new(), "glyphs", "cmd");
    assert_eq!(
        titles.first().map(String::as_str),
        Some("Place Of Interest Sign")
    );
}

#[test]
fn browsing_the_emoji_scope_starts_with_the_first_emoji() {
    let titles = scope_titles(&Fixture::new(), "glyphs", "");
    assert_eq!(titles.first().map(String::as_str), Some("Grinning Face"));
}

#[test]
fn a_pasted_emoji_is_listed_first_next_time() {
    let f = Fixture::new();
    f.engine.activate("glyphs:👋", "paste", &[]).unwrap();
    let titles = scope_titles(&f, "glyphs", "");
    assert_eq!(titles[..2], ["Waving Hand", "Grinning Face"]);
    assert_eq!(titles.iter().filter(|t| *t == "Waving Hand").count(), 1);
}

#[test]
fn recent_emoji_have_their_own_section_only_while_browsing() {
    let f = Fixture::new();
    let sections = |query: &str| -> Vec<(String, usize)> {
        let sections = f.engine.query_scope("glyphs", query).materialised();
        let first = sections.into_iter().take(1);
        first.map(|s| (s.title, s.items.len())).collect()
    };
    assert_ne!(sections("")[0].0, "Recently Used");
    f.engine.activate("glyphs:👋", "paste", &[]).unwrap();
    assert_eq!(sections(""), [("Recently Used".to_owned(), 1)]);
    assert_ne!(sections("wave")[0].0, "Recently Used");
}

fn stays_open(f: &Fixture, command: &str) -> bool {
    let outcome = f.engine.activate(&f.key_of(command), "open", &[]).unwrap();
    matches!(
        outcome.effects.as_slice(),
        [Effect::EnterScope {
            keep_open: true,
            ..
        }]
    )
}

#[test]
fn only_the_emoji_picker_stays_open_by_default() {
    let f = Fixture::new();
    assert!(stays_open(&f, "Search Emoji & Symbols"));
    assert!(!stays_open(&f, "Search Snippets"));
}

#[test]
fn any_view_can_be_set_to_stay_open() {
    let f = Fixture::new();
    append(
        &f.config_path(),
        "[providers.clipboard]\nkeep_open = true\n[providers.glyphs]\nkeep_open = false\n",
    );
    f.engine.reload().unwrap();
    assert!(stays_open(&f, "Clipboard History"));
    assert!(!stays_open(&f, "Search Emoji & Symbols"));
}

#[test]
fn a_recent_symbol_is_listed_even_from_beyond_the_result_limit() {
    let f = Fixture::new();
    let key = "glyphs:⌘";
    f.engine.activate(key, "copy", &[]).unwrap();
    let titles = scope_titles(&f, "glyphs", "");
    assert_eq!(titles[0], "Place Of Interest Sign");
}

#[test]
fn emoji_stay_out_of_root_search() {
    let titles = Fixture::new().titles("waving hand");
    assert!(!titles.iter().any(|t| t == "Waving Hand"), "{titles:?}");
}

#[test]
fn skin_tone_preference_applies_when_pasting() {
    let f = Fixture::new();
    append(&f.config_path(), "[providers.glyphs]\nskin_tone = 3\n");
    f.engine.reload().unwrap();
    let outcome = f.engine.activate("glyphs:👋", "paste", &[]).unwrap();
    assert_eq!(outcome.effects, vec![Effect::paste_text("👋🏽")]);
}

fn key(chars: &str) -> KeyboardInput<'_> {
    KeyboardInput::Key {
        chars: Some(chars),
        key_code: 0,
        command: false,
        secure: false,
    }
}

/// Types `text` one character at a time through the engine.
fn type_keys(engine: &Engine, text: &str) -> Option<Expansion> {
    let mut buf = [0u8; 4];
    text.chars()
        .find_map(|c| engine.snippets().handle(key(c.encode_utf8(&mut buf))))
}

#[test]
fn typing_a_keyword_returns_an_injection_with_the_caret_placed() {
    let f = Fixture::new();
    let expansion = type_keys(&f.engine, "ok ;sig").unwrap();
    assert_eq!(
        (expansion.backspaces, expansion.body),
        (
            4,
            ExpansionBody::Ready(Injection {
                text: "Best,\nG".into(),
                cursor_left: 1,
                method: Method::Type,
            })
        )
    );
}

#[test]
fn whole_word_snippets_restore_the_separator() {
    let f = Fixture::new();
    let ExpansionBody::Ready(injection) = type_keys(&f.engine, "shrug ").unwrap().body else {
        panic!("expected a ready expansion");
    };
    assert_eq!(injection.text, "¯\\_(ツ)_/¯ ");
}

#[test]
fn snippets_with_arguments_wait_for_input() {
    let f = Fixture::new();
    let expansion = type_keys(&f.engine, ";hi").unwrap();
    let asked = matches!(&expansion.body, ExpansionBody::NeedsInput { arguments, .. } if arguments.len() == 1);
    let injection = f
        .engine
        .snippets()
        .complete(&["Ana".into()], &[], None)
        .unwrap();
    assert!(asked && injection.text == "Hello Ana!");
}

#[test]
fn snippets_are_searchable_inside_their_scope() {
    let f = Fixture::new();
    let titles: Vec<String> = f
        .engine
        .query_scope("snippets", "sig")
        .materialised()
        .into_iter()
        .flat_map(|s| s.items)
        .map(|i| i.title)
        .collect();
    assert_eq!(titles, ["Signature"]);
}

#[test]
fn pasting_a_snippet_from_search_renders_it() {
    let f = Fixture::new();
    let outcome = f
        .engine
        .activate("snippets:mail.toml#Signature", "paste", &[])
        .unwrap();
    assert_eq!(outcome.effects, [Effect::paste_text("Best,\nG")]);
}

#[test]
fn edited_snippet_files_apply_without_a_restart() {
    let f = Fixture::new();
    std::fs::write(
        f.root.path().join("snippets/extra.toml"),
        "[[snippets]]\nname = \"Date\"\nkeyword = \";dd\"\ntext = \"today\"\n",
    )
    .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while type_keys(&f.engine, " ;dd").is_none() {
        assert!(
            std::time::Instant::now() < deadline,
            "new snippet never loaded"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn copy(change_count: i64, text: &str) -> blazer_core::clipboard::Capture {
    blazer_core::clipboard::Capture {
        change_count,
        source_app: Some("com.example.editor".into()),
        source_name: Some("Editor".into()),
        items: vec![vec![blazer_core::clipboard::Data::bytes(
            "public.utf8-plain-text",
            text.as_bytes(),
        )]],
    }
}

fn clipboard_titles(engine: &Engine, text: &str) -> Vec<String> {
    engine
        .query_scope("clipboard", text)
        .materialised()
        .into_iter()
        .flat_map(|s| s.items)
        .map(|i| i.title)
        .collect()
}

#[test]
fn clipboard_history_lists_recent_copies_first() {
    let f = Fixture::new();
    f.engine.capture_clipboard(copy(1, "first copy"));
    f.engine.capture_clipboard(copy(2, "second copy"));
    assert_eq!(
        clipboard_titles(&f.engine, ""),
        ["second copy", "first copy"]
    );
}

#[test]
fn clipboard_history_is_searchable_inside_its_scope() {
    let f = Fixture::new();
    f.engine.capture_clipboard(copy(1, "invoice 2041"));
    f.engine.capture_clipboard(copy(2, "lunch plans"));
    assert_eq!(clipboard_titles(&f.engine, "invoice"), ["invoice 2041"]);
}

#[test]
fn clips_stay_out_of_root_search_but_the_command_is_there() {
    let f = Fixture::new();
    f.engine.capture_clipboard(copy(1, "zebra stripes"));
    let clip_in_root = f.titles("zebra").contains(&"zebra stripes".to_owned());
    let command = f.titles("clipboard history");
    assert_eq!(
        (clip_in_root, command),
        (false, vec!["Clipboard History".to_owned()])
    );
}

#[test]
fn the_clipboard_command_enters_its_scope() {
    let f = Fixture::new();
    let key = f.key_of("Clipboard History");
    let outcome = f.engine.activate(&key, "open", &[]).unwrap();
    assert!(matches!(
        outcome.effects.as_slice(),
        [Effect::EnterScope { scope, .. }] if scope == "clipboard"
    ));
}

#[test]
fn pasting_a_clip_is_marked_so_it_is_not_recorded_again() {
    let f = Fixture::new();
    f.engine.capture_clipboard(copy(1, "reuse me"));
    let key = f.engine.query_scope("clipboard", "").materialised()[0].items[0]
        .key
        .clone();
    let outcome = f.engine.activate(&key, "paste", &[]).unwrap();
    let marked = matches!(
        outcome.effects.as_slice(),
        [Effect::Paste { content }] if content.last().is_some_and(|r| r.uti == "dev.blazer.clipboard")
    );
    assert!(marked && outcome.dismiss);
}

#[test]
fn clipboard_history_survives_a_config_reload() {
    let f = Fixture::new();
    f.engine.capture_clipboard(copy(1, "kept"));
    let path = f.config_path();
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str("[search]\nmax_results = 7\n");
    std::fs::write(&path, text).unwrap();
    assert!(f.engine.reload().unwrap());
    assert_eq!(clipboard_titles(&f.engine, ""), ["kept"]);
}

#[test]
fn clipboard_settings_changes_apply_on_reload() {
    let f = Fixture::new();
    for (change, t) in (1..).zip(["a", "b", "c"]) {
        f.engine.capture_clipboard(copy(change, t));
    }
    let path = f.config_path();
    let mut text = std::fs::read_to_string(&path).unwrap();
    text = text.replace(
        "[providers.apps]",
        "[providers.clipboard]\nmax_items = 1\n[providers.apps]",
    );
    std::fs::write(&path, text).unwrap();
    f.engine.reload().unwrap();
    assert_eq!(clipboard_titles(&f.engine, ""), ["c"]);
}

#[test]
fn clipboard_search_lists_newest_matches_first() {
    let f = Fixture::new();
    f.engine.capture_clipboard(copy(1, "old invoice"));
    f.engine.capture_clipboard(copy(2, "lunch"));
    f.engine.capture_clipboard(copy(3, "new invoice"));
    assert_eq!(
        clipboard_titles(&f.engine, "invoice"),
        ["new invoice", "old invoice"]
    );
}

#[test]
fn clipboard_search_needs_every_word() {
    let f = Fixture::new();
    f.engine.capture_clipboard(copy(1, "invoice for atlas"));
    f.engine.capture_clipboard(copy(2, "invoice for zephyr"));
    assert_eq!(
        clipboard_titles(&f.engine, "atlas invoice"),
        ["invoice for atlas"]
    );
}

#[test]
fn clipboard_prefix_matches_rank_first() {
    let f = Fixture::new();
    f.engine.capture_clipboard(copy(1, "atlas notes"));
    f.engine.capture_clipboard(copy(2, "notes about atlas"));
    assert_eq!(
        clipboard_titles(&f.engine, "atlas"),
        ["atlas notes", "notes about atlas"]
    );
}

/// A fixture whose quicklinks are exactly `links` (no fallbacks: the
/// default ones name the default links, which `links` replaces).
fn quicklinks(links: &str) -> Fixture {
    let f = Fixture::new();
    append(&f.config_path(), "[providers.quicklinks]\nfallbacks = []\n");
    append(&f.config_path(), links);
    f.engine.reload().unwrap();
    f
}

#[test]
fn quicklinks_are_found_by_name_with_their_arguments() {
    let f = Fixture::new();
    let item = f.engine.query("search google").materialised()[0].items[0].clone();
    assert_eq!(
        (
            item.title.as_str(),
            item.arguments.len(),
            item.arguments[0].required
        ),
        ("Search Google", 1, true)
    );
}

#[test]
fn a_quicklink_opens_with_its_argument_url_encoded() {
    let f = Fixture::new();
    let outcome = f
        .engine
        .activate("quicklinks:Search Google", "open", &["rust lang".into()])
        .unwrap();
    assert_eq!(
        outcome.effects,
        vec![Effect::Open {
            target: "https://www.google.com/search?q=rust%20lang".into(),
            app: None
        }]
    );
}

#[test]
fn a_quicklink_without_its_required_argument_is_refused() {
    let f = Fixture::new();
    let outcome = f
        .engine
        .activate("quicklinks:Search Google", "open", &[])
        .unwrap();
    assert!(matches!(
        outcome.effects.as_slice(),
        [Effect::Toast {
            style: ToastStyle::Failure,
            ..
        }]
    ));
}

#[test]
fn path_quicklinks_expand_home_and_keep_values_as_typed() {
    let f = quicklinks(
        "[[providers.quicklinks.links]]\nname = \"Project\"\nlink = \"~/Projects/{argument}\"\n",
    );
    let outcome = f
        .engine
        .activate("quicklinks:Project", "open", &["my app".into()])
        .unwrap();
    let home = std::env::var("HOME").unwrap();
    assert_eq!(
        outcome.effects,
        vec![Effect::Open {
            target: format!("{home}/Projects/my app"),
            app: None
        }]
    );
}

#[test]
fn quicklinks_open_in_the_chosen_app() {
    let f = quicklinks(
        "[[providers.quicklinks.links]]\nname = \"Docs\"\nlink = \"https://docs.rs\"\nopen_with = \"com.apple.Safari\"\n",
    );
    let outcome = f.engine.activate("quicklinks:Docs", "open", &[]).unwrap();
    assert_eq!(
        outcome.effects,
        vec![Effect::Open {
            target: "https://docs.rs".into(),
            app: Some("com.apple.Safari".into())
        }]
    );
}

/// The first result of `query`, and what its primary action does.
fn first_open(f: &Fixture, query: &str) -> Option<(String, Vec<Effect>)> {
    let item = f
        .engine
        .query(query)
        .materialised()
        .into_iter()
        .flat_map(|s| s.items)
        .next()?;
    let outcome = f.engine.activate(&item.key, "open", &[]).ok()?;
    Some((item.title, outcome.effects))
}

fn opens(target: &str) -> Vec<Effect> {
    vec![Effect::Open {
        target: target.into(),
        app: None,
    }]
}

#[test]
fn a_url_query_offers_to_open_it_first() {
    let f = Fixture::new();
    assert_eq!(
        first_open(&f, "github.com"),
        Some(("https://github.com".into(), opens("https://github.com")))
    );
}

#[test]
fn when_nothing_matches_the_fallback_searches_the_web() {
    let f = Fixture::new();
    assert_eq!(
        first_open(&f, "qzxv wplk"),
        Some((
            "Search Google".into(),
            opens("https://www.google.com/search?q=qzxv%20wplk")
        ))
    );
}

#[test]
fn fallbacks_stay_hidden_while_something_matches() {
    let titles = Fixture::new().titles("safari");
    assert!(!titles.iter().any(|t| t == "Search Google"), "{titles:?}");
}

#[test]
fn an_alias_followed_by_text_runs_the_quicklink_with_it() {
    let f = Fixture::new();
    assert_eq!(
        first_open(&f, "gh serde"),
        Some((
            "Search GitHub".into(),
            opens("https://github.com/search?q=serde")
        ))
    );
}

#[test]
fn an_unknown_fallback_is_a_config_error() {
    let err = blazer_core::config::Config::from_overlay(
        Some("[providers.quicklinks]\nfallbacks = [\"Nope\"]\n"),
        "test",
    );
    assert!(err.is_err());
}

/// The current clipboard comes from the live pasteboard: history can be
/// stale (a concealed, ignored or image copy, or a paused history).
#[test]
fn a_clipboard_snippet_asks_the_shell_for_the_live_pasteboard() {
    let f = Fixture::new();
    f.engine.capture_clipboard(copy(1, "recorded"));
    let body = type_keys(&f.engine, "x ;cb").unwrap().body;
    assert!(
        matches!(
            body,
            ExpansionBody::NeedsInput {
                clipboard: true,
                ..
            }
        ),
        "{body:?}"
    );
}

#[test]
fn the_live_pasteboard_fills_the_current_clipboard() {
    let f = Fixture::new();
    f.engine.capture_clipboard(copy(1, "recorded"));
    type_keys(&f.engine, "x ;cb").unwrap();
    let injection = f
        .engine
        .snippets()
        .complete(&[], &["live".to_owned()], None)
        .unwrap();
    assert_eq!(injection.text, "pasted: live");
}

#[test]
fn earlier_copies_come_from_history() {
    let f = Fixture::new();
    f.engine.capture_clipboard(copy(1, "older"));
    f.engine.capture_clipboard(copy(2, "newer"));
    type_keys(&f.engine, "x ;old").unwrap();
    let injection = f
        .engine
        .snippets()
        .complete(&[], &["newer".to_owned()], None)
        .unwrap();
    assert_eq!(injection.text, "older");
}

#[test]
fn placeholder_format_changes_reach_quicklinks_on_reload() {
    let f = quicklinks(
        "[[providers.quicklinks.links]]\nname = \"Day\"\nlink = \"https://example.com/{date}\"\n",
    );
    // Only the placeholder formats change; the links stay the same.
    append(
        &f.config_path(),
        "[placeholders]\ndate_format = \"'fixed'\"\n",
    );
    f.engine.reload().unwrap();
    let outcome = f.engine.activate("quicklinks:Day", "open", &[]).unwrap();
    assert_eq!(outcome.effects, opens("https://example.com/fixed"));
}

/// A real process listening on a free local port; killed on drop if alive.
struct Listening {
    child: std::process::Child,
    port: u16,
}

impl Listening {
    fn start() -> Self {
        use std::io::BufRead;
        let mut child = std::process::Command::new("/usr/bin/python3")
            .args([
                "-c",
                "import socket,time\ns=socket.socket()\ns.bind(('127.0.0.1',0))\ns.listen()\n\
                 print(s.getsockname()[1],flush=True)\ntime.sleep(60)",
            ])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        Self {
            port: line.trim().parse().unwrap(),
            child,
        }
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn kill_port_finds_a_listening_process_by_port_and_stops_it() {
    let f = Fixture::new();
    let mut server = Listening::start();
    let port = server.port.to_string();
    // Sockets are read in the background; the shell asks again when told.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let item = loop {
        let found = f
            .engine
            .query_scope("ports", &port)
            .materialised()
            .into_iter()
            .flat_map(|s| s.items)
            .next();
        if let Some(item) = found {
            break item;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the listening process is listed"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    f.engine.activate(&item.key, "kill", &[]).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let exited = loop {
        if let Some(status) = server.child.try_wait().unwrap() {
            break Some(status);
        }
        if std::time::Instant::now() > deadline {
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(
        item.title.starts_with(&port) && exited.is_some(),
        "{item:?}"
    );
}

#[test]
fn blazer_commands_are_found_in_root_search() {
    let f = Fixture::new();
    let first = |q: &str| {
        f.engine
            .query(q)
            .materialised()
            .into_iter()
            .flat_map(|s| s.items)
            .next()
            .map(|i| i.key)
    };
    assert_eq!(
        (
            first("blazer settings"),
            first("reload blazer"),
            first("quit blazer")
        ),
        (
            Some("system:open-config".to_owned()),
            Some("system:reload-config".to_owned()),
            Some("system:quit".to_owned())
        )
    );
}

#[test]
fn show_desktop_is_found_by_minimize_and_can_have_a_hotkey() {
    let f = Fixture::new();
    assert_eq!(f.titles("minimize all")[0], "Show Desktop");
    let key = f.key_of("Show Desktop");
    let outcome = f.engine.activate(&key, "run", &[]).unwrap();
    assert_eq!(outcome, Outcome::dismiss(vec![Effect::ShowDesktop]));
    f.engine
        .set_hotkey(&key, Some("hyper+d".parse().unwrap()))
        .unwrap();
    assert!(f.engine.hotkeys().iter().any(|h| h.key == key));
}

#[test]
fn quit_asks_the_shell_to_quit() {
    let f = Fixture::new();
    let outcome = f.engine.activate("system:quit", "run", &[]).unwrap();
    assert_eq!(outcome.effects, vec![blazer_core::model::Effect::Quit]);
}

#[test]
fn unknown_items_have_no_preview() {
    let f = Fixture::new();
    assert_eq!(f.engine.preview("clipboard:999999"), None);
}

#[test]
fn a_text_clip_previews_its_text_and_information_rows() {
    use blazer_core::model::{Detail, DetailValue};
    let f = Fixture::new();
    f.engine.capture_clipboard(copy(1, "two words"));
    let key = f.engine.query_scope("clipboard", "").materialised()[0].items[0]
        .key
        .clone();
    let preview = f.engine.preview(&key).unwrap();
    let rows: Vec<(String, DetailValue)> = preview
        .details
        .into_iter()
        .filter(|d: &Detail| !matches!(d.value, DetailValue::Date(_) | DetailValue::App { .. }))
        .map(|d| (d.label, d.value))
        .collect();
    assert_eq!(
        (preview.text.as_deref(), rows),
        (
            Some("two words"),
            vec![
                (
                    "Content Type".to_owned(),
                    DetailValue::Text("Text".to_owned())
                ),
                ("Characters".to_owned(), DetailValue::Number(9)),
                ("Words".to_owned(), DetailValue::Number(2)),
                ("Times Copied".to_owned(), DetailValue::Number(1)),
            ]
        )
    );
}

#[test]
fn an_image_clip_is_titled_with_its_size() {
    let f = Fixture::new();
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    png.extend_from_slice(&1620u32.to_be_bytes());
    png.extend_from_slice(&1100u32.to_be_bytes());
    png.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    f.engine.capture_clipboard(blazer_core::clipboard::Capture {
        change_count: 1,
        source_app: None,
        source_name: None,
        items: vec![vec![blazer_core::clipboard::Data::bytes("public.png", png)]],
    });
    assert_eq!(clipboard_titles(&f.engine, ""), ["Image (1620×1100)"]);
}

#[test]
fn web_items_show_their_site_icon() {
    use blazer_core::model::Icon;
    let f = Fixture::new();
    let icon = |q: &str| {
        f.engine
            .query(q)
            .materialised()
            .into_iter()
            .flat_map(|s| s.items)
            .next()
            .map(|i| i.icon)
    };
    let url = |u: &str| Some(Icon::Url { url: u.to_owned() });
    assert_eq!(
        (
            icon("search google"),
            icon("gh serde"),
            icon("docs.rs/serde")
        ),
        (
            url("https://www.google.com/search?q={argument name=\"query\"}"),
            url("https://github.com/search?q={argument name=\"query\"}"),
            url("https://docs.rs/serde"),
        )
    );
}

fn first_clip(engine: &Engine) -> blazer_core::model::Item {
    engine.query_scope("clipboard", "").materialised()[0].items[0].clone()
}

fn pasted_text(outcome: &blazer_core::model::Outcome) -> Option<String> {
    outcome.effects.iter().find_map(|effect| match effect {
        Effect::Paste { content } => content.iter().find_map(|r| match &r.data {
            blazer_core::model::RepresentationData::Text(text)
                if r.uti == "public.utf8-plain-text" =>
            {
                Some(text.clone())
            }
            _ => None,
        }),
        _ => None,
    })
}

#[test]
fn a_copied_colour_shows_a_swatch_and_pastes_in_every_format() {
    let f = Fixture::new();
    f.engine.capture_clipboard(copy(1, "rgb(30, 144, 255)"));
    let clip = first_clip(&f.engine);
    let ids: Vec<String> = f
        .engine
        .actions(&clip.key)
        .into_iter()
        .map(|a| a.id)
        .collect();
    let paste = |action: &str| pasted_text(&f.engine.activate(&clip.key, action, &[]).unwrap());
    let rows: Vec<(String, String)> = f
        .engine
        .preview(&clip.key)
        .unwrap()
        .details
        .into_iter()
        .filter_map(|d| match d.value {
            blazer_core::model::DetailValue::Text(text) => Some((d.label, text)),
            _ => None,
        })
        .collect();
    assert_eq!(
        (
            clip.icon,
            clip.kind.as_str(),
            ids.contains(&"paste-hex".to_owned()),
            paste("paste-hex"),
            paste("paste-rgb"),
            paste("paste-hsl"),
        ),
        (
            blazer_core::model::Icon::Color {
                red: 30,
                green: 144,
                blue: 255,
                alpha: 255
            },
            "Color",
            true,
            Some("#1E90FF".to_owned()),
            Some("rgb(30, 144, 255)".to_owned()),
            Some("hsl(210, 100%, 56%)".to_owned()),
        )
    );
    assert!(
        rows.contains(&("HEX".to_owned(), "#1E90FF".to_owned())),
        "{rows:?}"
    );
}

#[test]
fn text_mentioning_a_colour_is_still_text() {
    let f = Fixture::new();
    f.engine.capture_clipboard(copy(1, "use #1e90ff for links"));
    let clip = first_clip(&f.engine);
    let ids: Vec<String> = f
        .engine
        .actions(&clip.key)
        .into_iter()
        .map(|a| a.id)
        .collect();
    assert_eq!(
        (clip.kind.as_str(), ids.contains(&"paste-hex".to_owned())),
        ("Text", false)
    );
}

#[test]
fn a_copied_link_opens_in_the_browser() {
    let f = Fixture::new();
    f.engine
        .capture_clipboard(copy(1, "https://example.com/page"));
    let clip = first_clip(&f.engine);
    let outcome = f.engine.activate(&clip.key, "open-link", &[]).unwrap();
    assert!(
        matches!(outcome.effects.as_slice(), [Effect::Open { target, app: None }] if target == "https://example.com/page"),
        "{outcome:?}"
    );
}

#[test]
fn copied_files_paste_as_their_paths() {
    let f = Fixture::new();
    f.engine.capture_clipboard(blazer_core::clipboard::Capture {
        change_count: 1,
        source_app: Some("com.apple.finder".into()),
        source_name: Some("Finder".into()),
        items: vec![
            vec![blazer_core::clipboard::Data::bytes(
                "public.file-url",
                "file:///tmp/a%20b.txt".as_bytes(),
            )],
            vec![blazer_core::clipboard::Data::bytes(
                "public.file-url",
                "file:///tmp/c.txt".as_bytes(),
            )],
        ],
    });
    let clip = first_clip(&f.engine);
    let outcome = f.engine.activate(&clip.key, "paste-paths", &[]).unwrap();
    assert_eq!(
        pasted_text(&outcome).as_deref(),
        Some("/tmp/a b.txt\n/tmp/c.txt")
    );
}

use std::fmt::Write as _;

/// Records download requests; the test plays the shell's network.
struct Downloads(Mutex<Sender<String>>);

impl Listener for Downloads {
    fn invalidated(&self) {}
    fn outcome(&self, _: Outcome) {}
    fn fetch(&self, url: String) {
        let _ = self.0.lock().unwrap().send(url);
    }
}

#[test]
fn currency_conversion_downloads_rates_once_then_answers() {
    let f = Fixture::new();
    let (tx, rx) = mpsc::channel();
    f.engine
        .set_listener(Some(Arc::new(Downloads(Mutex::new(tx)))));
    let answer = |q: &str| {
        f.engine
            .query(q)
            .materialised()
            .into_iter()
            .flat_map(|s| s.items)
            .find(|i| i.kind == "Calculator")
            .map(|i| i.title)
    };
    assert_eq!(answer("100 usd to eur"), None, "no rates yet");
    let ecb = "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml";
    let asked = rx.recv_timeout(Duration::from_secs(2)).ok();
    let mut body = String::from("<Cube time='2026-12-08'>");
    for (code, rate) in [
        ("USD", 1.25),
        ("JPY", 160.0),
        ("GBP", 0.8),
        ("CHF", 0.9),
        ("SEK", 11.0),
        ("NOK", 11.0),
        ("DKK", 7.4),
        ("PLN", 4.3),
        ("CZK", 25.0),
        ("HUF", 380.0),
    ] {
        let _ = write!(body, "<Cube currency='{code}' rate='{rate}'/>");
    }
    assert!(f.engine.fetched(ecb, body.as_bytes()));
    assert!(!f.engine.fetched(ecb, b"<html>captive portal</html>"));
    assert_eq!(
        (asked.is_some(), answer("100 usd to eur").as_deref()),
        (true, Some("80.00 EUR"))
    );
}
