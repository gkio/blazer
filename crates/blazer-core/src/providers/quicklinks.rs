//! Quicklinks: named URL, deep-link or file-path templates opened from the
//! root search. A link's `{argument}` placeholders become the item's inline
//! arguments; activation renders the template with the shared placeholder
//! engine and opens the result, optionally in a chosen app.
//!
//! Two providers share one link set:
//! - [`QuicklinksProvider`] lists the links themselves (by name or alias),
//!   with stable keys for hotkeys and usage history.
//! - [`QuickrunProvider`] offers links already filled with typed text:
//!   `gh serde` runs the link aliased `gh` with "serde", and when nothing
//!   else matches, the configured fallback links run with the whole query.
//!   Those items carry the text in their key, so they are ephemeral.

use std::sync::Arc;

use chrono::{DateTime, Local};

use crate::config::{QuicklinkConfig, QuicklinksConfig};
use crate::model::{Action, Argument, ArgumentKind, Choice, Effect, Icon, Item, Outcome};
use crate::placeholders::{self, Context, DateFormats, Encoding, Template};
use crate::provider::{Placement, Provider, ProviderError, ProviderInfo, Sink, Snapshot};
use crate::query::{Haystack, Match, Query, Tier};
use crate::snippets::{ClipboardHistory, Snippets};
use crate::watch::expand_home;

pub const ID: &str = "quicklinks";
/// Links filled with typed text: aliases with a query, and fallbacks.
pub const QUICKRUN_ID: &str = "quickrun";
const OPEN: &str = "open";
const COPY: &str = "copy";
const OPEN_TITLE: &str = "Open Quicklink";
const COPY_TITLE: &str = "Copy Link";
/// What rows of Blazer's own deep links say, as built-in commands do.
const COMMAND_KIND: &str = "Command";

/// Separates the link name from the typed text in a quickrun key.
const TEXT_SEPARATOR: char = '\u{1f}';

struct Link {
    key: String,
    name: String,
    /// Lowercase alias, if any.
    alias: Option<String>,
    source: String,
    template: Template,
    /// Values are percent-encoded for URLs, inserted as-is for paths.
    encoding: Encoding,
    app: Option<String>,
    icon: Icon,
    arguments: Vec<Argument>,
    /// Name, then alias.
    fields: Vec<(Haystack, f32)>,
}

impl Link {
    fn item(&self, key: String, subtitle: String, kind: &str, arguments: Vec<Argument>) -> Item {
        Item {
            key,
            title: self.name.clone(),
            subtitle: Some(subtitle),
            icon: self.icon.clone(),
            kind: kind.to_owned(),
            accessories: Vec::new(),
            primary_action: OPEN_TITLE.to_owned(),
            arguments,
        }
    }
}

/// The configured links and what rendering them may read.
struct LinkSet {
    links: Vec<Link>,
    /// Indexes of the fallback links, in order.
    fallbacks: Vec<usize>,
    kind: String,
    clipboard: Option<Arc<dyn ClipboardHistory>>,
    snippets: Arc<Snippets>,
    formats: DateFormats,
}

impl LinkSet {
    fn new(
        config: &QuicklinksConfig,
        formats: DateFormats,
        clipboard: Option<Arc<dyn ClipboardHistory>>,
        snippets: Arc<Snippets>,
    ) -> Self {
        let links: Vec<Link> = config.links.iter().map(|l| build(l, config)).collect();
        let fallbacks = config
            .fallbacks
            .iter()
            .filter_map(|name| links.iter().position(|l| &l.name == name))
            .collect();
        Self {
            links,
            fallbacks,
            kind: config.kind.clone(),
            clipboard,
            snippets,
            formats,
        }
    }

