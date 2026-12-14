//! Behaviour of the clipboard history through its public interface.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use super::*;
use crate::config::{ClipboardConfig, Config};
use crate::model::RepresentationData;

const TEXT: &str = "public.utf8-plain-text";
const PNG: &str = "public.png";
const FILE_URL: &str = "public.file-url";

fn config() -> ClipboardConfig {
    Config::from_overlay(None, "test")
        .unwrap()
        .providers
        .clipboard
}

fn open(dir: &Path) -> ClipboardStore {
    ClipboardStore::open(Some(dir), &config(), 1_000).unwrap()
}

fn capture(change_count: i64, data: &[(&str, &[u8])]) -> Capture {
    Capture {
        change_count,
        source_app: Some("com.example.editor".into()),
        source_name: Some("Editor".into()),
        items: vec![
            data.iter()
                .map(|&(uti, bytes)| Data::bytes(uti, bytes))
                .collect(),
        ],
    }
}

fn text(change_count: i64, value: &str) -> Capture {
    capture(change_count, &[(TEXT, value.as_bytes())])
}

fn titles(store: &ClipboardStore) -> Vec<String> {
    store
        .index()
        .entries
        .iter()
        .map(|e| e.title.clone())
        .collect()
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn records_text() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    assert!(store.capture(text(1, "hello\nworld"), 2_000));
    assert_eq!(titles(&store), ["hello"]);
}

#[test]
fn concealed_copies_store_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let secret = capture(
        1,
        &[(TEXT, b"hunter2"), ("org.nspasteboard.ConcealedType", b"")],
    );
    assert!(!store.capture(secret, 2_000) && titles(&store).is_empty());
}

#[test]
fn transient_copies_store_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let transient = capture(1, &[(TEXT, b"x"), ("org.nspasteboard.TransientType", b"")]);
    assert!(!store.capture(transient, 2_000) && titles(&store).is_empty());
}

#[test]
fn ignored_apps_store_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = config();
    c.ignored_apps = vec!["com.example.editor".into()];
    let store = ClipboardStore::open(Some(dir.path()), &c, 1_000).unwrap();
    assert!(!store.capture(text(1, "from an ignored app"), 2_000));
}

#[test]
fn paused_history_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.set_paused(true);
    assert!(!store.capture(text(1, "while paused"), 2_000));
}

#[test]
fn a_repeated_copy_moves_to_the_top() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(text(1, "first"), 2_000);
    store.capture(text(2, "second"), 3_000);
    store.capture(text(3, "first"), 4_000);
    assert_eq!(titles(&store), ["first", "second"]);
}

#[test]
fn types_that_vary_do_not_defeat_deduplication() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(
        capture(1, &[(TEXT, b"same"), ("org.chromium.source-url", b"a")]),
        2_000,
    );
    store.capture(
        capture(2, &[(TEXT, b"same"), ("org.chromium.source-url", b"b")]),
        3_000,
    );
    assert_eq!(titles(&store), ["same"]);
}

#[test]
fn stale_or_repeated_change_counts_are_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(text(5, "newest"), 2_000);
    assert!(!store.capture(text(4, "late"), 3_000) && !store.capture(text(5, "again"), 3_000));
}

#[test]
fn skipped_change_counts_are_only_counted() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(text(1, "a"), 2_000);
    store.capture(text(4, "b"), 3_000);
    assert_eq!((store.missed_changes(), titles(&store).len()), (2, 2));
}

#[test]
fn plan_ignores_an_already_captured_change() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(text(7, "a"), 2_000);
    let offer = Offer {
        change_count: 7,
        source_app: None,
        items: vec![vec![TEXT.into()]],
    };
    assert_eq!(store.plan(&offer), None);
}

#[test]
fn retention_evicts_only_unpinned_clips() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = config();
    c.max_items = 2;
    let store = ClipboardStore::open(Some(dir.path()), &c, 1_000).unwrap();
    store.capture(text(1, "pinned"), 2_000);
    let pinned = store.index().entries[0].id;
    store.set_pinned(pinned, true, 2_500);
    for (change, t) in (2..).zip(["b", "c", "d"]) {
        store.capture(text(change, t), 1_000 * change.unsigned_abs());
    }
    assert_eq!(titles(&store), ["pinned", "d", "c"]);
}

#[test]
fn old_clips_expire() {
    let dir = tempfile::tempdir().unwrap();
    let mut c = config();
    c.max_age_days = 1;
    let store = ClipboardStore::open(Some(dir.path()), &c, 0).unwrap();
    store.capture(text(1, "old"), 0);
    store.capture(text(2, "new"), 2 * 86_400_000);
    assert_eq!(titles(&store), ["new"]);
}

#[test]
fn pinned_clips_come_first() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(text(1, "keep"), 2_000);
    let id = store.index().entries[0].id;
    store.capture(text(2, "later"), 3_000);
    store.set_pinned(id, true, 4_000);
    assert_eq!(titles(&store), ["keep", "later"]);
}

