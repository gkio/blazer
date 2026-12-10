//! Root commands that enter another provider's scope ("Clipboard History",
//! "Search Emoji"). Built from the scopes the other providers declare.

use std::sync::Arc;

use crate::config::CommandsConfig;
use crate::model::{Action, Effect, Item, Outcome};
use crate::provider::{Placement, Provider, ProviderError, ProviderInfo, Scope, Sink, Snapshot};
use crate::query::{Haystack, Query};

pub const ID: &str = "commands";
const OPEN: &str = "open";
const OPEN_TITLE: &str = "Open Command";

struct Command {
    key: String,
    provider: &'static str,
    scope: Scope,
    fields: [(Haystack, f32); 1],
}

struct Commands {
    commands: Vec<Command>,
    kind: String,
}

impl Snapshot for Commands {
    fn search(&self, query: &Query, sink: &mut Sink<'_>) {
        for (local, command) in (0u32..).zip(&self.commands) {
            if let Some(matched) = sink.score(query, &command.fields) {
                sink.push(local, matched, Placement::Ranked);
            }
        }
    }

    fn key(&self, local: u32) -> &str {
        &self.commands[local as usize].key
    }

    fn resolve(&self, local: u32) -> Option<Item> {
        let command = self.commands.get(local as usize)?;
        Some(Item {
            key: command.key.clone(),
            title: command.scope.title.clone(),
            subtitle: None,
            icon: command.scope.icon.clone(),
            kind: self.kind.clone(),
            accessories: Vec::new(),
            primary_action: OPEN_TITLE.to_owned(),
            arguments: Vec::new(),
        })
    }
}

pub struct CommandsProvider {
    info: ProviderInfo,
    commands: Arc<Commands>,
}

impl CommandsProvider {
    /// `scopes`: (provider id, scope) for every provider that has one.
    pub fn new(config: &CommandsConfig, scopes: Vec<(&'static str, Scope)>) -> Self {
        let commands = scopes
            .into_iter()
            .map(|(provider, scope)| Command {
                key: format!("{ID}:{provider}"),
                provider,
                fields: [(Haystack::new(&scope.title), 1.0)],
                scope,
            })
            .collect();
        Self {
            info: ProviderInfo {
                id: ID,
                weight: config.weight,
                section_title: config.section_title.clone(),
                ephemeral: false,
                hotkey_action: Some(OPEN),
                scope: None,
            },
            commands: Arc::new(Commands {
                commands,
                kind: config.kind.clone(),
            }),
        }
    }

    fn command(&self, id: &str) -> Option<&Command> {
        self.commands.commands.iter().find(|c| c.provider == id)
    }
}

impl Provider for CommandsProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        Arc::clone(&self.commands) as Arc<dyn Snapshot>
    }

    fn actions(&self, id: &str) -> Option<Vec<Action>> {
        self.command(id)?;
        Some(vec![Action::new(OPEN, OPEN_TITLE, "arrow.right.circle")])
    }

    fn activate(&self, id: &str, action: &str, _: &[String]) -> Result<Outcome, ProviderError> {
        let command = self
            .command(id)
            .ok_or_else(|| ProviderError::UnknownItem(format!("{ID}:{id}")))?;
        match action {
            OPEN => Ok(Outcome::stay(vec![Effect::EnterScope {
                scope: command.provider.to_owned(),
                title: command.scope.title.clone(),
                placeholder: command.scope.placeholder.clone(),
                layout: command.scope.layout,
                keep_open: command.scope.keep_open,
            }])),
            other => Err(ProviderError::UnknownAction(other.to_owned())),
        }
    }
}
