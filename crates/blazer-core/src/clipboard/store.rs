//! The in-memory clipboard history and its published index.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use arc_swap::ArcSwap;

use crate::color::Rgba;
use crate::config::ClipboardConfig;
use crate::model::{Representation, RepresentationData};
use crate::query::Haystack;
use crate::text::percent_decode;
use unicode_segmentation::UnicodeSegmentation as _;

use super::persist::{self, Blobs, Doomed, Op, Pending, PersistError, Row, Writer};
use super::rules::{PatternError, Rules};
use super::{Capture, Content, Data, Kind, Offer, Rep, RepData};

/// Prefix of every clip's item key.
pub const ID: &str = "clipboard";
const MS_PER_DAY: u64 = 86_400_000;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error(transparent)]
    Persist(#[from] PersistError),
    #[error(transparent)]
    Pattern(#[from] PatternError),
}

/// A clip as the list shows it. Immutable once published; a change to the
/// clip replaces its entry.
#[derive(Debug)]
pub struct Entry {
    pub id: u64,
    pub key: String,
    /// First line of text, or file names; empty for images.
    pub title: String,
    pub kind: Kind,
    /// The image file of an image clip, or the first file of a files clip.
    pub preview: Option<PathBuf>,
    /// Width and height of an image clip.
    pub dimensions: Option<(u32, u32)>,
    /// The colour of a colour clip.
    pub color: Option<Rgba>,
    pub source_name: Option<String>,
    pub bytes: u64,
    pub pinned: bool,
    pub has_plain_text: bool,
    pub fields: [(Haystack, f32); 1],
}

/// A clip's full record, for the preview pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipDetails {
    pub kind: Kind,
    /// Text, or the files' paths one per line.
    pub text: Option<String>,
    pub image: Option<PathBuf>,
    pub dimensions: Option<(u32, u32)>,
    /// Characters and words of a text clip.
    pub counts: Option<(u64, u64)>,
    pub source_app: Option<String>,
    pub source_name: Option<String>,
    pub copies: u64,
    /// Unix milliseconds.
    pub last_copied: u64,
    pub bytes: u64,
}

/// Every clip in display order: pinned first (oldest pin first), then the
/// most recently copied.
#[derive(Debug, Default)]
pub struct ClipIndex {
    pub entries: Vec<Arc<Entry>>,
}

/// Config-derived settings, swapped whole on reload.
struct Settings {
    enabled: bool,
    rules: Rules,
    dedupe_ignored: HashSet<String>,
    max_items: usize,
    max_age_ms: Option<u64>,
    inline_text_max_bytes: usize,
    search_max_chars: usize,
    title_max_chars: usize,
    plain_text: String,
    file_url: String,
    image_types: Vec<String>,
    link_schemes: Vec<String>,
    marker: String,
}

impl Settings {
    fn new(config: &ClipboardConfig) -> Result<Self, PatternError> {
        Ok(Self {
            enabled: config.enabled,
            rules: Rules::new(config)?,
            dedupe_ignored: config.dedupe_ignored_types.iter().cloned().collect(),
            max_items: config.max_items,
            max_age_ms: (config.max_age_days > 0)
                .then(|| config.max_age_days.saturating_mul(MS_PER_DAY)),
            inline_text_max_bytes: config.inline_text_max_bytes,
            search_max_chars: config.search_max_chars,
            title_max_chars: config.title_max_chars,
            plain_text: config.plain_text_type.clone(),
            file_url: config.file_url_type.clone(),
            image_types: config.image_types.clone(),
            link_schemes: config.link_schemes.clone(),
            marker: config.marker_type.clone(),
        })
    }
}

struct Clip {
    row: Row,
    entry: Arc<Entry>,
    /// Characters and words of a text clip, counted on its first preview:
    /// a clip's content never changes, and counting 1 MB takes milliseconds.
    counts: Option<(u64, u64)>,
}

/// Clips in one part of the display order, keyed by `(time, id)`.
type Lane = BTreeMap<(u64, u64), Arc<Entry>>;

/// A blob created by a capture, stored only if the copy is new.
enum NewBlob {
    /// Bytes for the writer thread to save.
    Bytes(String, Arc<[u8]>),
    /// A spooled file to move into the store.
    File(String, PathBuf),
}

