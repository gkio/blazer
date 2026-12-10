//! The engine: one query interface over every provider.
//!
//! A query takes a snapshot of each provider, collects cheap hits through the
//! shared matcher, ranks them, and materialises only the top results.
//! Ranking order: placement (pinned sections first), then match tier, then
//! the weighted match score plus a bounded usage bonus, then the shorter
//! matched text, then the item key so ties are deterministic.
//!
//! Everything derived from the configuration lives in a `Catalog` that is
//! swapped whole when the config file changes; queries in flight keep the
//! catalog they started with. Usage history outlives catalogs.

use std::cmp::{Ordering, Reverse};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};

use arc_swap::ArcSwap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::clipboard::{Capture, ClipboardStore, Offer};
use crate::config::{self, Config, ConfigError};
use crate::frecency::{self, Frecency};
use crate::model::{Action, Effect, Outcome, Preview, ToastStyle};
use crate::provider::{Hit, HitSource, Host, Placement, Provider, ProviderError, Sink, Snapshot};
use crate::providers::calculator::rates::{self, Rates};
use crate::providers::windows as windows_provider;
use crate::providers::{
    apps, assistant, calculator, clipboard, commands, glyphs, ports, quicklinks, scripts,
    snippets as snippet_provider, system, url, work_hours,
};
use crate::query::{Matcher, Query};
use crate::refresh::Freshness;
use crate::results::{ResultSet, Row, SectionRange};
use crate::shortcut::Shortcut;
use crate::snippets::{self, Snippets};
use crate::watch::{Watch, watch};
use crate::windows;

const ASSIGN_HOTKEY: &str = "assign-hotkey";
const REMOVE_HOTKEY: &str = "remove-hotkey";
const LAUNCHER: &str = "launcher";
const FRECENCY_FILE: &str = "frecency.json";
const CLIPBOARD_DIR: &str = "clipboard";
const EXCHANGE_RATES_DIR: &str = "exchange-rates";

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("unknown item `{0}`")]
    UnknownItem(String),
    #[error("`{key}` cannot have a hotkey")]
    NoHotkeys { key: String },
    #[error("shortcut already used by {key}")]
    ShortcutTaken { key: String },
    #[error(transparent)]
    Provider(#[from] ProviderError),
}

/// Receives engine events; called from background threads.
pub trait Listener: Send + Sync {
    fn invalidated(&self);
    fn outcome(&self, outcome: Outcome);
    /// The user's config file changed and was applied: settings, hotkeys and
    /// results may differ.
    fn config_changed(&self) {}
    /// Download `url` and hand the body to [`Engine::fetched`]; the engine
    /// itself never touches the network. Ignoring it disables the features
    /// that need downloads (currency conversion).
    fn fetch(&self, _url: String) {}
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyBinding {
    pub key: String,
    pub action_id: String,
    pub shortcut: Shortcut,
}

/// Everything derived from one configuration. Replaced whole on change.
struct Catalog {
    config: Config,
    /// Shared with result sets, which mark bound items with their hotkey.
    hotkeys: Arc<HashMap<String, Shortcut>>,
    /// Shared between catalogs while the provider settings stay the same,
    /// so an unrelated edit (a hotkey) doesn't re-index anything.
    providers: Arc<Vec<Box<dyn Provider>>>,
    /// Resolved once per configuration: arranging a window must not parse.
    windows: windows::Settings,
}

impl Catalog {
    fn new(config: Config, providers: Arc<Vec<Box<dyn Provider>>>) -> Result<Self, ConfigError> {
        let hotkeys = Arc::new(config.hotkeys()?.into_iter().collect());
        let windows = windows::Settings::from_config(&config.providers.windows).map_err(|e| {
            ConfigError::Key {
                field: e.field,
                name: e.value,
            }
        })?;
        Ok(Self {
            config,
            hotkeys,
            providers,
            windows,
        })
    }

