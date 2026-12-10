//! The `Engine` object exported to Swift: a thin adapter over
//! [`blazer_core::Engine`]. The exported signatures are the contract with the
//! shell; behaviour lives in the core.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::convert;
use crate::results::ResultSet;
use crate::types::{Action, EngineError, HotkeyBinding, Outcome, Preview, Settings, Shortcut};

/// Callbacks from the engine to the shell. Called on a background thread.
#[uniffi::export(with_foreign)]
pub trait EngineListener: Send + Sync {
    /// Indexed data changed (apps installed, scripts edited): re-run the query.
    fn invalidated(&self);
    /// Result of work that finished after `activate` returned.
    fn outcome(&self, outcome: Outcome);
    /// The user's config file changed and was applied: re-read settings and
    /// hotkeys.
    fn config_changed(&self);
    /// Download `url` (GET) and pass a 200 response's body to
    /// `Engine::fetched`; drop anything else. The engine never touches the
    /// network itself.
    fn fetch(&self, url: String);
}

/// Adapts the shell's listener to the core's.
struct Forward(Arc<dyn EngineListener>);

impl blazer_core::Listener for Forward {
    fn invalidated(&self) {
        self.0.invalidated();
    }

    fn outcome(&self, outcome: blazer_core::model::Outcome) {
        self.0.outcome(outcome.into());
    }

    fn config_changed(&self) {
        self.0.config_changed();
    }

    fn fetch(&self, url: String) {
        self.0.fetch(url);
    }
}

#[derive(uniffi::Object)]
pub struct Engine(pub(crate) Arc<blazer_core::Engine>);

#[uniffi::export]
impl Engine {
    /// `config_path`: the user's TOML (may not exist). `data_dir`: where usage
    /// history and caches live.
    #[uniffi::constructor]
    pub fn new(config_path: String, data_dir: String) -> Result<Arc<Self>, EngineError> {
        let engine = Arc::new(blazer_core::Engine::new(
            Path::new(&config_path),
            Path::new(&data_dir),
        )?);
        let debounce = engine.with_config(|c| c.behavior.config_reload_debounce_ms);
        // Live reload is a convenience: without it the launcher still works and
        // "Reload Configuration" still applies edits.
        if let Err(e) = engine.watch_config(Duration::from_millis(debounce)) {
            log::warn!("config edits will need a manual reload: {e}");
        }
        Ok(Arc::new(Self(engine)))
    }

    /// Re-read the user's config now; returns whether it changed. On error the
    /// current configuration stays in effect.
    pub fn reload(&self) -> Result<bool, EngineError> {
        Ok(self.0.reload()?)
    }

    pub fn settings(&self) -> Result<Settings, EngineError> {
        self.0.with_config(convert::settings)
    }

    /// The body of a `EngineListener::fetch` download of `url`. Returns
    /// whether it was used; a body that isn't what was asked for is ignored.
    pub fn fetched(&self, url: String, body: Vec<u8>) -> bool {
        self.0.fetched(&url, &body)
    }

    /// Results for `text`, synchronously. Cheap enough for every keystroke.
    pub fn query(&self, text: String) -> Arc<ResultSet> {
        Arc::new(self.0.query(&text).into())
    }

    /// Results inside a provider's scope (from `Effect::EnterScope`); an
    /// empty `text` lists everything in the provider's order.
    pub fn query_scope(&self, scope: String, text: String) -> Arc<ResultSet> {
        Arc::new(self.0.query_scope(&scope, &text).into())
    }

    /// What the preview pane shows for `key`; `None`: show the row itself.
    /// Reads the item's data (a long clip's file), so call it off the main
    /// thread for large text.
    pub fn preview(&self, key: String) -> Option<Preview> {
        self.0.preview(&key).map(Into::into)
    }

    /// Actions for an item, primary first.
    pub fn actions(&self, key: String) -> Vec<Action> {
        self.0.actions(&key).into_iter().map(Into::into).collect()
    }

    /// Run `action_id` on the item `key` and record the visit.
    pub fn activate(
        &self,
        key: String,
        action_id: String,
        arguments: Vec<String>,
    ) -> Result<Outcome, EngineError> {
        Ok(self.0.activate(&key, &action_id, &arguments)?.into())
    }

    /// Item hotkeys to register globally.
    pub fn hotkeys(&self) -> Vec<HotkeyBinding> {
        self.0.hotkeys().into_iter().map(Into::into).collect()
    }

    /// Bind (or with `None`, unbind) a hotkey to an item, persisting it.
    pub fn set_hotkey(&self, key: String, shortcut: Option<Shortcut>) -> Result<(), EngineError> {
        let shortcut = shortcut.map(TryInto::try_into).transpose()?;
        Ok(self.0.set_hotkey(&key, shortcut)?)
    }

    pub fn set_listener(&self, listener: Option<Arc<dyn EngineListener>>) {
        self.0
            .set_listener(listener.map(|l| Arc::new(Forward(l)) as Arc<dyn blazer_core::Listener>));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unwatchable_config_location_still_starts() {
        let data = tempfile::tempdir().unwrap();
        let engine = Engine::new(
            "/nonexistent/blazer/config.toml".into(),
            data.path().display().to_string(),
        );
        assert!(engine.is_ok());
    }
}