/// Display order, kept incrementally so a capture never re-sorts the
/// history: pinned clips by pin time, then the rest by last copy (newest
/// first). Keys are `(time, id)`; values are the published entries.
#[derive(Default)]
struct Order {
    pinned: Lane,
    recent: Lane,
}

impl Order {
    fn insert(&mut self, row: &Row, entry: &Arc<Entry>) {
        let (map, key) = self.slot(row);
        map.insert(key, Arc::clone(entry));
    }

    fn remove(&mut self, row: &Row) {
        let (map, key) = self.slot(row);
        map.remove(&key);
    }

    fn slot(&mut self, row: &Row) -> (&mut Lane, (u64, u64)) {
        match row.pinned_at {
            Some(at) => (&mut self.pinned, (at, row.id)),
            None => (&mut self.recent, (row.last_copied, row.id)),
        }
    }

    fn entries(&self) -> Vec<Arc<Entry>> {
        self.pinned
            .values()
            .chain(self.recent.values().rev())
            .cloned()
            .collect()
    }
}

#[derive(Default)]
struct State {
    clips: HashMap<u64, Clip>,
    order: Order,
    by_hash: HashMap<[u8; 32], u64>,
    /// How many clips use each blob; a blob is deleted at zero.
    blob_refs: HashMap<String, usize>,
    next_id: u64,
    last_change: Option<i64>,
}

pub struct ClipboardStore {
    state: Mutex<State>,
    index: ArcSwap<ClipIndex>,
    settings: ArcSwap<Settings>,
    paused: AtomicBool,
    /// Pasteboard changes that were never captured (coalesced triggers,
    /// Blazer's own writes). Diagnostics only.
    missed: AtomicU64,
    /// `State::last_change` for `plan`, which runs on the main thread and
    /// must not wait on a capture hashing a large file under the lock.
    /// `NO_CHANGE` until the first capture.
    last_change: AtomicI64,
    pending: Pending,
    doomed: Doomed,
    blobs: Option<Blobs>,
    writer: Writer,
}

impl ClipboardStore {
    /// Load the history kept in `dir` (`None`: memory only) and start the
    /// background writer. `now` is in Unix milliseconds.
    pub fn open(
        dir: Option<&Path>,
        config: &ClipboardConfig,
        now: u64,
    ) -> Result<Self, StoreError> {
        let settings = Settings::new(config)?;
        let (connection, blobs) = persist::open(dir)?;
        let rows = persist::load(&connection)?;
        let pending = Pending::default();
        let doomed = Doomed::default();
        let store = Self {
            state: Mutex::default(),
            index: ArcSwap::default(),
            settings: ArcSwap::from_pointee(settings),
            paused: AtomicBool::new(false),
            missed: AtomicU64::new(0),
            last_change: AtomicI64::new(NO_CHANGE),
            writer: Writer::start(
                connection,
                blobs.clone(),
                Arc::clone(&pending),
                Arc::clone(&doomed),
            ),
            pending,
            doomed,
            blobs,
        };
        {
            let settings = store.settings.load();
            let mut state = store.lock();
            for row in rows {
                store.add(&mut state, row, &settings);
            }
            store.evict(&mut state, &settings, now);
            store.publish(&state);
        }
        Ok(store)
    }

    /// Apply new settings (config reload): rules, limits and presentation.
    pub fn configure(&self, config: &ClipboardConfig, now: u64) -> Result<(), StoreError> {
        let settings = Arc::new(Settings::new(config)?);
        self.settings.store(Arc::clone(&settings));
        let mut state = self.lock();
        let State { clips, order, .. } = &mut *state;
        for clip in clips.values_mut() {
            clip.entry = Arc::new(self.entry(&clip.row, &settings));
            order.insert(&clip.row, &clip.entry);
        }
        self.evict(&mut state, &settings, now);
        self.publish(&state);
        Ok(())
    }

    /// The types the shell should read for `offer`, per pasteboard item, or
    /// `None` when the copy must not be recorded (decided without its data).
    pub fn plan(&self, offer: &Offer) -> Option<Vec<Vec<String>>> {
        let settings = self.settings.load();
        if !settings.enabled || self.is_paused() {
            return None;
        }
        let last = self.last_change.load(Ordering::Acquire);
        // Advisory: `capture` checks again under the lock.
        if !is_newer((last != NO_CHANGE).then_some(last), offer.change_count) {
            return None;
        }
        settings.rules.plan(offer)
    }

