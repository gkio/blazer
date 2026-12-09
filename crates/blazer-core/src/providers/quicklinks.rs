//! Quicklinks: named URL, deep-link or file-path templates opened from the
//! root search. A link's `{argument}` placeholders become the item's inline
//! arguments; activation renders the template with the shared placeholder
//! engine and opens the result, optionally in a chosen app.

use std::sync::Arc;

use chrono::{DateTime, Local};

use crate::config::{QuicklinkConfig, QuicklinksConfig};
use crate::model::{Action, Argument, ArgumentKind, Choice, Effect, Icon, Item, Outcome};
use crate::placeholders::{self, Context, DateFormats, Encoding, Template};
use crate::provider::{Placement, Provider, ProviderError, ProviderInfo, Sink, Snapshot};
use crate::query::{Haystack, Query};
use crate::snippets::{ClipboardHistory, Snippets};
use crate::watch::expand_home;

pub const ID: &str = "quicklinks";
const OPEN: &str = "open";
const COPY: &str = "copy";
const OPEN_TITLE: &str = "Open Quicklink";
const COPY_TITLE: &str = "Copy Link";

struct Link {
    key: String,
    name: String,
    source: String,
    template: Template,
    /// Values are percent-encoded for URLs, inserted as-is for paths.
    encoding: Encoding,
    app: Option<String>,
    icon: Icon,
    arguments: Vec<Argument>,
    fields: [(Haystack, f32); 1],
}

struct Links {
    links: Vec<Link>,
    kind: String,
}

impl Snapshot for Links {
    fn search(&self, query: &Query, sink: &mut Sink<'_>) {
        for (local, link) in (0u32..).zip(&self.links) {
            if let Some(matched) = sink.score(query, &link.fields) {
                sink.push(local, matched, Placement::Ranked);
            }
        }
    }

    fn key(&self, local: u32) -> &str {
        &self.links[local as usize].key
    }

    fn resolve(&self, local: u32) -> Option<Item> {
        let link = self.links.get(local as usize)?;
        Some(Item {
            key: link.key.clone(),
            title: link.name.clone(),
            subtitle: Some(link.source.clone()),
            icon: link.icon.clone(),
            kind: self.kind.clone(),
            accessories: Vec::new(),
            primary_action: OPEN_TITLE.to_owned(),
            arguments: link.arguments.clone(),
        })
    }

    fn has_subtitle(&self, _: u32) -> bool {
        true
    }
}

/// What a link's placeholders may read.
struct LinkContext<'a> {
    clipboard: Option<&'a dyn ClipboardHistory>,
    snippets: &'a Snippets,
    formats: &'a DateFormats,
}

impl Context for LinkContext<'_> {
    fn clipboard(&self, offset: usize) -> Option<String> {
        self.clipboard.and_then(|history| history.text(offset))
    }

    fn selection(&self) -> Option<String> {
        None // the shell passes selected text as an argument instead
    }

    fn now(&self) -> DateTime<Local> {
        Local::now()
    }

    fn snippet(&self, name: &str) -> Option<String> {
        self.snippets
            .library()
            .by_name(name)
            .map(|snippet| snippet.text.clone())
    }

    fn formats(&self) -> &DateFormats {
        self.formats
    }
}

pub struct QuicklinksProvider {
    info: ProviderInfo,
    links: Arc<Links>,
    clipboard: Option<Arc<dyn ClipboardHistory>>,
    snippets: Arc<Snippets>,
    formats: DateFormats,
}