    fn route<'k>(&self, key: &'k str) -> Option<(&dyn Provider, &'k str)> {
        let (prefix, id) = key.split_once(':')?;
        let provider = self.providers.iter().find(|p| p.info().id == prefix)?;
        Some((provider.as_ref(), id))
    }

    fn section_title(&self, provider: usize) -> String {
        self.providers[provider].info().section_title.clone()
    }
}

fn build_providers(
    config: &Config,
    host: &Arc<dyn Host>,
    snippets: &Arc<Snippets>,
    clipboard: &Arc<ClipboardStore>,
    rates: &Arc<Rates>,
    config_path: &Path,
) -> Vec<Box<dyn Provider>> {
    let p = &config.providers;
    let keyword_weight = config.ranking.keyword_weight;
    let mut providers: Vec<Box<dyn Provider>> = vec![
        Box::new(calculator::CalculatorProvider::new(
            &p.calculator,
            Some(Arc::clone(rates)),
        )),
        Box::new(apps::AppsProvider::new(
            apps::Settings::from_config(&p.apps, keyword_weight),
            p.apps.weight,
            Freshness {
                debounce: Duration::from_millis(p.apps.watch_debounce_ms),
                max_age: Duration::from_secs(p.apps.rescan_after_seconds),
            },
            Arc::clone(host),
        )),
        Box::new(scripts::ScriptsProvider::new(
            scripts::Settings::from_config(&p.scripts, keyword_weight),
            p.scripts.weight,
            Freshness {
                debounce: Duration::from_millis(p.scripts.watch_debounce_ms),
                max_age: Duration::from_secs(p.scripts.rescan_after_seconds),
            },
            Arc::clone(host),
        )),
        Box::new(glyphs::GlyphsProvider::new(
            &p.glyphs,
            glyphs::Settings::from_config(&p.glyphs, keyword_weight),
        )),
        Box::new(windows_provider::WindowsProvider::new(&p.windows)),
        Box::new(url::UrlProvider::new(&p.url)),
        Box::new(system::SystemProvider::new(
            &p.system,
            keyword_weight,
            config_path,
        )),
        Box::new(ports::PortsProvider::new(
            &p.ports,
            ports::Settings::from_config(&p.ports, keyword_weight),
            Arc::clone(host),
        )),
        Box::new(snippet_provider::SnippetsProvider::new(
            &p.snippets,
            Arc::clone(snippets),
        )),
    ];
    if p.clipboard.enabled {
        providers.push(Box::new(clipboard::ClipboardProvider::new(
            &p.clipboard,
            Arc::clone(clipboard),
            Arc::clone(host),
        )));
    }
    let (links, quickrun) = quicklinks::providers(
        &p.quicklinks,
        config.placeholders.date_formats(),
        Some(Arc::clone(clipboard) as Arc<dyn snippets::ClipboardHistory>),
        Arc::clone(snippets),
    );
    providers.push(Box::new(links));
    providers.push(Box::new(quickrun));
    providers.push(Box::new(assistant::AssistantProvider::new(&p.assistant)));
    providers.push(Box::new(work_hours::WorkHoursProvider::new(&p.work_hours)));
    // Root commands for every scoped provider.
    let scopes = providers
        .iter()
        .filter_map(|p| Some((p.info().id, p.info().scope.clone()?)))
        .collect();
    providers.push(Box::new(commands::CommandsProvider::new(
        &p.commands,
        scopes,
    )));
    providers
}

/// Reused between queries so a keystroke allocates almost nothing.
#[derive(Default)]
struct Scratch {
    matcher: Matcher,
    hits: Vec<Hit>,
}

/// Forwards provider callbacks to whichever listener the shell installed.
#[derive(Default)]
struct Relay(RwLock<Option<Arc<dyn Listener>>>);

impl Relay {
    fn listener(&self) -> Option<Arc<dyn Listener>> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Relay {
    fn config_changed(&self) {
        if let Some(l) = self.listener() {
            l.config_changed();
        }
    }

    fn fetch(&self, url: &str) {
        if let Some(l) = self.listener() {
            l.fetch(url.to_owned());
        }
    }
}

impl Host for Relay {
    fn invalidated(&self) {
        if let Some(l) = self.listener() {
            l.invalidated();
        }
    }

