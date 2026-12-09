//! Window-management actions as searchable items ("Left Half", "Next
//! Display", user layouts). Activating one asks the shell to arrange the
//! focused window; the geometry lives in [`crate::windows`].

use std::sync::Arc;

use crate::model::{Action, Effect, Icon, Item, Outcome};
use crate::provider::{Placement, Provider, ProviderError, ProviderInfo, Sink, Snapshot};
use crate::query::{Haystack, Query};
use crate::windows::{self, WindowsConfig};

pub const ID: &str = "windows";
const ARRANGE: &str = "arrange";
const ARRANGE_TITLE: &str = "Arrange Window";

struct Entry {
    key: String,
    id: String,
    title: String,
    icon: Icon,
    fields: [(Haystack, f32); 1],
}

struct Catalog {
    entries: Vec<Entry>,
    kind: String,
}

impl Snapshot for Catalog {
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
            primary_action: ARRANGE_TITLE.to_owned(),
            arguments: Vec::new(),
        })
    }
}

pub struct WindowsProvider {
    info: ProviderInfo,
    catalog: Arc<Catalog>,
}

impl WindowsProvider {
    pub fn new(config: &WindowsConfig) -> Self {
        let layouts = config.layouts.iter().enumerate().map(|(i, layout)| {
            let index = u16::try_from(i).unwrap_or(u16::MAX);
            (windows::Action::Layout(index), layout.name.clone())
        });
        let builtins = windows::Action::builtins().map(|action| (action, title(config, action)));
        // Settings were validated when the config loaded.
        let settings = windows::Settings::from_config(config).ok();
        let entries = builtins
            .chain(layouts)
            .map(|(action, title)| (action, action.to_string(), title))
            .filter(|(_, id, _)| !config.hidden.contains(id))
            .map(|(action, id, title)| Entry {
                key: format!("{ID}:{id}"),
                icon: icon(config, settings.as_ref(), action, &id),
                fields: [(Haystack::new(&title), 1.0)],
                id,
                title,
            })
            .collect();
        Self {
            info: ProviderInfo {
                id: ID,
                weight: config.weight,
                section_title: config.section_title.clone(),
                ephemeral: false,
                hotkey_action: Some(ARRANGE),
                scope: None,
            },
            catalog: Arc::new(Catalog {
                entries,
                kind: config.kind.clone(),
            }),
        }
    }

    fn entry(&self, id: &str) -> Option<&Entry> {
        self.catalog.entries.iter().find(|e| e.id == id)
    }
}

/// The configured title of a built-in action; the id if the config lacks one.
fn title(config: &WindowsConfig, action: windows::Action) -> String {
    if let windows::Action::Cell(grid, cell) = action
        && let Some(pattern) = config.grid_titles.get(grid.name())
    {
        return pattern.replace("{n}", &(cell + 1).to_string());
    }
    let id = action.to_string();
    config.titles.get(&id).cloned().unwrap_or(id)
}

impl Provider for WindowsProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        Arc::clone(&self.catalog) as Arc<dyn Snapshot>
    }

    fn actions(&self, id: &str) -> Option<Vec<Action>> {
        self.entry(id)?;
        Some(vec![Action::new(ARRANGE, ARRANGE_TITLE, "macwindow")])
    }

    fn activate(&self, id: &str, action: &str, _: &[String]) -> Result<Outcome, ProviderError> {
        let entry = self
            .entry(id)
            .ok_or_else(|| ProviderError::UnknownItem(format!("{ID}:{id}")))?;
        match action {
            ARRANGE => Ok(Outcome::dismiss(vec![Effect::ArrangeWindow {
                action: entry.id.clone(),
            }])),
            other => Err(ProviderError::UnknownAction(other.to_owned())),
        }
    }
}

/// A diagram of the area the action gives a window; a configured icon for
/// actions whose result depends on the window.
fn icon(
    config: &WindowsConfig,
    settings: Option<&windows::Settings>,
    action: windows::Action,
    id: &str,
) -> Icon {
    if let Some(configured) = config.icons.get(id) {
        return Icon::from_spec(configured);
    }
    settings.and_then(|s| windows::area(action, s)).map_or_else(
        || Icon::from_spec(&config.icon),
        |area| Icon::Layout {
            x: area.x,
            y: area.y,
            width: area.width,
            height: area.height,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::windows::settings::tests::defaults;

    #[test]
    fn grid_titles_number_cells_from_one() {
        let provider = WindowsProvider::new(&defaults());
        assert_eq!(
            provider.entry("ninth-9").map(|e| e.title.as_str()),
            Some("Ninth 9")
        );
    }

    #[test]
    fn every_builtin_has_a_configured_title() {
        let config = defaults();
        let untitled: Vec<String> = windows::Action::builtins()
            .map(|a| a.to_string())
            .filter(|id| {
                !config.titles.contains_key(id)
                    && !config
                        .grid_titles
                        .keys()
                        .any(|g| id.starts_with(g.as_str()))
            })
            .collect();
        assert!(untitled.is_empty(), "{untitled:?}");
    }

    #[test]
    fn hidden_actions_are_not_listed() {
        let mut config = defaults();
        config.hidden = vec!["left-half".into()];
        assert!(WindowsProvider::new(&config).entry("left-half").is_none());
    }

    #[test]
    fn activating_asks_the_shell_to_arrange() {
        let provider = WindowsProvider::new(&defaults());
        let outcome = provider.activate("next-display", ARRANGE, &[]).unwrap();
        assert_eq!(
            outcome.effects,
            [Effect::ArrangeWindow {
                action: "next-display".into()
            }]
        );
    }
}