    fn by_name(&self, name: &str) -> Result<&Link, ProviderError> {
        self.links
            .iter()
            .find(|link| link.name == name)
            .ok_or_else(|| ProviderError::UnknownItem(name.to_owned()))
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

    fn run(
        &self,
        link: &Link,
        action: &str,
        arguments: &[String],
    ) -> Result<Outcome, ProviderError> {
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

fn actions() -> Vec<Action> {
    vec![
        Action::new(OPEN, OPEN_TITLE, "arrow.up.forward.square"),
        Action::new(COPY, COPY_TITLE, "doc.on.doc"),
    ]
}

/// The links themselves, searched by name and alias.
struct Catalog(Arc<LinkSet>);

impl Snapshot for Catalog {
    fn search(&self, query: &Query, sink: &mut Sink<'_>) {
        for (local, link) in (0u32..).zip(&self.0.links) {
            if let Some(matched) = sink.score(query, &link.fields) {
                sink.push(local, matched, Placement::Ranked);
            }
        }
    }

    fn key(&self, local: u32) -> &str {
        &self.0.links[local as usize].key
    }

    fn resolve(&self, local: u32) -> Option<Item> {
        let link = self.0.links.get(local as usize)?;
        // Blazer's own deep links (`blazer://chat`) are commands of the app:
        // the row says so instead of showing the link.
        let (subtitle, kind) = if is_own_command(&link.source) {
            (COMMAND_KIND.to_owned(), COMMAND_KIND)
        } else {
            (link.source.clone(), self.0.kind.as_str())
        };
        Some(link.item(link.key.clone(), subtitle, kind, link.arguments.clone()))
    }

    fn has_subtitle(&self, _: u32) -> bool {
        true
    }
}

/// Links filled with typed text: an alias followed by text, and fallbacks.
struct Quickrun(Arc<LinkSet>);

impl Quickrun {
    fn push(&self, sink: &mut Sink<'_>, link: &Link, text: &str, placement: Placement) {
        let key = format!("{QUICKRUN_ID}:{}{TEXT_SEPARATOR}{text}", link.name);
        let item = link.item(key, text.to_owned(), &self.0.kind, Vec::new());
        let matched = Match {
            tier: Tier::Exact,
            score: 1.0,
            length: 0,
        };
        sink.push_item(item, matched, placement);
    }
}

impl Snapshot for Quickrun {
    fn search(&self, query: &Query, sink: &mut Sink<'_>) {
        let text = query.raw.as_str();
        if let Some((word, rest)) = text.split_once(char::is_whitespace) {
            let rest = rest.trim();
            let word = word.to_lowercase();
            if !rest.is_empty()
                && let Some(link) =
                    self.0.links.iter().find(|l| {
                        l.alias.as_deref() == Some(word.as_str()) && !l.arguments.is_empty()
                    })
            {
                self.push(sink, link, rest, Placement::Pinned(1));
            }
        }
        for &index in &self.0.fallbacks {
            self.push(sink, &self.0.links[index], text, Placement::Fallback);
        }
    }

    fn key(&self, _: u32) -> &'static str {
        "" // every hit is pushed ready-made
    }

    fn resolve(&self, _: u32) -> Option<Item> {
        None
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
    catalog: Arc<Catalog>,
}

pub struct QuickrunProvider {
    info: ProviderInfo,
    quickrun: Arc<Quickrun>,
}

/// Both providers over one link set.
pub fn providers(
    config: &QuicklinksConfig,
    formats: DateFormats,
    clipboard: Option<Arc<dyn ClipboardHistory>>,
    snippets: Arc<Snippets>,
) -> (QuicklinksProvider, QuickrunProvider) {
    let links = Arc::new(LinkSet::new(config, formats, clipboard, snippets));
    let info = |id, ephemeral, hotkey_action| ProviderInfo {
        id,
        weight: config.weight,
        section_title: config.section_title.clone(),
        ephemeral,
        hotkey_action,
        scope: None,
    };
    (
        QuicklinksProvider {
            info: info(ID, false, Some(OPEN)),
            catalog: Arc::new(Catalog(Arc::clone(&links))),
        },
        QuickrunProvider {
            info: info(QUICKRUN_ID, true, None),
            quickrun: Arc::new(Quickrun(links)),
        },
    )
}

impl Provider for QuicklinksProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        Arc::clone(&self.catalog) as Arc<dyn Snapshot>
    }

    fn actions(&self, name: &str) -> Option<Vec<Action>> {
        self.catalog.0.by_name(name).ok()?;
        Some(actions())
    }

    fn activate(
        &self,
        name: &str,
        action: &str,
        arguments: &[String],
    ) -> Result<Outcome, ProviderError> {
        let links = &self.catalog.0;
        links.run(links.by_name(name)?, action, arguments)
    }
}

impl Provider for QuickrunProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        Arc::clone(&self.quickrun) as Arc<dyn Snapshot>
    }

    fn actions(&self, _: &str) -> Option<Vec<Action>> {
        Some(actions())
    }

    /// `id` is `<link name>␟<typed text>`; the text is the first argument.
    fn activate(&self, id: &str, action: &str, _: &[String]) -> Result<Outcome, ProviderError> {
        let (name, text) = id
            .split_once(TEXT_SEPARATOR)
            .ok_or_else(|| ProviderError::UnknownItem(id.to_owned()))?;
        let links = &self.quickrun.0;
        links.run(links.by_name(name)?, action, &[text.to_owned()])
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
    let mut fields = vec![(Haystack::new(&config.name), 1.0)];
    if let Some(alias) = &config.alias {
        fields.push((Haystack::new(alias), 1.0));
    }
    Link {
        // Keyed by name, not position: reordering links must not move
        // hotkeys or usage history to another link.
        key: format!("{ID}:{}", config.name),
        name: config.name.clone(),
        alias: config.alias.as_ref().map(|a| a.to_lowercase()),
        source: config.link.clone(),
        encoding: encoding_for(&config.link),
        app: config.open_with.clone(),
        icon: config.icon.as_deref().map_or_else(
            || Icon::website(&config.link).unwrap_or_else(|| Icon::from_spec(&settings.icon)),
            Icon::from_spec,
        ),
        arguments,
        fields,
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

/// A link to Blazer itself (`blazer://ai`), rather than to a site or app.
fn is_own_command(source: &str) -> bool {
    source.starts_with("blazer://")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_blazer_links_are_own_commands() {
        assert!(is_own_command("blazer://chat"));
        assert!(!is_own_command("https://blazer.dev/chat"));
        assert!(!is_own_command("things:///add?title={argument}"));
    }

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
