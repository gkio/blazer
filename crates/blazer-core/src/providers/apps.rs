//! Installed applications.
//!
//! Scans the configured directories for `.app` bundles, reads each bundle's
//! `Info.plist`, and keeps the index fresh with a file watcher. The index is
//! swapped atomically, so a query in flight keeps the snapshot it started
//! with.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arc_swap::ArcSwap;
use serde::Deserialize;

use crate::config::AppsConfig;
use crate::model::{Action, Effect, Icon, Item, Outcome};
use crate::provider::{Host, Placement, Provider, ProviderError, ProviderInfo, Sink, Snapshot};
use crate::query::{Haystack, Query, fold};
use crate::refresh::{Freshness, Refresher};
use crate::watch::{Watch, expand_home, watch};

pub const ID: &str = "apps";

const OPEN: &str = "open";
const TOGGLE: &str = "toggle";
const REVEAL: &str = "reveal";
const COPY_PATH: &str = "copy-path";
const OPEN_TITLE: &str = "Open Application";

/// Where and how to find applications, resolved from the config.
#[derive(Debug, Clone)]
pub struct Settings {
    pub directories: Vec<PathBuf>,
    pub extra: Vec<PathBuf>,
    pub exclude: HashSet<String>,
    pub max_depth: usize,
    pub kind: String,
    pub section_title: String,
    pub keyword_weight: f32,
    /// Lowercase bundle-identifier segments too generic to be an alias.
    pub ignored_id_segments: HashSet<String>,
}

impl Settings {
    pub fn from_config(config: &AppsConfig, keyword_weight: f32) -> Self {
        Self {
            directories: config.directories.iter().map(|d| expand_home(d)).collect(),
            extra: config.extra.iter().map(|d| expand_home(d)).collect(),
            exclude: config.exclude.iter().cloned().collect(),
            max_depth: config.max_depth,
            kind: config.kind.clone(),
            section_title: config.section_title.clone(),
            keyword_weight,
            ignored_id_segments: config
                .ignored_id_segments
                .iter()
                .map(|s| s.to_ascii_lowercase())
                .collect(),
        }
    }
}

#[derive(Debug)]
struct App {
    key: String,
    path: String,
    title: String,
    /// Title, then alternative names (e.g. the bundle's display name).
    fields: Box<[(Haystack, f32)]>,
}

/// One immutable generation of the app index.
#[derive(Debug)]
pub struct AppIndex {
    apps: Vec<App>,
    by_key: HashMap<String, u32>,
    kind: String,
}

impl AppIndex {
    pub fn len(&self) -> usize {
        self.apps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
    }

    pub fn titles(&self) -> impl Iterator<Item = &str> {
        self.apps.iter().map(|a| a.title.as_str())
    }

    fn get(&self, key: &str) -> Option<&App> {
        self.by_key.get(key).map(|&i| &self.apps[i as usize])
    }
}

impl Snapshot for AppIndex {
    fn search(&self, query: &Query, sink: &mut Sink<'_>) {
        for (i, app) in (0u32..).zip(&self.apps) {
            if let Some(matched) = sink.score(query, &app.fields) {
                sink.push(i, matched, Placement::Ranked);
            }
        }
    }

    fn key(&self, local: u32) -> &str {
        &self.apps[local as usize].key
    }

    fn has_subtitle(&self, _: u32) -> bool {
        false
    }

    fn resolve(&self, local: u32) -> Option<Item> {
        let app = self.apps.get(local as usize)?;
        Some(Item {
            key: app.key.clone(),
            title: app.title.clone(),
            subtitle: None,
            icon: Icon::File {
                path: app.path.clone(),
            },
            kind: self.kind.clone(),
            accessories: Vec::new(),
            primary_action: OPEN_TITLE.to_owned(),
            arguments: Vec::new(),
        })
    }
}

pub struct AppsProvider {
    info: ProviderInfo,
    index: Arc<ArcSwap<AppIndex>>,
    refresher: Refresher,
    _watch: Option<Watch>,
}

impl AppsProvider {
    /// Index now, then keep the index fresh in the background.
    pub fn new(settings: Settings, weight: f32, freshness: Freshness, host: Arc<dyn Host>) -> Self {
        let section_title = settings.section_title.clone();
        let index = Arc::new(ArcSwap::from_pointee(scan(&settings)));
        let watched = settings.directories.clone();
        let refresh = {
            let index = Arc::clone(&index);
            move || {
                index.store(Arc::new(scan(&settings)));
                host.invalidated();
            }
        };
        let refresher = Refresher::new(freshness.max_age, refresh);
        let watch = watch(&watched, freshness.debounce, {
            let refresher = refresher.clone();
            move || refresher.refresh_now()
        })
        .inspect_err(|e| log::warn!("applications will not refresh automatically: {e}"))
        .ok();
        Self {
            info: ProviderInfo {
                id: ID,
                weight,
                section_title,
                ephemeral: false,
                hotkey_action: Some(TOGGLE),
                scope: None,
            },
            index,
            refresher,
            _watch: watch,
        }
    }