impl QuicklinksProvider {
    pub fn new(
        config: &QuicklinksConfig,
        formats: DateFormats,
        clipboard: Option<Arc<dyn ClipboardHistory>>,
        snippets: Arc<Snippets>,
    ) -> Self {
        let links = config
            .links
            .iter()
            .map(|link| build(link, config))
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
            links: Arc::new(Links {
                links,
                kind: config.kind.clone(),
            }),
            clipboard,
            snippets,
            formats,
        }
    }

    fn link(&self, id: &str) -> Result<&Link, ProviderError> {
        let key = format!("{ID}:{id}");
        self.links
            .links
            .iter()
            .find(|link| link.key == key)
            .ok_or(ProviderError::UnknownItem(key))
    }

    fn render(&self, link: &Link, arguments: &[String]) -> Result<String, ProviderError> {
        let context = LinkContext {
            clipboard: self.clipboard.as_deref(),
            snippets: &self.snippets,
            formats: &self.formats,
        };
        let rendered = link
            .template
            .render(&context, arguments, link.encoding)
            .map_err(|e| ProviderError::Failed(e.to_string()))?;
        Ok(match link.encoding {
            Encoding::Plain => expand_home(&rendered.text).display().to_string(),
            Encoding::Url => rendered.text,
        })
    }
}

impl Provider for QuicklinksProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        Arc::clone(&self.links) as Arc<dyn Snapshot>
    }

    fn actions(&self, id: &str) -> Option<Vec<Action>> {
        self.link(id).ok()?;
        Some(vec![
            Action::new(OPEN, OPEN_TITLE, "arrow.up.forward.square"),
            Action::new(COPY, COPY_TITLE, "doc.on.doc"),
        ])
    }

    fn activate(
        &self,
        id: &str,
        action: &str,
        arguments: &[String],
    ) -> Result<Outcome, ProviderError> {
        let link = self.link(id)?;
        let target = self.render(link, arguments)?;
        match action {
            OPEN => Ok(Outcome::dismiss(vec![Effect::Open {
                target,
                app: link.app.clone(),
            }])),
            COPY => Ok(Outcome::dismiss(vec![Effect::copy_text(target)])),
            other => Err(ProviderError::UnknownAction(other.to_owned())),
        }
    }
}

fn build(config: &QuicklinkConfig, settings: &QuicklinksConfig) -> Link {
    let template = Template::parse(&config.link);
    let arguments = template
        .arguments()
        .iter()
        .enumerate()
        .map(|(i, argument)| item_argument(i, argument, &settings.argument_label))
        .collect();
    Link {
        // Keyed by name, not position: reordering links must not move
        // hotkeys or usage history to another link.
        key: format!("{ID}:{}", config.name),
        name: config.name.clone(),
        source: config.link.clone(),
        encoding: encoding_for(&config.link),
        app: config.open_with.clone(),
        icon: Icon::Symbol {
            name: config.icon.clone().unwrap_or_else(|| settings.icon.clone()),
        },
        arguments,
        fields: [(Haystack::new(&config.name), 1.0)],
        template,
    }
}

/// An unnamed argument is labelled `label` plus its position ("Argument 2").
fn item_argument(index: usize, argument: &placeholders::Argument, label: &str) -> Argument {
    let placeholder = argument
        .name
        .clone()
        .unwrap_or_else(|| format!("{label} {}", index + 1));
    let kind = if argument.options.is_empty() {
        ArgumentKind::Text
    } else {
        ArgumentKind::Dropdown {
            choices: argument
                .options
                .iter()
                .map(|option| Choice {
                    title: option.clone(),
                    value: option.clone(),
                })
                .collect(),
        }
    };
    Argument {
        placeholder,
        required: argument.is_required(),
        kind,
    }
}

/// URLs and deep links (`scheme:...`) get percent-encoded values; file
/// paths (`/...`, `~/...`) take values as typed.
fn encoding_for(link: &str) -> Encoding {
    let is_path = link.starts_with('/') || link.starts_with('~');
    let has_scheme = link.split_once(':').is_some_and(|(scheme, _)| {
        scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    if has_scheme && !is_path {
        Encoding::Url
    } else {
        Encoding::Plain
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_links_are_url_encoded() {
        assert_eq!(
            encoding_for("https://example.com/?q={argument}"),
            Encoding::Url
        );
    }

    #[test]
    fn deep_links_are_url_encoded() {
        assert_eq!(
            encoding_for("things:///add?title={argument}"),
            Encoding::Url
        );
    }

    #[test]
    fn paths_take_values_as_typed() {
        assert_eq!(encoding_for("~/Projects/{argument}"), Encoding::Plain);
    }
}
