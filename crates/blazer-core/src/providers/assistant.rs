//! AI Commands: the user's own prompts with titles ("Explain in Russian"),
//! run on the selected text. Each is a root item with its own hotkey; the
//! shell asks the assistant, so running one hands it a `blazer://command`
//! link with the title, prompt and icon. The prompt is never shown.

use std::sync::Arc;

use crate::config::AssistantConfig;
use crate::model::{Action, Effect, Icon, Item, Outcome};
use crate::provider::{Placement, Provider, ProviderError, ProviderInfo, Sink, Snapshot};
use crate::query::{Haystack, Query};
use crate::text::percent_encode;

pub const ID: &str = "assistant";
const RUN: &str = "run";
const RUN_TITLE: &str = "Run AI Command";
/// Commands without an icon of their own.
const DEFAULT_ICON: &str = "bundled:ai-command";

struct Command {
    key: String,
    title: String,
    /// The `blazer://command` link that runs it.
    link: String,
    icon: Icon,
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
            title: command.title.clone(),
            subtitle: None,
            icon: command.icon.clone(),
            kind: self.kind.clone(),
            accessories: Vec::new(),
            primary_action: RUN_TITLE.to_owned(),
            arguments: Vec::new(),
        })
    }

    fn has_subtitle(&self, _: u32) -> bool {
        false
    }
}

pub struct AssistantProvider {
    info: ProviderInfo,
    commands: Arc<Commands>,
}

impl AssistantProvider {
    pub fn new(config: &AssistantConfig) -> Self {
        let commands = config
            .commands
            .iter()
            .map(|command| {
                let icon = command.icon.as_deref().unwrap_or(DEFAULT_ICON);
                Command {
                    key: format!("{ID}:{}", command.title),
                    title: command.title.clone(),
                    link: link(&command.title, &command.prompt, icon, command.replace),
                    icon: Icon::from_spec(icon),
                    fields: [(Haystack::new(&command.title), 1.0)],
                }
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
                commands,
                kind: config.kind.clone(),
            }),
        }
    }

    fn command(&self, id: &str) -> Option<&Command> {
        self.commands.commands.iter().find(|c| c.title == id)
    }
}

impl Provider for AssistantProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        Arc::clone(&self.commands) as Arc<dyn Snapshot>
    }

    fn actions(&self, id: &str) -> Option<Vec<Action>> {
        self.command(id)?;
        Some(vec![Action::new(RUN, RUN_TITLE, "sparkles")])
    }

    fn activate(&self, id: &str, action: &str, _: &[String]) -> Result<Outcome, ProviderError> {
        let command = self
            .command(id)
            .ok_or_else(|| ProviderError::UnknownItem(format!("{ID}:{id}")))?;
        match action {
            RUN => Ok(Outcome::stay(vec![Effect::Open {
                target: command.link.clone(),
                app: None,
            }])),
            other => Err(ProviderError::UnknownAction(other.to_owned())),
        }
    }
}

/// `blazer://command?title=…&prompt=…&icon=…`, plus `&replace=1` for
/// commands whose result replaces the selection.
fn link(title: &str, prompt: &str, icon: &str, replace: bool) -> String {
    let mut link = format!(
        "blazer://command?title={}&prompt={}&icon={}",
        percent_encode(title),
        percent_encode(prompt),
        percent_encode(icon)
    );
    if replace {
        link.push_str("&replace=1");
    }
    link
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::AssistantCommandConfig;

    fn provider() -> AssistantProvider {
        AssistantProvider::new(&AssistantConfig {
            weight: 1.0,
            section_title: "AI Commands".into(),
            kind: "AI Command".into(),
            commands: vec![AssistantCommandConfig {
                title: "Explain in Russian".into(),
                prompt: "Explain this & keep it short: {selection}".into(),
                icon: None,
                replace: false,
            }],
        })
    }

    #[test]
    fn running_a_command_hands_its_link_to_the_shell() {
        let outcome = provider().activate("Explain in Russian", RUN, &[]).unwrap();
        let [Effect::Open { target, .. }] = outcome.effects.as_slice() else {
            panic!("expected one open effect, got {:?}", outcome.effects);
        };
        assert!(!outcome.dismiss, "the launcher shows the answer");
        assert_eq!(
            target,
            "blazer://command?title=Explain%20in%20Russian&prompt=Explain%20this%20%26%20keep%20it%20short%3A%20%7Bselection%7D&icon=bundled%3Aai-command"
        );
    }

    #[test]
    fn commands_are_keyed_by_title_and_flag_replacing() {
        let provider = provider();
        assert_eq!(
            provider.commands.commands[0].key,
            "assistant:Explain in Russian"
        );
        assert!(provider.actions("Missing").is_none());
        assert!(link("Fix", "p", "i", true).ends_with("&replace=1"));
    }
}