    /// Record a copy. Returns whether the history changed. Not for the main
    /// thread: a spooled file is hashed and moved in under the lock
    /// (milliseconds for a large image); the database is written by the
    /// writer thread.
    pub fn capture(&self, capture: Capture, now: u64) -> bool {
        // Spooled files are ours from here on; whatever isn't moved into the
        // history is deleted when this returns.
        let _spool = SpoolGuard(
            capture
                .items
                .iter()
                .flatten()
                .filter_map(|d| match &d.content {
                    Content::File { path, .. } => Some(path),
                    Content::Bytes(_) => None,
                })
                // Never take over (or delete) a file outside the spool.
                .filter(|path| self.blobs.as_ref().is_some_and(|b| b.owns(path)))
                .cloned()
                .collect(),
        );
        let settings = self.settings.load();
        if !settings.enabled || self.is_paused() {
            return false;
        }
        let capture = self.admit(capture, &settings);
        let mut state = self.lock();
        // Captures are polled, so they can arrive late or coalesce
        // several changes: only a newer pasteboard state counts.
        if !is_newer(state.last_change, capture.change_count) {
            return false;
        }
        if let Some(last) = state.last_change {
            let skipped = capture.change_count.abs_diff(last).saturating_sub(1);
            self.missed.fetch_add(skipped, Ordering::Relaxed);
        }
        state.last_change = Some(capture.change_count);
        self.last_change
            .store(capture.change_count, Ordering::Release);
        let Some(accepted) = settings.rules.accept(capture) else {
            return false;
        };
        let bytes = accepted.data.iter().map(Data::len).sum();
        let Some((reps, blobs)): Option<(Vec<Rep>, Vec<Option<NewBlob>>)> = accepted
            .data
            .into_iter()
            .map(|d| store_rep(d, &settings))
            .collect::<Option<Vec<_>>>()
            .map(|pairs| pairs.into_iter().unzip())
        else {
            return false;
        };
        let hash = digest(&reps, &settings.dedupe_ignored);
        if let Some(&id) = state.by_hash.get(&hash) {
            // A repeat: the data is already stored; just move it to the top.
            self.touch_locked(
                &mut state,
                id,
                now,
                accepted.source_app,
                accepted.source_name,
            );
        } else {
            if !self.keep(blobs.into_iter().flatten()) {
                return false;
            }
            let id = state.next_id;
            let row = Row {
                id,
                hash,
                source_app: accepted.source_app,
                source_name: accepted.source_name,
                first_copied: now,
                last_copied: now,
                copies: 1,
                pinned_at: None,
                bytes,
                reps,
            };
            self.writer.send(Op::Insert(Box::new(row.clone())));
            self.add(&mut state, row, &settings);
        }
        self.evict(&mut state, &settings, now);
        self.publish(&state);
        true
    }

    /// The directory the shell writes large pasteboard data into, or `None`
    /// when the history lives in memory (then send everything inline).
    pub fn spool_dir(&self) -> Option<&Path> {
        self.blobs.as_ref().map(Blobs::spool)
    }

    /// Keep only spooled files the store owns, measure them, and read plain
    /// text that came as a file (the ignore patterns need it).
    fn admit(&self, mut capture: Capture, settings: &Settings) -> Capture {
        for item in &mut capture.items {
            item.retain_mut(|data| {
                let Content::File { path, len } = &mut data.content else {
                    return true;
                };
                if !self.blobs.as_ref().is_some_and(|b| b.owns(path)) {
                    log::warn!("clipboard: refused data outside the spool directory");
                    return false;
                }
                let Ok(meta) = std::fs::metadata(&*path) else {
                    return false;
                };
                *len = meta.len();
                if data.uti == settings.plain_text {
                    let Ok(text) = std::fs::read(&*path) else {
                        return false;
                    };
                    data.content = Content::Bytes(text);
                }
                true
            });
        }
        capture
    }

