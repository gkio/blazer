//! The engine: one query interface over every provider.
//!
//! A query takes a snapshot of each provider, collects cheap hits through the
//! shared matcher, ranks them, and materialises only the top results.
//! Ranking order: placement (pinned sections first), then match tier, then
//! the weighted match score plus a bounded usage bonus, then the shorter
//! matched text, then the item key so ties are deterministic.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::config::{self, Config, ConfigError};
use crate::frecency::{self, Frecency};
use crate::model::{Accessory, Action, Effect, Outcome, ResultSet, Section, ToastStyle};
use crate::provider::{Hit, HitSource, Host, Placement, Provider, ProviderError, Sink, Snapshot};
use crate::providers::{apps, calculator, scripts};
use crate::query::{Matcher, Query};
use crate::refresh::Freshness;
use crate::shortcut::Shortcut;

const ASSIGN_HOTKEY: &str = "assign-hotkey";
const REMOVE_HOTKEY: &str = "remove-hotkey";
const LAUNCHER: &str = "launcher";
const FRECENCY_FILE: &str = "frecency.json";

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyBinding {
    pub key: String,
    pub action_id: String,
    pub shortcut: Shortcut,
}

/// Config-derived state that changes at runtime (hotkey assignments).
struct State {
    config: Config,
    hotkeys: HashMap<String, Shortcut>,
}

impl State {
    fn new(config: Config) -> Result<Self, ConfigError> {
        let hotkeys = config.hotkeys()?.into_iter().collect();
        Ok(Self { config, hotkeys })
    }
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
    state: RwLock<State>,
    providers: Vec<Box<dyn Provider>>,
    /// Title of the section each provider's pinned results go in.
    pinned_titles: Vec<Option<String>>,
    frecency: Frecency,
    scratch: Mutex<Scratch>,
    generation: AtomicU64,
    relay: Arc<Relay>,
}

impl Engine {
    /// Load the config at `config_path` (it may not exist) and index every
    /// provider. Usage history lives in `data_dir`.
    pub fn new(config_path: &Path, data_dir: &Path) -> Result<Self, EngineError> {
        let config = Config::load(config_path)?;
        let relay = Arc::new(Relay::default());
        let host: Arc<dyn Host> = Arc::clone(&relay) as Arc<dyn Host>;
        let p = &config.providers;
        let keyword_weight = config.ranking.keyword_weight;
        let providers: Vec<Box<dyn Provider>> = vec![
            Box::new(calculator::CalculatorProvider::new(&p.calculator)),
            Box::new(apps::AppsProvider::new(
                apps::Settings::from_config(&p.apps, keyword_weight),
                p.apps.weight,
                Freshness {
                    debounce: Duration::from_millis(p.apps.watch_debounce_ms),
                    max_age: Duration::from_secs(p.apps.rescan_after_seconds),
                },
                Arc::clone(&host),
            )),
            Box::new(scripts::ScriptsProvider::new(
                scripts::Settings::from_config(&p.scripts, keyword_weight),
                p.scripts.weight,
                Freshness {
                    debounce: Duration::from_millis(p.scripts.watch_debounce_ms),
                    max_age: Duration::from_secs(p.scripts.rescan_after_seconds),
                },
                host,
            )),
        ];
        let pinned_titles = providers
            .iter()
            .map(|p| {
                (p.info().id == calculator::ID).then(|| config.search.calculator_title.clone())
            })
            .collect();
        let r = &config.ranking;
        let frecency = Frecency::open(
            &data_dir.join(FRECENCY_FILE),
            frecency::Params {
                half_life_days: f64::from(r.frecency_half_life_days),
                saturation: f64::from(r.frecency_saturation),
                write_delay: Duration::from_millis(r.frecency_write_delay_ms),
            },
        );
        Ok(Self {
            config_path: config_path.to_owned(),
            state: RwLock::new(State::new(config)?),
            providers,
            pinned_titles,
            frecency,
            scratch: Mutex::default(),
            generation: AtomicU64::new(0),
            relay,
        })
    }

    /// Read the current configuration.
    pub fn with_config<R>(&self, f: impl FnOnce(&Config) -> R) -> R {
        f(&self
            .state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .config)
    }

    pub fn set_listener(&self, listener: Option<Arc<dyn Listener>>) {
        *self.relay.0.write().unwrap_or_else(PoisonError::into_inner) = listener;
    }

    /// Ranked results for `text`. Synchronous and cheap: built for every
    /// keystroke.
    pub fn query(&self, text: &str) -> ResultSet {
        let generation = self.generation.fetch_add(1, AtomicOrdering::Relaxed) + 1;
        let query = Query::new(text);
        if query.is_empty() {
            return ResultSet {
                generation,
                sections: Vec::new(),
            };
        }
        let snapshots: Vec<Arc<dyn Snapshot>> =
            self.providers.iter().map(|p| p.snapshot()).collect();
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        let mut scratch = self.scratch.lock().unwrap_or_else(PoisonError::into_inner);
        let Scratch { matcher, hits } = &mut *scratch;
        hits.clear();
        for (provider, snapshot) in snapshots.iter().enumerate() {
            snapshot.search(
                &query,
                &mut Sink {
                    matcher,
                    hits,
                    provider,
                },
            );
        }
        self.rank(hits, &snapshots, &state.config);
        let sections = self.materialise(hits.drain(..), &snapshots, &state);
        ResultSet {
            generation,
            sections,
        }
    }