#[test]
fn an_image_round_trips_through_a_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let png = [0x89, b'P', b'N', b'G', 0, 1, 2, 3];
    store.capture(capture(1, &[(PNG, &png)]), 2_000);
    let entry = &store.index().entries[0];
    let content = store.contents(entry.id, false).unwrap();
    let RepresentationData::File(path) = &content[0].data else {
        panic!("image should be a file: {content:?}");
    };
    assert_eq!(
        (entry.kind, std::fs::read(path).unwrap()),
        (Kind::Image, png.to_vec())
    );
}

#[test]
fn large_text_lives_in_a_file_but_is_searchable() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let long = format!("Report\n{}", "x".repeat(10_000));
    store.capture(text(1, &long), 2_000);
    let entry = &store.index().entries[0];
    let content = store.contents(entry.id, false).unwrap();
    assert!(entry.title == "Report" && matches!(content[0].data, RepresentationData::File(_)));
}

#[test]
fn a_repeated_preview_of_large_text_matches_the_first() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let long = format!("Report: {}", "héllo wörld ".repeat(2_000));
    store.capture(text(1, &long), 2_000);
    store.flush();
    let id = store.index().entries[0].id;
    let first = store.details(id, 100).unwrap();
    let again = store.details(id, 100).unwrap();
    assert_eq!(first.counts, Some((24_008, 4_001)));
    assert_eq!(first.text.as_deref().map(|t| t.chars().count()), Some(100));
    assert_eq!((again.text, again.counts), (first.text, first.counts));
}

#[test]
fn history_and_data_files_are_owner_only() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(capture(1, &[(PNG, &[0x89, 1, 2])]), 2_000);
    store.flush();
    let modes: Vec<(bool, u32)> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|e| {
            let path = e.unwrap().path();
            (path.is_dir(), mode(&path))
        })
        .collect();
    let owner_only = modes
        .iter()
        .all(|&(is_dir, m)| m == if is_dir { 0o700 } else { 0o600 });
    assert!(modes.len() > 1 && owner_only, "{modes:?}");
}

#[test]
fn history_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    {
        let store = open(dir.path());
        store.capture(text(1, "first"), 2_000);
        store.capture(text(2, "second"), 3_000);
        let id = store.index().entries[1].id;
        store.set_pinned(id, true, 4_000);
    }
    assert_eq!(titles(&open(dir.path())), ["first", "second"]);
}

#[test]
fn contents_are_marked_as_blazers_own() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(text(1, "a"), 2_000);
    let content = store.contents(store.index().entries[0].id, false).unwrap();
    assert_eq!(content.last().unwrap().uti, config().marker_type);
}

#[test]
fn plain_text_paste_keeps_only_plain_text() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(
        capture(1, &[(TEXT, b"bold"), ("public.html", b"<b>bold</b>")]),
        2_000,
    );
    let content = store.contents(store.index().entries[0].id, true).unwrap();
    let utis: Vec<&str> = content.iter().map(|r| r.uti.as_str()).collect();
    assert_eq!(utis, [TEXT, config().marker_type.as_str()]);
}

#[test]
fn files_are_listed_by_name() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let mut copy = capture(1, &[(FILE_URL, b"file:///Users/me/My%20Notes.txt")]);
    copy.items
        .push(vec![Data::bytes(FILE_URL, b"file:///tmp/b.png".as_slice())]);
    store.capture(copy, 2_000);
    let entry = &store.index().entries[0];
    assert_eq!(
        (entry.kind, entry.title.as_str()),
        (Kind::Files, "My Notes.txt, b.png")
    );
}

#[test]
fn links_are_recognised() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(text(1, "https://example.com/a"), 2_000);
    assert_eq!(store.index().entries[0].kind, Kind::Link);
}

#[test]
fn deleting_the_last_user_of_a_file_removes_it() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(capture(1, &[(PNG, &[0x89, 9, 9])]), 2_000);
    let id = store.index().entries[0].id;
    store.flush();
    let count = || std::fs::read_dir(dir.path()).unwrap().count();
    let before = count();
    store.delete(id);
    store.flush();
    assert_eq!(count(), before - 1);
}

#[test]
fn clearing_keeps_pinned_clips() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(text(1, "pinned"), 2_000);
    store.set_pinned(store.index().entries[0].id, true, 2_500);
    store.capture(text(2, "loose"), 3_000);
    store.clear_unpinned();
    assert_eq!(titles(&store), ["pinned"]);
}

/// Write `bytes` into the store's spool directory, as the shell does.
fn spooled(store: &ClipboardStore, name: &str, bytes: &[u8]) -> Data {
    let path = store.spool_dir().unwrap().join(name);
    std::fs::write(&path, bytes).unwrap();
    Data {
        uti: PNG.into(),
        content: Content::File { path, len: 0 },
    }
}

fn spooled_capture(change_count: i64, data: Data) -> Capture {
    Capture {
        change_count,
        source_app: None,
        source_name: None,
        items: vec![vec![data]],
    }
}