    fn path_of(&self, id: &str) -> Result<String, ProviderError> {
        let key = format!("{ID}:{id}");
        self.index
            .load()
            .get(&key)
            .map(|app| app.path.clone())
            .ok_or(ProviderError::UnknownItem(key))
    }
}

impl Provider for AppsProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        self.refresher.poke();
        self.index.load_full()
    }

    fn actions(&self, id: &str) -> Option<Vec<Action>> {
        self.path_of(id).ok()?;
        Some(vec![
            Action::new(OPEN, OPEN_TITLE, "arrow.up.forward.app"),
            Action::new(REVEAL, "Show in Finder", "folder"),
            Action::new(COPY_PATH, "Copy Path", "doc.on.doc"),
        ])
    }

    fn activate(
        &self,
        id: &str,
        action: &str,
        _arguments: &[String],
    ) -> Result<Outcome, ProviderError> {
        let path = self.path_of(id)?;
        Ok(match action {
            OPEN => Outcome::dismiss(vec![Effect::LaunchApp {
                path,
                toggle: false,
            }]),
            TOGGLE => Outcome::dismiss(vec![Effect::LaunchApp { path, toggle: true }]),
            REVEAL => Outcome::dismiss(vec![Effect::Reveal { path }]),
            COPY_PATH => Outcome::dismiss(vec![
                Effect::copy_text(path),
                Effect::Hud {
                    text: "Copied Path".into(),
                },
            ]),
            other => return Err(ProviderError::UnknownAction(other.to_owned())),
        })
    }
}

/// Build an index from the file system.
pub fn scan(settings: &Settings) -> AppIndex {
    let mut bundles = Vec::new();
    for dir in &settings.directories {
        collect_bundles(dir, settings.max_depth, &mut bundles);
    }
    bundles.extend(settings.extra.iter().filter(|p| p.exists()).cloned());

    // The same bundle can be reachable through symlinks or listed twice.
    let mut seen = HashSet::new();
    bundles.retain(|p| seen.insert(std::fs::canonicalize(p).unwrap_or_else(|_| p.clone())));

    let infos = read_infos(&bundles);
    // Directories are in priority order: the first bundle with an id wins.
    let mut keys = HashSet::with_capacity(bundles.len());
    let mut apps: Vec<App> = bundles
        .iter()
        .zip(infos)
        .filter_map(|(path, info)| make_app(path, info, settings))
        .filter(|app| keys.insert(app.key.clone()))
        .collect();
    apps.sort_by(|a, b| a.title.cmp(&b.title).then_with(|| a.key.cmp(&b.key)));
    let by_key = (0u32..)
        .zip(&apps)
        .map(|(i, app)| (app.key.clone(), i))
        .collect();
    AppIndex {
        apps,
        by_key,
        kind: settings.kind.clone(),
    }
}

fn collect_bundles(dir: &Path, depth_left: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if entry.file_name().as_encoded_bytes().first() == Some(&b'.') {
            continue;
        }
        if path.extension().is_some_and(|e| e == "app") {
            out.push(path);
        } else if depth_left > 0 && std::fs::metadata(&path).is_ok_and(|m| m.is_dir()) {
            collect_bundles(&path, depth_left - 1, out);
        }
    }
}

#[derive(Debug, Default, Deserialize)]
struct InfoPlist {
    #[serde(rename = "CFBundleIdentifier")]
    identifier: Option<String>,
    #[serde(rename = "CFBundleDisplayName")]
    display_name: Option<String>,
    #[serde(rename = "CFBundleName")]
    name: Option<String>,
}

/// Read bundles' `Info.plist`s in parallel: parsing dominates a scan.
fn read_infos(bundles: &[PathBuf]) -> Vec<InfoPlist> {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let chunk = bundles.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let workers: Vec<_> = bundles
            .chunks(chunk)
            .map(|paths| {
                let worker =
                    scope.spawn(move || paths.iter().map(|p| read_info(p)).collect::<Vec<_>>());
                (paths.len(), worker)
            })
            .collect();
        // One entry per bundle even if a worker panicked: callers zip the two.
        workers
            .into_iter()
            .flat_map(|(len, w)| {
                w.join().unwrap_or_else(|_| {
                    std::iter::repeat_with(InfoPlist::default)
                        .take(len)
                        .collect()
                })
            })
            .collect()
    })
}

fn read_info(bundle: &Path) -> InfoPlist {
    plist::from_file(bundle.join("Contents/Info.plist")).unwrap_or_default()
}