    fn outcome(&self, outcome: Outcome) {
        if let Some(l) = self.listener() {
            l.outcome(outcome);
        }
    }
}

pub struct Engine {
    config_path: PathBuf,
    catalog: ArcSwap<Catalog>,
    /// The user's config text the catalog was built from (`None`: no file).
    /// Locking it also serialises changes to the catalog.
    applied: Mutex<Option<String>>,
    frecency: Frecency,
    /// Outlives catalogs: a config reload must not drop the history.
    clipboard: Arc<ClipboardStore>,
    /// Downloaded exchange rates; outlive catalogs.
    rates: Arc<Rates>,
    scratch: Mutex<Scratch>,
    generation: AtomicU64,
    relay: Arc<Relay>,
    host: Arc<dyn Host>,
    config_watch: Mutex<Option<Watch>>,
    /// Per-window arrangement history; outlives config reloads.
    window_history: windows::History,
    /// Typing state outlives catalogs: reconfigured in place on reload.
    snippets: Arc<Snippets>,
}

impl Engine {
    /// Load the config at `config_path` (it may not exist) and index every
    /// provider. Usage history lives in `data_dir`.
    pub fn new(config_path: &Path, data_dir: &Path) -> Result<Self, EngineError> {
        let text = read_config(config_path)?;
        let config = Config::from_overlay(text.as_deref(), &config_path.display().to_string())?;
        let relay = Arc::new(Relay::default());
        let host: Arc<dyn Host> = Arc::clone(&relay) as Arc<dyn Host>;
        let snippets = Arc::new(Snippets::new(snippet_settings(&config)?, Arc::clone(&host)));
        let clipboard = Arc::new(open_clipboard(
            &data_dir.join(CLIPBOARD_DIR),
            &config.providers.clipboard,
        )?);
        snippets.set_clipboard_history(Some(
            Arc::clone(&clipboard) as Arc<dyn snippets::ClipboardHistory>
        ));
        let rates = Arc::new(Rates::new(
            &config.providers.calculator.currency,
            Some(data_dir.join(EXCHANGE_RATES_DIR)),
            {
                let relay = Arc::clone(&relay);
                Arc::new(move |url: &str| relay.fetch(url))
            },
            {
                let host = Arc::clone(&host);
                Box::new(move || host.invalidated())
            },
        ));
        let providers = Arc::new(build_providers(
            &config,
            &host,
            &snippets,
            &clipboard,
            &rates,
            config_path,
        ));
        let r = &config.ranking;
        let frecency = Frecency::open(
            &data_dir.join(FRECENCY_FILE),
            frecency::Params {
                half_life_days: f64::from(r.frecency_half_life_days),
                saturation: f64::from(r.frecency_saturation),
                write_delay: Duration::from_millis(r.frecency_write_delay_ms),
            },
        );
        let window_history = windows::History::new(config.providers.windows.remembered_windows);
        Ok(Self {
            config_path: config_path.to_owned(),
            window_history,
            catalog: ArcSwap::from_pointee(Catalog::new(config, providers)?),
            applied: Mutex::new(text),
            frecency,
            clipboard,
            rates,
            scratch: Mutex::default(),
            generation: AtomicU64::new(0),
            relay,
            host,
            config_watch: Mutex::new(None),
            snippets,
        })
    }