    /// Store a new copy's blobs: bytes go to the writer, spooled files are
    /// moved in now (a rename). False if a file could not be kept.
    fn keep(&self, blobs: impl Iterator<Item = NewBlob>) -> bool {
        for blob in blobs {
            let (NewBlob::Bytes(hash, _) | NewBlob::File(hash, _)) = &blob;
            // Before the file is reused: a queued deletion must not take it.
            self.doomed
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(hash);
            match blob {
                NewBlob::Bytes(hash, bytes) => {
                    self.pending
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(hash, bytes);
                }
                NewBlob::File(hash, file) => {
                    let kept = self.blobs.as_ref().map(|b| b.adopt(&hash, &file));
                    if let Some(Err(e)) = kept {
                        log::error!("clipboard data not kept: {e}");
                        return false;
                    }
                }
            }
        }
        true
    }

    /// The published index: lock-free, never touches the disk.
    pub fn index(&self) -> Arc<ClipIndex> {
        self.index.load_full()
    }

    /// What to put on the pasteboard for clip `id`, marked as Blazer's own
    /// so the copy is not recorded again. `plain_only` keeps plain text
    /// alone when there is any.
    pub fn contents(&self, id: u64, plain_only: bool) -> Option<Vec<Representation>> {
        let settings = self.settings.load();
        let reps: Vec<Rep> = self.lock().clips.get(&id)?.row.reps.clone();
        let has_plain = reps.iter().any(|r| r.uti == settings.plain_text);
        let mut content: Vec<Representation> = reps
            .into_iter()
            .filter(|r| !plain_only || !has_plain || r.uti == settings.plain_text)
            .filter_map(|r| {
                let data = match r.data {
                    RepData::Text(text) => RepresentationData::Text(text),
                    RepData::Blob(blob) => RepresentationData::File(self.blob_file(&blob)?),
                };
                Some(Representation { uti: r.uti, data })
            })
            .collect();
        content.push(Representation {
            uti: settings.marker.clone(),
            data: RepresentationData::Text(String::new()),
        });
        Some(content)
    }