fn make_app(path: &Path, info: InfoPlist, settings: &Settings) -> Option<App> {
    // Finder shows the bundle's file name, so that is the title.
    let title = path.file_stem()?.to_string_lossy().into_owned();
    let path_text = path.to_string_lossy().into_owned();
    let excluded = |s: &str| settings.exclude.contains(s);
    if excluded(&title) || excluded(&path_text) || info.identifier.as_deref().is_some_and(excluded)
    {
        return None;
    }
    let mut fields = vec![(Haystack::new(&title), 1.0)];
    let folded = fold(&title);
    let id_name = info.identifier.as_deref().and_then(|id| {
        id.rsplit('.').find(|segment| {
            !settings
                .ignored_id_segments
                .contains(&segment.to_ascii_lowercase())
        })
    });
    let aliases = [info.display_name.as_deref(), info.name.as_deref(), id_name];
    for alias in aliases.into_iter().flatten() {
        if fold(alias) != folded && fields.iter().all(|(h, _)| h.folded() != fold(alias)) {
            fields.push((Haystack::new(alias), settings.keyword_weight));
        }
    }
    let id = info.identifier.unwrap_or_else(|| path_text.clone());
    Some(App {
        key: format!("{ID}:{id}"),
        path: path_text,
        title,
        fields: fields.into_boxed_slice(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle(root: &Path, rel: &str, id: &str, display: Option<&str>) -> PathBuf {
        let path = root.join(rel);
        std::fs::create_dir_all(path.join("Contents")).unwrap();
        let mut dict = plist::Dictionary::new();
        dict.insert("CFBundleIdentifier".into(), id.into());
        if let Some(d) = display {
            dict.insert("CFBundleDisplayName".into(), d.into());
        }
        plist::to_file_xml(path.join("Contents/Info.plist"), &dict).unwrap();
        path
    }

    fn settings(dir: &Path) -> Settings {
        Settings {
            directories: vec![dir.to_owned()],
            extra: vec![],
            exclude: HashSet::new(),
            max_depth: 2,
            kind: "Application".into(),
            section_title: "Applications".into(),
            keyword_weight: 0.8,
            ignored_id_segments: HashSet::from(["app".to_owned()]),
        }
    }

    fn folded_fields(app: &App) -> Vec<&str> {
        app.fields.iter().map(|(h, _)| h.folded()).collect()
    }

    #[test]
    fn bundle_identifier_name_becomes_alias() {
        let dir = tempfile::tempdir().unwrap();
        bundle(dir.path(), "Contacts.app", "com.apple.AddressBook", None);
        assert!(folded_fields(&scan(&settings(dir.path())).apps[0]).contains(&"addressbook"));
    }

    #[test]
    fn generic_identifier_segments_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        bundle(dir.path(), "Chat.app", "com.example.chat.app", None);
        assert_eq!(
            folded_fields(&scan(&settings(dir.path())).apps[0]),
            ["chat"]
        );
    }

    #[test]
    fn first_directory_wins_for_a_shared_bundle_id() {
        let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        bundle(first.path(), "Tool.app", "com.example.tool", None);
        bundle(second.path(), "Tool Copy.app", "com.example.tool", None);
        let mut s = settings(first.path());
        s.directories.push(second.path().to_owned());
        assert_eq!(scan(&s).titles().collect::<Vec<_>>(), ["Tool"]);
    }

    #[test]
    fn indexes_bundles_with_bundle_id_keys() {
        let dir = tempfile::tempdir().unwrap();
        bundle(dir.path(), "Arc.app", "company.thebrowser.Browser", None);
        let index = scan(&settings(dir.path()));
        assert_eq!(index.apps[0].key, "apps:company.thebrowser.Browser");
    }

    #[test]
    fn finds_nested_bundles_within_depth() {
        let dir = tempfile::tempdir().unwrap();
        bundle(
            dir.path(),
            "Utilities/Terminal.app",
            "com.apple.Terminal",
            None,
        );
        bundle(dir.path(), "a/b/c/Deep.app", "deep", None);
        assert_eq!(
            scan(&settings(dir.path())).titles().collect::<Vec<_>>(),
            ["Terminal"]
        );
    }

    #[test]
    fn display_name_becomes_alias() {
        let dir = tempfile::tempdir().unwrap();
        bundle(
            dir.path(),
            "Code.app",
            "com.microsoft.VSCode",
            Some("Visual Studio Code"),
        );
        assert!(
            folded_fields(&scan(&settings(dir.path())).apps[0]).contains(&"visual studio code")
        );
    }

    #[test]
    fn excluded_apps_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        bundle(dir.path(), "Chess.app", "com.apple.Chess", None);
        let mut s = settings(dir.path());
        s.exclude.insert("com.apple.Chess".into());
        assert!(scan(&s).is_empty());
    }

    #[test]
    fn bundle_without_plist_falls_back_to_path_key() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("Bare.app")).unwrap();
        assert!(
            scan(&settings(dir.path())).apps[0]
                .key
                .ends_with("Bare.app")
        );
    }

    #[test]
    fn hidden_directories_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        bundle(dir.path(), ".Trash/Old.app", "old", None);
        assert!(scan(&settings(dir.path())).is_empty());
    }
}