    /// Apply edits to the user's config file as they are saved. A file that
    /// fails to load keeps the last good configuration and is reported as a
    /// failure outcome. Stops when the engine is dropped.
    pub fn watch_config(self: &Arc<Self>, debounce: Duration) -> Result<(), EngineError> {
        let Some(dir) = self.config_path.parent().map(Path::to_owned) else {
            return Ok(()); // a bare file name: nothing to watch
        };
        std::fs::create_dir_all(&dir).map_err(|source| ConfigError::Write {
            path: dir.clone(),
            source,
        })?;
        let engine: Weak<Self> = Arc::downgrade(self);
        let handle = watch(&[dir], debounce, move || {
            let Some(engine) = engine.upgrade() else {
                return;
            };
            match engine.reload() {
                Ok(true) => engine.relay.config_changed(),
                Ok(false) => {}
                Err(e) => engine.relay.outcome(Outcome::stay(vec![Effect::Toast {
                    style: ToastStyle::Failure,
                    title: "Configuration not applied".into(),
                    message: Some(e.to_string()),
                }])),
            }
        })
        .map_err(|e| ProviderError::Failed(format!("cannot watch the configuration: {e}")))?;
        *self
            .config_watch
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(handle);
        Ok(())
    }

    /// Re-read the user's config; returns whether anything changed. On error
    /// the current configuration stays in effect. Providers are rebuilt only
    /// when their settings changed.
    pub fn reload(&self) -> Result<bool, EngineError> {
        let mut applied = self.applied.lock().unwrap_or_else(PoisonError::into_inner);
        let text = read_config(&self.config_path)?;
        if text == *applied {
            return Ok(false);
        }
        let config =
            Config::from_overlay(text.as_deref(), &self.config_path.display().to_string())?;
        let current = self.catalog.load();
        if config.providers.snippets != current.config.providers.snippets
            || config.placeholders != current.config.placeholders
            || config.ranking.keyword_weight.to_bits()
                != current.config.ranking.keyword_weight.to_bits()
        {
            self.snippets.reconfigure(snippet_settings(&config)?);
        }
        // Providers are built from these sections; anything else (appearance,
        // ranking weights read per query) applies without a rebuild.
        let providers = if config.providers == current.config.providers
            && config.placeholders == current.config.placeholders
            // Did the configured value change? Exact, not approximate.
            && config.ranking.keyword_weight.to_bits()
                == current.config.ranking.keyword_weight.to_bits()
        {
            Arc::clone(&current.providers)
        } else {
            self.clipboard
                .configure(&config.providers.clipboard, clipboard::now())
                .map_err(|e| ProviderError::Failed(e.to_string()))?;
            Arc::new(build_providers(
                &config,
                &self.host,
                &self.snippets,
                &self.clipboard,
                &self.rates,
                &self.config_path,
            ))
        };
        self.catalog
            .store(Arc::new(Catalog::new(config, providers)?));
        *applied = text;
        Ok(true)
    }

    /// Text expansion: keyboard events in, injection plans out.
    pub fn snippets(&self) -> &Snippets {
        &self.snippets
    }

    /// Read the current configuration.
    pub fn with_config<R>(&self, f: impl FnOnce(&Config) -> R) -> R {
        f(&self.catalog.load().config)
    }

    pub fn set_listener(&self, listener: Option<Arc<dyn Listener>>) {
        *self.relay.0.write().unwrap_or_else(PoisonError::into_inner) = listener;
    }

    /// Which pasteboard types to read for a copy, per pasteboard item, or
    /// `None` when it must not be recorded. Decided from type names alone.
    pub fn clipboard_plan(&self, offer: &Offer) -> Option<Vec<Vec<String>>> {
        self.clipboard.plan(offer)
    }

    /// Record a copy read according to `clipboard_plan`. Never blocks on
    /// I/O; call it off the main thread anyway (large images are hashed).
    pub fn capture_clipboard(&self, capture: Capture) -> bool {
        let stored = self.clipboard.capture(capture, clipboard::now());
        if stored {
            self.relay.invalidated();
        }
        stored
    }

    /// Where the shell writes pasteboard data too large to pass inline;
    /// `None` when the history is in memory only (send everything inline).
    pub fn clipboard_spool_dir(&self) -> Option<PathBuf> {
        self.clipboard.spool_dir().map(Path::to_owned)
    }

    pub fn set_clipboard_paused(&self, paused: bool) {
        self.clipboard.set_paused(paused);
    }

    pub fn clipboard_paused(&self) -> bool {
        self.clipboard.is_paused()
    }

