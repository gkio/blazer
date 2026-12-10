//! Built-in commands: show the desktop, and Blazer's own (open the settings
//! file, reload it, quit).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;

use crate::model::{Action, Effect, Icon, Item, Outcome};
use crate::provider::{Placement, Provider, ProviderError, ProviderInfo, Sink, Snapshot};
use crate::query::{Haystack, Query};

pub const ID: &str = "system";
const RUN: &str = "run";
const RUN_TITLE: &str = "Run Command";

/// Written to a settings file that doesn't exist yet when it is opened.
const NEW_CONFIG: &str =
    "# Personal Blazer settings; anything not set here uses the built-in defaults.\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Command {
    /// Move every window aside, or back.
    ShowDesktop,
    /// Open the user's settings file (created if missing).
    OpenConfig,
    /// Re-read the settings file now.
    ReloadConfig,
    Quit,
}

impl Command {
    fn id(self) -> &'static str {
        match self {
            Self::ShowDesktop => "show-desktop",
            Self::OpenConfig => "open-config",
            Self::ReloadConfig => "reload-config",
            Self::Quit => "quit",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandConfig {
    pub command: Command,
    pub title: String,
    /// Other words that find it.
    #[serde(default)]
    pub keywords: String,
    pub icon: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SystemConfig {
    pub weight: f32,
    pub section_title: String,
    pub kind: String,
    pub commands: Vec<CommandConfig>,
}

struct Entry {
    key: String,
    command: Command,
    title: String,
    icon: Icon,
    fields: [(Haystack, f32); 2],
}

struct Commands {
    entries: Vec<Entry>,
    kind: String,
}

impl Snapshot for Commands {
    fn search(&self, query: &Query, sink: &mut Sink<'_>) {
        for (local, entry) in (0u32..).zip(&self.entries) {
            if let Some(matched) = sink.score(query, &entry.fields) {
                sink.push(local, matched, Placement::Ranked);
            }
        }
    }

    fn key(&self, local: u32) -> &str {
        &self.entries[local as usize].key
    }

    fn resolve(&self, local: u32) -> Option<Item> {
        let entry = self.entries.get(local as usize)?;
        Some(Item {
            key: entry.key.clone(),
            title: entry.title.clone(),
            subtitle: None,
            icon: entry.icon.clone(),
            kind: self.kind.clone(),
            accessories: Vec::new(),
            primary_action: RUN_TITLE.to_owned(),
            arguments: Vec::new(),
        })
    }
}

pub struct SystemProvider {
    info: ProviderInfo,
    commands: Arc<Commands>,
    config_path: PathBuf,
}

impl SystemProvider {
    pub fn new(config: &SystemConfig, keyword_weight: f32, config_path: &Path) -> Self {
        let entries = config
            .commands
            .iter()
            .map(|c| Entry {
                key: format!("{ID}:{}", c.command.id()),
                command: c.command,
                title: c.title.clone(),
                icon: Icon::from_spec(&c.icon),
                fields: [
                    (Haystack::new(&c.title), 1.0),
                    (Haystack::keywords(&c.keywords), keyword_weight),
                ],
            })
            .collect();
        Self {
            info: ProviderInfo {
                id: ID,
                weight: config.weight,
                section_title: config.section_title.clone(),
                ephemeral: false,
                hotkey_action: Some(RUN),
                scope: None,
            },
            commands: Arc::new(Commands {
                entries,
                kind: config.kind.clone(),
            }),
            config_path: config_path.to_owned(),
        }
    }

    fn find(&self, id: &str) -> Option<Command> {
        self.commands
            .entries
            .iter()
            .find(|e| e.command.id() == id)
            .map(|e| e.command)
    }
}

/// Create `path` with a short header unless it exists.
fn ensure_exists(path: &Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut file) => file.write_all(NEW_CONFIG.as_bytes()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(e) => Err(e),
    }
}

impl Provider for SystemProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        Arc::clone(&self.commands) as Arc<dyn Snapshot>
    }

    fn actions(&self, id: &str) -> Option<Vec<Action>> {
        self.find(id)?;
        Some(vec![Action::new(RUN, RUN_TITLE, "play")])
    }

    fn activate(&self, id: &str, action: &str, _: &[String]) -> Result<Outcome, ProviderError> {
        if action != RUN {
            return Err(ProviderError::UnknownAction(action.to_owned()));
        }
        let command = self
            .find(id)
            .ok_or_else(|| ProviderError::UnknownItem(format!("{ID}:{id}")))?;
        let effect = match command {
            Command::ShowDesktop => Effect::ShowDesktop,
            Command::OpenConfig => {
                ensure_exists(&self.config_path).map_err(|e| {
                    ProviderError::Failed(format!(
                        "Could not create {}: {e}",
                        self.config_path.display()
                    ))
                })?;
                Effect::Open {
                    target: self.config_path.display().to_string(),
                    app: None,
                }
            }
            Command::ReloadConfig => Effect::ReloadConfig,
            Command::Quit => Effect::Quit,
        };
        Ok(Outcome::dismiss(vec![effect]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_settings_creates_a_missing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("blazer/config.toml");
        ensure_exists(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), NEW_CONFIG);
    }

    #[test]
    fn opening_settings_keeps_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "launcher_shortcut = \"cmd+space\"\n").unwrap();
        ensure_exists(&path).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "launcher_shortcut = \"cmd+space\"\n"
        );
    }
}