#[test]
fn spooled_images_are_moved_into_the_history() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let image = [0x89, b'P', b'N', b'G', 7, 7, 7];
    let data = spooled(&store, "copy-1", &image);
    let Content::File { path: spool, .. } = data.content.clone() else {
        unreachable!()
    };
    store.capture(spooled_capture(1, data), 2_000);
    let id = store.index().entries[0].id;
    let content = store.contents(id, false).unwrap();
    let RepresentationData::File(stored) = &content[0].data else {
        panic!("{content:?}");
    };
    assert!(!spool.exists() && std::fs::read(stored).unwrap() == image);
}

#[test]
fn spooled_repeats_are_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(spooled_capture(1, spooled(&store, "a", &[0x89, 1])), 2_000);
    store.capture(spooled_capture(2, spooled(&store, "b", &[0x89, 1])), 3_000);
    let left = std::fs::read_dir(store.spool_dir().unwrap())
        .unwrap()
        .count();
    assert_eq!((left, store.index().entries.len()), (0, 1));
}

#[test]
fn spooled_files_of_ignored_copies_are_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.set_paused(true);
    store.capture(spooled_capture(1, spooled(&store, "a", &[0x89, 1])), 2_000);
    assert_eq!(
        std::fs::read_dir(store.spool_dir().unwrap())
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn files_outside_the_spool_are_never_touched() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let outside = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(outside.path(), [0x89, 2]).unwrap();
    let data = Data {
        uti: PNG.into(),
        content: Content::File {
            path: outside.path().to_owned(),
            len: 0,
        },
    };
    store.capture(spooled_capture(1, data), 2_000);
    assert!(outside.path().exists() && store.index().entries.is_empty());
}

#[test]
fn history_text_counts_back_from_the_newest_copy() {
    use crate::snippets::ClipboardHistory;
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(text(1, "older"), 1_001);
    store.capture(text(2, "newer"), 1_002);
    assert_eq!(
        (
            store.text(0).as_deref(),
            store.text(1).as_deref(),
            store.text(2)
        ),
        (Some("newer"), Some("older"), None)
    );
}

#[test]
fn history_text_skips_pinned_clips() {
    use crate::snippets::ClipboardHistory;
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(text(1, "pinned"), 1_001);
    let pinned = store.index().entries[0].id;
    store.set_pinned(pinned, true, 1_002);
    store.capture(text(2, "recent"), 1_003);
    assert_eq!(store.text(0).as_deref(), Some("recent"));
}

#[test]
fn history_text_reads_long_text_from_its_file() {
    use crate::snippets::ClipboardHistory;
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let long = "x".repeat(config().inline_text_max_bytes * 2);
    store.capture(text(1, &long), 1_001);
    assert_eq!(store.text(0), Some(long));
}

fn first_id(store: &ClipboardStore) -> u64 {
    store.index().entries[0].id
}

#[test]
fn details_count_the_text_and_record_each_copy() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(text(1, "héllo brave\nworld"), 2_000);
    store.capture(text(2, "héllo brave\nworld"), 3_000);
    let d = store.details(first_id(&store), 100).unwrap();
    assert_eq!(
        (d.counts, d.copies, d.last_copied, d.source_app.as_deref()),
        (Some((17, 3)), 2, 3_000, Some("com.example.editor"))
    );
}

#[test]
fn details_count_long_text_in_full_but_return_it_cut() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let long = "word ".repeat(2_000);
    store.capture(text(1, &long), 2_000);
    let d = store.details(first_id(&store), 10).unwrap();
    assert_eq!(
        (d.counts, d.text.map(|t| t.chars().count())),
        (Some((10_000, 2_000)), Some(10))
    );
}

/// The smallest PNG header that states a size: signature and IHDR.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(&[8, 6, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

#[test]
fn a_new_image_knows_its_size_before_it_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    store.capture(capture(1, &[(PNG, &png(1620, 1100))]), 2_000);
    assert_eq!(store.index().entries[0].dimensions, Some((1620, 1100)));
}

#[test]
fn a_stored_image_knows_its_size_after_reopening() {
    let dir = tempfile::tempdir().unwrap();
    {
        let store = open(dir.path());
        store.capture(capture(1, &[(PNG, &png(32, 16))]), 2_000);
        store.flush();
    }
    assert_eq!(
        open(dir.path()).index().entries[0].dimensions,
        Some((32, 16))
    );
}

/// Deleting a clip queues its data file's deletion; copying the same data
/// again before the writer runs must keep the file the new clip points to.
#[test]
fn copying_again_right_after_a_delete_keeps_the_data_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(dir.path());
    let mut change = 0;
    for round in 0..200 {
        let body = format!("{round}:{}", "x".repeat(10_000)); // stored as a file
        change += 1;
        assert!(store.capture(text(change, &body), 2_000));
        assert!(store.delete(store.index().entries[0].id));
        change += 1;
        assert!(store.capture(text(change, &body), 2_000));
        store.flush();
        let reps = store.contents(store.index().entries[0].id, false).unwrap();
        assert!(
            reps.iter()
                .any(|r| matches!(&r.data, RepresentationData::File(p) if p.exists())),
            "round {round}: the clip's file was deleted"
        );
    }
}