    /// Ranked results for `text` across the root providers. Synchronous and
    /// cheap: built for every keystroke.
    /// The body the shell downloaded for a [`Listener::fetch`] of `url`.
    /// Returns whether it was used.
    pub fn fetched(&self, url: &str, body: &[u8]) -> bool {
        self.rates.fetched(url, body, rates::now_ms())
    }

    pub fn query(&self, text: &str) -> ResultSet {
        self.collect(text, None)
    }

    /// Results inside one provider's scope (Clipboard History, Emoji...). An
    /// empty `text` lists every item in the provider's own order.
    pub fn query_scope(&self, scope: &str, text: &str) -> ResultSet {
        self.collect(text, Some(scope))
    }

    fn collect(&self, text: &str, scope: Option<&str>) -> ResultSet {
        let generation = self.generation.fetch_add(1, AtomicOrdering::Relaxed) + 1;
        let query = Query::new(text);
        let catalog = self.catalog.load();
        let included = |provider: &dyn Provider| {
            let info = provider.info();
            match scope {
                Some(scope) => info.id == scope,
                None => info.scope.as_ref().is_none_or(|s| s.in_root),
            }
        };
        let browsing = query.is_empty() && scope.is_some();
        if query.is_empty() && !browsing {
            return ResultSet::empty(generation);
        }
        let snapshots: Vec<Option<Arc<dyn Snapshot>>> = catalog
            .providers
            .iter()
            .map(|p| included(p.as_ref()).then(|| p.snapshot()))
            .collect();
        let mut scratch = self.scratch.lock().unwrap_or_else(PoisonError::into_inner);
        let Scratch { matcher, hits } = &mut *scratch;
        hits.clear();
        for (provider, snapshot) in snapshots.iter().enumerate() {
            let Some(snapshot) = snapshot else { continue };
            let mut sink = Sink {
                matcher,
                hits,
                provider,
            };
            if browsing {
                snapshot.browse(&mut sink);
            } else {
                snapshot.search(&query, &mut sink);
            }
        }
        // Fallbacks are for queries nothing else answers.
        if hits.iter().any(|h| h.placement != Placement::Fallback) {
            hits.retain(|h| h.placement != Placement::Fallback);
        }
        let limit = if scope.is_some() {
            catalog.config.search.scope_max_results
        } else {
            catalog.config.search.max_results
        };
        let mut recents = 0;
        if browsing {
            // The provider's order is the order, after what was used last.
            // Before the cut: a recent item may be listed beyond it.
            for (provider, snapshot) in catalog.providers.iter().zip(&snapshots) {
                if let (Some(scope), Some(_)) = (&provider.info().scope, snapshot) {
                    recents = self.recents_first(hits, &snapshots, scope.recents);
                }
            }
            hits.truncate(limit);
            recents = recents.min(hits.len());
        } else {
            self.rank(hits, &snapshots, &catalog, limit);
        }
        let grouped = scope.is_none() && catalog.config.search.group_by_provider;
        let (mut sections, rows) = Self::arrange(hits.drain(..), &catalog, grouped);
        if recents > 0 {
            sections = vec![SectionRange {
                title: catalog.config.search.recents_title.clone(),
                start: 0,
                count: recents,
            }];
            if let Some(next) = rows.get(recents) {
                sections.push(SectionRange {
                    title: catalog.section_title(next.provider),
                    start: recents,
                    count: rows.len() - recents,
                });
            }
        }
        ResultSet::new(
            generation,
            sections,
            rows,
            snapshots,
            Arc::clone(&catalog.hotkeys),
        )
    }

    /// Actions for `key`, primary first; empty if the item is unknown.
    /// What the preview pane shows for `key`; `None`: show the row itself.
    pub fn preview(&self, key: &str) -> Option<Preview> {
        let catalog = self.catalog.load();
        let (provider, id) = catalog.route(key)?;
        provider.preview(id)
    }

