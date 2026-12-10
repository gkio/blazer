//! "Search Snippets": find a snippet by name or keyword and paste or copy it.
//! Typing keywords anywhere is handled by [`crate::snippets::Snippets`].

use std::sync::Arc;

use crate::config::SnippetsConfig;
use crate::model::{Action, Detail, DetailValue, Effect, Icon, Item, Outcome, Preview};
use crate::provider::{Placement, Provider, ProviderError, ProviderInfo, Scope, Sink, Snapshot};
use crate::query::Query;
use crate::snippets::library::Library;
use crate::snippets::{ID, Snippets, to_argument};

const PASTE: &str = "paste";
const COPY: &str = "copy";
const REVEAL: &str = "reveal";
const PASTE_TITLE: &str = "Paste Snippet";

struct View {
    library: Arc<Library>,
    kind: String,
    icon: String,
}

impl Snapshot for View {
    fn search(&self, query: &Query, sink: &mut Sink<'_>) {
        for (local, snippet) in (0u32..).zip(&self.library.snippets) {
            if let Some(matched) = sink.score(query, &snippet.fields) {
                sink.push(local, matched, Placement::Ranked);
            }
        }
    }

    fn browse(&self, sink: &mut Sink<'_>) {
        for local in 0..self.library.snippets.len() {
            sink.list(u32::try_from(local).unwrap_or(u32::MAX));
        }
    }

    fn key(&self, local: u32) -> &str {
        &self.library.snippets[local as usize].key
    }

    fn resolve(&self, local: u32) -> Option<Item> {
        let snippet = self.library.snippets.get(local as usize)?;
        Some(Item {
            key: snippet.key.clone(),
            title: snippet.name.clone(),
            subtitle: snippet.keyword.clone(),
            icon: Icon::from_spec(&self.icon),
            kind: self.kind.clone(),
            accessories: Vec::new(),
            primary_action: PASTE_TITLE.to_owned(),
            arguments: snippet
                .template
                .arguments()
                .iter()
                .enumerate()
                .map(to_argument)
                .collect(),
        })
    }
}

pub struct SnippetsProvider {
    info: ProviderInfo,
    store: Arc<Snippets>,
    kind: String,
    icon: String,
    keyword_label: String,
}

impl SnippetsProvider {
    pub fn new(config: &SnippetsConfig, store: Arc<Snippets>) -> Self {
        Self {
            info: ProviderInfo {
                id: ID,
                weight: config.weight,
                section_title: config.section_title.clone(),
                ephemeral: false,
                hotkey_action: Some(PASTE),
                scope: Some(Scope {
                    title: config.title.clone(),
                    placeholder: config.placeholder.clone(),
                    icon: Icon::from_spec(&config.icon),
                    in_root: config.in_root,
                    layout: config.layout,
                    recents: 0,
                    keep_open: config.keep_open,
                }),
            },
            store,
            kind: config.kind.clone(),
            icon: config.icon.clone(),
            keyword_label: config.keyword_label.clone(),
        }
    }
}

impl Provider for SnippetsProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        self.store.poke();
        Arc::new(View {
            library: self.store.library(),
            kind: self.kind.clone(),
            icon: self.icon.clone(),
        })
    }

    fn actions(&self, id: &str) -> Option<Vec<Action>> {
        self.store.library().get(&format!("{ID}:{id}"))?;
        Some(vec![
            Action::new(PASTE, PASTE_TITLE, "doc.on.clipboard"),
            Action::new(COPY, "Copy Snippet", "doc.on.doc"),
            Action::new(REVEAL, "Show in Finder", "folder"),
        ])
    }

    fn preview(&self, id: &str) -> Option<Preview> {
        let library = self.store.library();
        let (_, snippet) = library.get(&format!("{ID}:{id}"))?;
        let keyword = snippet
            .keyword
            .clone()
            .filter(|_| !self.keyword_label.is_empty())
            .map(|keyword| Detail {
                label: self.keyword_label.clone(),
                value: DetailValue::Text(keyword),
            });
        Some(Preview {
            text: Some(snippet.text.clone()),
            image: None,
            details: keyword.into_iter().collect(),
        })
    }

    fn activate(
        &self,
        id: &str,
        action: &str,
        arguments: &[String],
    ) -> Result<Outcome, ProviderError> {
        let key = format!("{ID}:{id}");
        let failed = |e: crate::snippets::SnippetError| ProviderError::Failed(e.to_string());
        match action {
            PASTE => Ok(Outcome::dismiss(vec![Effect::paste_text(
                self.store.render(&key, arguments).map_err(failed)?,
            )])),
            COPY => Ok(Outcome::dismiss(vec![Effect::copy_text(
                self.store.render(&key, arguments).map_err(failed)?,
            )])),
            REVEAL => {
                let library = self.store.library();
                let (_, snippet) = library
                    .get(&key)
                    .ok_or_else(|| ProviderError::UnknownItem(key.clone()))?;
                Ok(Outcome::dismiss(vec![Effect::Reveal {
                    path: snippet.path.display().to_string(),
                }]))
            }
            other => Err(ProviderError::UnknownAction(other.to_owned())),
        }
    }
}