    /// What the preview pane shows for clip `id`: the whole text (counted in
    /// full, returned cut to `max_chars`) or the image, and the clip's record.
    pub fn details(&self, id: u64, max_chars: usize) -> Option<ClipDetails> {
        let settings = self.settings.load();
        let (row, entry, cached) = {
            let state = self.lock();
            let clip = state.clips.get(&id)?;
            (clip.row.clone(), Arc::clone(&clip.entry), clip.counts)
        };
        let counted = matches!(entry.kind, Kind::Text | Kind::Link);
        // Only the shown prefix is read once the counts are known.
        let read = if counted && cached.is_none() {
            usize::MAX
        } else {
            max_chars
        };
        let text = match entry.kind {
            Kind::Text | Kind::Link | Kind::Color => row
                .reps
                .iter()
                .find(|r| r.uti == settings.plain_text)
                .and_then(|r| self.rep_text(r, read)),
            Kind::Files => Some(
                row.reps
                    .iter()
                    .filter(|r| r.uti == settings.file_url)
                    .filter_map(|r| match &r.data {
                        RepData::Text(url) => file_path(url),
                        RepData::Blob(_) => None,
                    })
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            Kind::Image => None,
        };
        let counts = cached.or_else(|| {
            let text = text.as_deref().filter(|_| counted)?;
            let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
            let counts = (
                count(text.chars().count()),
                count(text.unicode_words().count()),
            );
            if let Some(clip) = self.lock().clips.get_mut(&id) {
                clip.counts = Some(counts);
            }
            Some(counts)
        });
        Some(ClipDetails {
            kind: entry.kind,
            text: text.map(|text| truncate(&text, max_chars)),
            image: (entry.kind == Kind::Image)
                .then(|| entry.preview.clone())
                .flatten(),
            dimensions: entry.dimensions,
            counts,
            source_app: row.source_app,
            source_name: row.source_name,
            copies: row.copies,
            last_copied: row.last_copied,
            bytes: row.bytes,
        })
    }

    /// Mark clip `id` as just used: it moves to the top.
    pub fn touch(&self, id: u64, now: u64) -> bool {
        let mut state = self.lock();
        if !state.clips.contains_key(&id) {
            return false;
        }
        self.touch_locked(&mut state, id, now, None, None);
        self.publish(&state);
        true
    }

    pub fn set_pinned(&self, id: u64, pinned: bool, now: u64) -> bool {
        let settings = self.settings.load();
        let mut state = self.lock();
        let State { clips, order, .. } = &mut *state;
        let Some(clip) = clips.get_mut(&id) else {
            return false;
        };
        order.remove(&clip.row);
        clip.row.pinned_at = pinned.then_some(now);
        clip.entry = Arc::new(self.entry(&clip.row, &settings));
        order.insert(&clip.row, &clip.entry);
        self.writer.send(Op::Pin {
            id,
            pinned_at: clip.row.pinned_at,
        });
        self.publish(&state);
        true
    }

    pub fn delete(&self, id: u64) -> bool {
        let mut state = self.lock();
        if !state.clips.contains_key(&id) {
            return false;
        }
        self.remove(&mut state, &[id]);
        self.publish(&state);
        true
    }

    /// Delete every clip that isn't pinned.
    pub fn clear_unpinned(&self) {
        let mut state = self.lock();
        let ids: Vec<u64> = state.order.recent.keys().map(|&(_, id)| id).collect();
        self.remove(&mut state, &ids);
        self.publish(&state);
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    /// Pasteboard changes never captured, for diagnostics.
    pub fn missed_changes(&self) -> u64 {
        self.missed.load(Ordering::Relaxed)
    }

    /// Wait until everything is on disk.
    pub fn flush(&self) {
        self.writer.flush();
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The file holding `blob`, written now if the writer hasn't yet.
    fn blob_file(&self, blob: &str) -> Option<PathBuf> {
        let blobs = self.blobs.as_ref()?;
        let bytes = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(blob)
            .cloned();
        if let Some(bytes) = bytes
            && let Err(e) = blobs.write(blob, &bytes)
        {
            log::error!("clipboard data not written: {e}");
            return None;
        }
        Some(blobs.path(blob))
    }

    fn add(&self, state: &mut State, row: Row, settings: &Settings) {
        for rep in &row.reps {
            if let RepData::Blob(blob) = &rep.data {
                *state.blob_refs.entry(blob.clone()).or_default() += 1;
            }
        }
        state.next_id = state.next_id.max(row.id + 1);
        state.by_hash.insert(row.hash, row.id);
        let entry = Arc::new(self.entry(&row, settings));
        state.order.insert(&row, &entry);
        state.clips.insert(
            row.id,
            Clip {
                row,
                entry,
                counts: None,
            },
        );
    }

    fn touch_locked(
        &self,
        state: &mut State,
        id: u64,
        now: u64,
        source_app: Option<String>,
        source_name: Option<String>,
    ) {
        let settings = self.settings.load();
        let State { clips, order, .. } = state;
        let Some(clip) = clips.get_mut(&id) else {
            return;
        };
        order.remove(&clip.row);
        clip.row.last_copied = now.max(clip.row.last_copied);
        clip.row.copies += 1;
        let renamed = source_name.is_some() && source_name != clip.row.source_name;
        if source_app.is_some() {
            clip.row.source_app.clone_from(&source_app);
        }
        if renamed {
            clip.row.source_name.clone_from(&source_name);
            clip.entry = Arc::new(self.entry(&clip.row, &settings));
        }
        order.insert(&clip.row, &clip.entry);
        self.writer.send(Op::Touch {
            id,
            last_copied: clip.row.last_copied,
            copies: clip.row.copies,
            source_app,
            source_name,
        });
    }

    /// Drop unpinned clips beyond the size limit or older than the age
    /// limit: the oldest are first in the order, so this is O(evicted).
    fn evict(&self, state: &mut State, settings: &Settings, now: u64) {
        let excess = state.order.recent.len().saturating_sub(settings.max_items);
        let expired = |last: u64| {
            settings
                .max_age_ms
                .is_some_and(|age| last.saturating_add(age) < now)
        };
        let doomed: Vec<u64> = state
            .order
            .recent
            .keys()
            .enumerate()
            .take_while(|&(rank, &(last, _))| rank < excess || expired(last))
            .map(|(_, &(_, id))| id)
            .collect();
        if !doomed.is_empty() {
            self.remove(state, &doomed);
        }
    }

    fn remove(&self, state: &mut State, ids: &[u64]) {
        let mut orphans = Vec::new();
        for id in ids {
            let Some(clip) = state.clips.remove(id) else {
                continue;
            };
            state.order.remove(&clip.row);
            state.by_hash.remove(&clip.row.hash);
            for rep in clip.row.reps {
                let RepData::Blob(blob) = rep.data else {
                    continue;
                };
                if let Some(count) = state.blob_refs.get_mut(&blob) {
                    *count -= 1;
                    if *count == 0 {
                        state.blob_refs.remove(&blob);
                        self.pending
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .remove(&blob);
                        self.doomed
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .insert(blob.clone());
                        orphans.push(blob);
                    }
                }
            }
        }
        self.writer.send(Op::Delete {
            ids: ids.to_vec(),
            blobs: orphans,
        });
    }

    fn publish(&self, state: &State) {
        self.index.store(Arc::new(ClipIndex {
            entries: state.order.entries(),
        }));
    }

    /// How the clip is listed and searched.
    fn entry(&self, row: &Row, settings: &Settings) -> Entry {
        let limit = settings.search_max_chars.max(settings.title_max_chars);
        let plain = row
            .reps
            .iter()
            .find(|r| r.uti == settings.plain_text)
            .and_then(|r| self.rep_text(r, limit));
        let files: Vec<PathBuf> = row
            .reps
            .iter()
            .filter(|r| r.uti == settings.file_url)
            .filter_map(|r| match &r.data {
                RepData::Text(url) => file_path(url),
                RepData::Blob(_) => None,
            })
            .collect();
        let image_blob = settings.image_types.iter().find_map(|uti| {
            row.reps.iter().find_map(|r| match &r.data {
                RepData::Blob(blob) if &r.uti == uti => Some(blob),
                _ => None,
            })
        });
        let image = image_blob.and_then(|blob| self.blobs.as_ref().map(|b| b.path(blob)));
        let (kind, title, search, preview) = if let Some(first) = files.first() {
            let names: Vec<Cow<'_, str>> = files
                .iter()
                .map(|f| {
                    f.file_name()
                        .map_or_else(|| f.to_string_lossy(), |n| n.to_string_lossy())
                })
                .collect();
            let paths: Vec<Cow<'_, str>> = files.iter().map(|f| f.to_string_lossy()).collect();
            (
                Kind::Files,
                names.join(", "),
                paths.join(" "),
                Some(first.clone()),
            )
        } else if let Some(text) = &plain {
            let kind = if is_link(text, &settings.link_schemes) {
                Kind::Link
            } else if Rgba::parse(text).is_some() {
                Kind::Color
            } else {
                Kind::Text
            };
            (kind, first_line(text), collapse(text), None)
        } else if image.is_some() {
            (Kind::Image, String::new(), String::new(), image)
        } else {
            (Kind::Text, String::new(), String::new(), None)
        };
        let dimensions = image_blob
            .filter(|_| kind == Kind::Image)
            .and_then(|blob| self.image_size(blob));
        let color = plain
            .as_deref()
            .filter(|_| kind == Kind::Color)
            .and_then(Rgba::parse);
        Entry {
            id: row.id,
            key: format!("{ID}:{}", row.id),
            dimensions,
            color,
            title: truncate(&title, settings.title_max_chars),
            kind,
            preview,
            source_name: row.source_name.clone(),
            bytes: row.bytes,
            pinned: row.pinned_at.is_some(),
            has_plain_text: plain.is_some(),
            fields: [(
                Haystack::new(&truncate(&search, settings.search_max_chars)),
                1.0,
            )],
        }
    }

    /// Width and height of an image blob, from its header (the bytes still
    /// waiting for the writer, else the file).
    fn image_size(&self, blob: &str) -> Option<(u32, u32)> {
        let pending = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(blob)
            .cloned();
        let size = match pending {
            Some(bytes) => imagesize::blob_size(&bytes),
            None => imagesize::size(self.blobs.as_ref()?.path(blob)),
        }
        .ok()?;
        Some((
            u32::try_from(size.width).ok()?,
            u32::try_from(size.height).ok()?,
        ))
    }

    /// The first `max_chars` of a representation's text.
    fn rep_text(&self, rep: &Rep, max_chars: usize) -> Option<String> {
        let max_bytes = max_chars.saturating_mul(4);
        match &rep.data {
            RepData::Text(text) => Some(truncate(text, max_chars)),
            RepData::Blob(blob) => {
                let pending = self
                    .pending
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(blob)
                    .cloned();
                let bytes = if let Some(bytes) = pending {
                    bytes[..bytes.len().min(max_bytes)].to_vec()
                } else {
                    let mut prefix = Vec::new();
                    std::fs::File::open(self.blobs.as_ref()?.path(blob))
                        .ok()?
                        .take(max_bytes as u64)
                        .read_to_end(&mut prefix)
                        .ok()?;
                    prefix
                };
                Some(truncate(&String::from_utf8_lossy(&bytes), max_chars))
            }
        }
    }
}

/// Text up to the inline limit stays in memory and the database;
/// images and larger data become content-addressed blobs. `None` if a
/// spooled file can't be read.
fn store_rep(data: Data, settings: &Settings) -> Option<(Rep, Option<NewBlob>)> {
    let uti = data.uti;
    let bytes = match data.content {
        Content::File { path, .. } => {
            let mut hasher = blake3::Hasher::new();
            hasher
                .update_reader(std::fs::File::open(&path).ok()?)
                .ok()?;
            let hash = hasher.finalize().to_hex().to_string();
            let rep = Rep {
                uti,
                data: RepData::Blob(hash.clone()),
            };
            return Some((rep, Some(NewBlob::File(hash, path))));
        }
        Content::Bytes(bytes) => bytes,
    };
    let inline =
        !settings.image_types.contains(&uti) && bytes.len() <= settings.inline_text_max_bytes;
    let bytes = match String::from_utf8(bytes) {
        Ok(text) if inline => {
            let rep = Rep {
                uti,
                data: RepData::Text(text),
            };
            return Some((rep, None));
        }
        Ok(text) => text.into_bytes(),
        Err(e) => e.into_bytes(),
    };
    let hash = blake3::hash(&bytes).to_hex().to_string();
    let rep = Rep {
        uti,
        data: RepData::Blob(hash.clone()),
    };
    Some((rep, Some(NewBlob::Bytes(hash, Arc::from(bytes)))))
}

/// Deletes spooled files that were not moved into the history.
struct SpoolGuard(Vec<PathBuf>);

impl Drop for SpoolGuard {
    fn drop(&mut self) {
        for file in &self.0 {
            match std::fs::remove_file(file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    log::warn!("spooled clipboard file not removed: {e}");
                }
                _ => {}
            }
        }
    }
}

/// Identity of a copy for deduplication: its representations, minus types
/// that vary between otherwise identical copies, in a stable order.
fn digest(reps: &[Rep], ignored: &HashSet<String>) -> [u8; 32] {
    let mut parts: Vec<&Rep> = reps.iter().filter(|r| !ignored.contains(&r.uti)).collect();
    parts.sort_unstable_by(|a, b| (&a.uti, &a.data).cmp(&(&b.uti, &b.data)));
    let mut hasher = blake3::Hasher::new();
    for rep in parts {
        let (tag, bytes): (u8, &[u8]) = match &rep.data {
            RepData::Text(text) => (0, text.as_bytes()),
            RepData::Blob(blob) => (1, blob.as_bytes()),
        };
        hasher.update(&(rep.uti.len() as u64).to_le_bytes());
        hasher.update(rep.uti.as_bytes());
        hasher.update(&[tag]);
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    *hasher.finalize().as_bytes()
}

const NO_CHANGE: i64 = i64::MIN;

fn is_newer(last: Option<i64>, change_count: i64) -> bool {
    last.is_none_or(|last| change_count > last)
}

fn file_path(url: &str) -> Option<PathBuf> {
    let path = url.strip_prefix("file://")?;
    let path = path.strip_prefix("localhost").unwrap_or(path);
    Some(PathBuf::from(percent_decode(path)))
}

fn is_link(text: &str, schemes: &[String]) -> bool {
    let text = text.trim();
    !text.contains(char::is_whitespace)
        && text.split_once("://").is_some_and(|(scheme, rest)| {
            !rest.is_empty() && schemes.iter().any(|s| s.eq_ignore_ascii_case(scheme))
        })
}

fn first_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default()
        .to_owned()
}

/// Whitespace runs (newlines, tabs) become single spaces.
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => text[..end].to_owned(),
        None => text.to_owned(),
    }
}