    pub fn actions(&self, key: &str) -> Vec<Action> {
        let catalog = self.catalog.load();
        let Some((provider, id)) = catalog.route(key) else {
            return Vec::new();
        };
        let Some(mut actions) = provider.actions(id) else {
            return Vec::new();
        };
        if provider.info().hotkey_action.is_some() {
            let bound = catalog.hotkeys.contains_key(key);
            let title = if bound {
                "Change Hotkey"
            } else {
                "Assign Hotkey"
            };
            actions.push(Action::new(ASSIGN_HOTKEY, title, "keyboard"));
            if bound {
                actions.push(Action::new(
                    REMOVE_HOTKEY,
                    "Remove Hotkey",
                    "keyboard.badge.ellipsis",
                ));
            }
        }
        actions
    }

    /// Run `action` on `key`, recording the use.
    pub fn activate(
        &self,
        key: &str,
        action: &str,
        arguments: &[String],
    ) -> Result<Outcome, EngineError> {
        let catalog = self.catalog.load();
        let (provider, id) = catalog
            .route(key)
            .ok_or_else(|| EngineError::UnknownItem(key.to_owned()))?;
        match action {
            ASSIGN_HOTKEY => {
                return Ok(Outcome::stay(vec![Effect::RecordHotkey {
                    key: key.to_owned(),
                }]));
            }
            REMOVE_HOTKEY => {
                self.set_hotkey(key, None)?;
                return Ok(Outcome::stay(vec![Effect::Hud {
                    text: "Hotkey Removed".into(),
                }]));
            }
            _ => {}
        }
        let outcome = match provider.activate(id, action, arguments) {
            Ok(outcome) => outcome,
            // A failure the user can act on is shown, not thrown.
            Err(ProviderError::Failed(message)) => {
                return Ok(Outcome::stay(vec![Effect::Toast {
                    style: ToastStyle::Failure,
                    title: message,
                    message: None,
                }]));
            }
            Err(e) => return Err(e.into()),
        };
        if !provider.info().ephemeral {
            self.frecency.record(key, unix_now());
        }
        Ok(outcome)
    }

    /// Where window action `action` (from `Effect::ArrangeWindow`) puts the
    /// window described by `context`, recorded for repeats and restore.
    /// `None`: nothing to do. Allocation-free; well under a microsecond.
    pub fn arrange_window(
        &self,
        action: &str,
        context: &windows::Context<'_>,
    ) -> Option<windows::Target> {
        let action = windows::Action::parse(action)?;
        let catalog = self.catalog.load();
        windows::arrange(action, context, &catalog.windows, &self.window_history)
    }

    /// The snap area under the pointer at `(x, y)` while a window at
    /// `window` is dragged: its action id (run it with [`arrange_window`]
    /// on release), the preview frame and the screen. Pure; records nothing.
    ///
    /// [`arrange_window`]: Self::arrange_window
    pub fn snap_window(
        &self,
        x: f64,
        y: f64,
        window: windows::Rect,
        screens: &[windows::Screen],
    ) -> Option<(String, windows::Rect, usize)> {
        let catalog = self.catalog.load();
        windows::snap(x, y, window, screens, &catalog.windows)
            .map(|t| (t.action.to_owned(), t.frame, t.screen))
    }

    /// Optional: the frame the shell read back after arranging (an app may
    /// refuse the exact size). Without it the target frame is assumed.
    pub fn window_moved(&self, window: u64, frame: windows::Rect) {
        self.window_history.moved(window, frame);
    }

    /// Item hotkeys to register globally.
    pub fn hotkeys(&self) -> Vec<HotkeyBinding> {
        let catalog = self.catalog.load();
        let mut bindings: Vec<_> = catalog
            .hotkeys
            .iter()
            .filter_map(|(key, &shortcut)| {
                let action = catalog.route(key)?.0.info().hotkey_action?;
                Some(HotkeyBinding {
                    key: key.clone(),
                    action_id: action.to_owned(),
                    shortcut,
                })
            })
            .collect();
        bindings.sort_by(|a, b| a.key.cmp(&b.key));
        bindings
    }