    /// Actions for `key`, primary first; empty if the item is unknown.
    pub fn actions(&self, key: &str) -> Vec<Action> {
        let Some((provider, id)) = self.route(key) else {
            return Vec::new();
        };
        let Some(mut actions) = provider.actions(id) else {
            return Vec::new();
        };
        if provider.info().hotkey_action.is_some() {
            let bound = self
                .state
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .hotkeys
                .contains_key(key);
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
        let (provider, id) = self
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

    /// Item hotkeys to register globally.
    pub fn hotkeys(&self) -> Vec<HotkeyBinding> {
        let state = self.state.read().unwrap_or_else(PoisonError::into_inner);
        let mut bindings: Vec<_> = state
            .hotkeys
            .iter()
            .filter_map(|(key, &shortcut)| {
                let action = self.route(key)?.0.info().hotkey_action?;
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
        let (provider, _) = self
            .route(key)
            .ok_or_else(|| EngineError::UnknownItem(key.to_owned()))?;
        if provider.info().hotkey_action.is_none() {
            return Err(EngineError::NoHotkeys {
                key: key.to_owned(),
            });
        }
        let mut state = self.state.write().unwrap_or_else(PoisonError::into_inner);
        if let Some(shortcut) = shortcut {
            if state.config.launcher_shortcut()? == Some(shortcut) {
                return Err(EngineError::ShortcutTaken {
                    key: LAUNCHER.into(),
                });
            }
            if let Some((owner, _)) = state
                .hotkeys
                .iter()
                .find(|(k, s)| **s == shortcut && *k != key)
            {
                return Err(EngineError::ShortcutTaken { key: owner.clone() });
            }
        }
        config::write_hotkey(&self.config_path, key, shortcut)?;
        *state = State::new(Config::load(&self.config_path)?)?;
        Ok(())
    }

    fn route<'k>(&self, key: &'k str) -> Option<(&dyn Provider, &'k str)> {
        let (prefix, id) = key.split_once(':')?;
        let provider = self.providers.iter().find(|p| p.info().id == prefix)?;
        Some((provider.as_ref(), id))
    }

    /// Score every hit, then keep the best `max_results` in order.
    fn rank(&self, hits: &mut Vec<Hit>, snapshots: &[Arc<dyn Snapshot>], config: &Config) {
        let usage = self.frecency.view(unix_now());
        let usage_weight = config.ranking.frecency_weight;
        for hit in hits.iter_mut() {
            let info = self.providers[hit.provider].info();
            let bonus = if info.ephemeral || usage.is_empty() {
                0.0
            } else {
                usage.bonus(hit_key(hit, snapshots))
            };
            hit.rank = hit.matched.score * info.weight + usage_weight * bonus;
        }
        let order = |a: &Hit, b: &Hit| -> Ordering {
            a.placement
                .cmp(&b.placement)
                .then(b.matched.tier.cmp(&a.matched.tier))
                .then(b.rank.total_cmp(&a.rank))
                .then(a.matched.length.cmp(&b.matched.length))
                .then_with(|| hit_key(a, snapshots).cmp(hit_key(b, snapshots)))
        };
        let limit = config.search.max_results;
        if hits.len() > limit && limit > 0 {
            hits.select_nth_unstable_by(limit - 1, order);
            hits.truncate(limit);
        }
        hits.sort_unstable_by(order);
    }

    /// Resolve ranked hits into sections: each provider's pinned results in
    /// their own section, then one section for everything ranked.
    fn materialise(
        &self,
        hits: impl Iterator<Item = Hit>,
        snapshots: &[Arc<dyn Snapshot>],
        state: &State,
    ) -> Vec<Section> {
        let mut sections: Vec<(Option<usize>, Section)> = Vec::new();
        for hit in hits {
            let item = match hit.source {
                HitSource::Lazy(local) => snapshots[hit.provider].resolve(local),
                HitSource::Ready(item) => Some(*item),
            };
            let Some(mut item) = item else { continue };
            if let Some(&shortcut) = state.hotkeys.get(&item.key) {
                item.accessories.push(Accessory::Hotkey { shortcut });
            }
            let id = matches!(hit.placement, Placement::Pinned(_)).then_some(hit.provider);
            if sections.last().is_none_or(|(last, _)| *last != id) {
                let title = match id {
                    Some(provider) => self.pinned_titles[provider].clone().unwrap_or_default(),
                    None => state.config.search.results_title.clone(),
                };
                sections.push((
                    id,
                    Section {
                        title,
                        items: Vec::new(),
                    },
                ));
            }
            if let Some((_, section)) = sections.last_mut() {
                section.items.push(item);
            }
        }
        sections.into_iter().map(|(_, section)| section).collect()
    }
}

fn hit_key<'a>(hit: &'a Hit, snapshots: &'a [Arc<dyn Snapshot>]) -> &'a str {
    match &hit.source {
        HitSource::Lazy(local) => snapshots[hit.provider].key(*local),
        HitSource::Ready(item) => &item.key,
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