    /// Bind (or with `None`, unbind) a global hotkey to `key`, persisting it
    /// in the user's config.
    pub fn set_hotkey(&self, key: &str, shortcut: Option<Shortcut>) -> Result<(), EngineError> {
        let mut applied = self.applied.lock().unwrap_or_else(PoisonError::into_inner);
        let catalog = self.catalog.load_full();
        let (provider, _) = catalog
            .route(key)
            .ok_or_else(|| EngineError::UnknownItem(key.to_owned()))?;
        if provider.info().hotkey_action.is_none() {
            return Err(EngineError::NoHotkeys {
                key: key.to_owned(),
            });
        }
        if let Some(shortcut) = shortcut {
            if catalog.config.launcher_shortcut()? == Some(shortcut) {
                return Err(EngineError::ShortcutTaken {
                    key: LAUNCHER.into(),
                });
            }
            if let Some((owner, _)) = catalog
                .hotkeys
                .iter()
                .find(|(k, s)| **s == shortcut && *k != key)
            {
                return Err(EngineError::ShortcutTaken { key: owner.clone() });
            }
        }
        config::write_hotkey(&self.config_path, key, shortcut)?;
        // Our own write: apply it here so the config watcher sees nothing new.
        let text = read_config(&self.config_path)?;
        let config =
            Config::from_overlay(text.as_deref(), &self.config_path.display().to_string())?;
        self.catalog.store(Arc::new(Catalog::new(
            config,
            Arc::clone(&catalog.providers),
        )?));
        *applied = text;
        Ok(())
    }

    /// Move the `count` most recently used hits to the front, latest first;
    /// the others keep their order. Returns how many were moved.
    fn recents_first(
        &self,
        hits: &mut [Hit],
        snapshots: &[Option<Arc<dyn Snapshot>>],
        count: usize,
    ) -> usize {
        let usage = self.frecency.view(unix_now());
        if count == 0 || usage.is_empty() {
            return 0;
        }
        let mut recent: Vec<(Reverse<u64>, usize)> = hits
            .iter()
            .enumerate()
            .filter_map(|(at, hit)| Some((Reverse(usage.last_used(hit_key(hit, snapshots))?), at)))
            .collect();
        recent.sort_unstable();
        recent.truncate(count);
        for hit in hits.iter_mut() {
            hit.order = u128::MAX;
        }
        for (order, &(_, at)) in (0..).zip(&recent) {
            hits[at].order = order;
        }
        hits.sort_by_key(|hit| hit.order);
        recent.len()
    }

    /// Score every hit, then keep the best `max_results` in order.
    fn rank(
        &self,
        hits: &mut Vec<Hit>,
        snapshots: &[Option<Arc<dyn Snapshot>>],
        catalog: &Catalog,
        limit: usize,
    ) {
        let config = &catalog.config;
        let usage = self.frecency.view(unix_now());
        let usage_weight = config.ranking.frecency_weight;
        for hit in hits.iter_mut() {
            let info = catalog.providers[hit.provider].info();
            let bonus = if info.ephemeral || usage.is_empty() {
                0.0
            } else {
                usage.bonus(hit_key(hit, snapshots))
            };
            hit.rank = hit.matched.score * info.weight + usage_weight * bonus;
            hit.order = sort_key(hit);
        }
        // Integer comparison first; the item key only breaks exact ties.
        let order = |a: &Hit, b: &Hit| -> Ordering {
            a.order
                .cmp(&b.order)
                .then_with(|| hit_key(a, snapshots).cmp(hit_key(b, snapshots)))
        };
        if hits.len() > limit && limit > 0 {
            hits.select_nth_unstable_by(limit - 1, order);
            hits.truncate(limit);
        }
        hits.sort_unstable_by(order);
    }

    /// Order ranked hits into sections without building any item: pinned
    /// answers first, each in its provider's section. Then, when `grouped`,
    /// the single best result as the top hit followed by one section per
    /// provider in the order of its best remaining result; otherwise one
    /// results section. Hits keep their ranked order within a section.
    fn arrange(
        hits: impl Iterator<Item = Hit>,
        catalog: &Catalog,
        grouped: bool,
    ) -> (Vec<SectionRange>, Vec<Row>) {
        let mut pinned: Vec<(usize, Vec<Row>)> = Vec::new();
        let mut ranked: Vec<Row> = Vec::new();
        for hit in hits {
            let row = Row {
                provider: hit.provider,
                source: hit.source,
            };
            if !matches!(hit.placement, Placement::Pinned(_)) {
                ranked.push(row);
            } else if let Some((_, group)) = pinned.last_mut().filter(|(p, _)| *p == row.provider) {
                group.push(row);
            } else {
                pinned.push((row.provider, vec![row]));
            }
        }
        let mut layout = Layout::default();
        for (provider, group) in pinned {
            layout.push(catalog.section_title(provider), group);
        }
        let search = &catalog.config.search;
        if !grouped {
            if !ranked.is_empty() {
                layout.push(search.results_title.clone(), ranked);
            }
            return (layout.sections, layout.rows);
        }
        let mut ranked = ranked.into_iter();
        if let Some(top) = ranked.next() {
            layout.push(search.top_hit_title.clone(), vec![top]);
        }
        let mut groups: Vec<(usize, Vec<Row>)> = Vec::new();
        for row in ranked {
            match groups.iter_mut().find(|(p, _)| *p == row.provider) {
                Some((_, group)) => group.push(row),
                None => groups.push((row.provider, vec![row])),
            }
        }
        for (provider, group) in groups {
            layout.push(catalog.section_title(provider), group);
        }
        (layout.sections, layout.rows)
    }
}

/// Sections and their rows, built in order.
#[derive(Default)]
struct Layout {
    sections: Vec<SectionRange>,
    rows: Vec<Row>,
}

impl Layout {
    fn push(&mut self, title: String, rows: Vec<Row>) {
        self.sections.push(SectionRange {
            title,
            start: self.rows.len(),
            count: rows.len(),
        });
        self.rows.extend(rows);
    }
}

fn hit_key<'a>(hit: &'a Hit, snapshots: &'a [Option<Arc<dyn Snapshot>>]) -> &'a str {
    match &hit.source {
        HitSource::Lazy(local) => snapshots[hit.provider]
            .as_ref()
            .map_or("", |s| s.key(*local)),
        HitSource::Ready(item) => &item.key,
    }
}

fn snippet_settings(config: &Config) -> Result<snippets::Settings, ConfigError> {
    snippets::Settings::from_config(
        &config.providers.snippets,
        &config.placeholders,
        config.ranking.keyword_weight,
    )
}

/// Ranking order as one integer, smallest first: placement (pinned sections
/// in their order, then ranked), then match tier (best first), then score
/// (highest first), then matched length (shortest first).
fn sort_key(hit: &Hit) -> u128 {
    let placement: u128 = match hit.placement {
        Placement::Pinned(order) => u128::from(order),
        Placement::Ranked => 1 << 8,
        Placement::Fallback => 1 << 9,
    };
    let tier = u128::from(u8::MAX - hit.matched.tier as u8);
    // For non-negative floats the bit pattern orders like the value;
    // inverting it puts higher scores first.
    let score = u128::from(!hit.rank.max(0.0).to_bits());
    let length = u128::from(hit.matched.length);
    placement << 96 | tier << 88 | score << 32 | length
}

/// The history in `dir`, or in memory when that location can't be used.
fn open_clipboard(
    dir: &Path,
    config: &config::ClipboardConfig,
) -> Result<ClipboardStore, EngineError> {
    let now = clipboard::now();
    ClipboardStore::open(Some(dir), config, now)
        .or_else(|e| {
            log::warn!("clipboard history kept in memory only: {e}");
            ClipboardStore::open(None, config, now)
        })
        .map_err(|e| ProviderError::Failed(e.to_string()).into())
}

/// The user's config text, or `None` when there is no file.
fn read_config(path: &Path) -> Result<Option<String>, ConfigError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(ConfigError::Read {
            path: path.to_owned(),
            source,
        }),
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
