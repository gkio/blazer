//! "Open URL": when the query is a URL, offer to open it, above everything.
//!
//! A query is a URL when it has no spaces and either has a scheme
//! (`https://…`, `myapp://…`, or a configured opaque scheme such as
//! `mailto:`), or names a host followed by an optional port and path: a
//! domain whose last label is a real top-level domain (IANA's list),
//! `localhost`, or an IPv4 address. Bare hosts get a scheme added.

use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

use crate::config::UrlConfig;
use crate::model::{Action, Effect, Icon, Item, Outcome};
use crate::provider::{Placement, Provider, ProviderError, ProviderInfo, Sink, Snapshot};
use crate::query::{Match, Query, Tier};

pub const ID: &str = "url";
const OPEN: &str = "open";
const COPY: &str = "copy";
const OPEN_TITLE: &str = "Open URL";
const COPY_TITLE: &str = "Copy URL";

/// IANA's root zone list, one upper-case TLD per line, `#` comments.
const TLDS: &str = include_str!("../../../../data/tlds.txt");

fn tlds() -> &'static HashSet<String> {
    static SET: OnceLock<HashSet<String>> = OnceLock::new();
    SET.get_or_init(|| {
        TLDS.lines()
            .filter(|line| !line.starts_with('#') && !line.is_empty())
            .map(str::to_ascii_lowercase)
            .collect()
    })
}

/// How detection behaves, from `[providers.url]`.
#[derive(Debug, Clone)]
pub struct Rules {
    /// Scheme added to a bare domain.
    pub default_scheme: String,
    /// Scheme added to `localhost` and IP addresses.
    pub local_scheme: String,
    /// Schemes written without `//` (`mailto:`, `tel:`).
    pub opaque_schemes: Vec<String>,
}

impl Rules {
    pub fn from_config(config: &UrlConfig) -> Self {
        Self {
            default_scheme: config.default_scheme.clone(),
            local_scheme: config.local_scheme.clone(),
            opaque_schemes: config
                .opaque_schemes
                .iter()
                .map(|s| s.to_ascii_lowercase())
                .collect(),
        }
    }

    /// The URL to open for `text`, or `None` if it isn't URL-shaped.
    pub fn detect(&self, text: &str) -> Option<String> {
        let text = text.trim();
        if text.is_empty() || text.contains(char::is_whitespace) {
            return None;
        }
        if let Some((scheme, rest)) = text.split_once(':') {
            if is_scheme(scheme) {
                let opaque = self
                    .opaque_schemes
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(scheme));
                if (rest.starts_with("//") && rest.len() > 2) || (opaque && !rest.is_empty()) {
                    return Some(text.to_owned());
                }
            }
        }
        // Host and port come before any path, query or fragment.
        let authority = text.find(['/', '?', '#']).map_or(text, |i| &text[..i]);
        let (host, port) = authority
            .rsplit_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        if port.is_some_and(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit())) {
            return None;
        }
        let scheme = if host.eq_ignore_ascii_case("localhost") || is_ipv4(host) {
            &self.local_scheme
        } else if is_domain(host) {
            &self.default_scheme
        } else {
            return None;
        };
        Some(format!("{scheme}://{text}"))
    }
}

/// Shorter "schemes" are drive letters (`C:`), not URLs (as in vicinae's
/// root search).
const MIN_SCHEME_LENGTH: usize = 2;

fn is_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    scheme.len() >= MIN_SCHEME_LENGTH
        && chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

fn is_ipv4(host: &str) -> bool {
    let parts: Vec<&str> = host.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u8>().is_ok())
}

/// Two or more DNS labels, the last one a real top-level domain.
fn is_domain(host: &str) -> bool {
    let labels: Vec<&str> = host.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && labels
            .last()
            .is_some_and(|tld| tlds().contains(&tld.to_ascii_lowercase()))
}

struct Detector {
    rules: Rules,
    kind: String,
    icon: String,
}

impl Snapshot for Detector {
    fn search(&self, query: &Query, sink: &mut Sink<'_>) {
        let Some(url) = self.rules.detect(&query.raw) else {
            return;
        };
        let item = Item {
            key: format!("{ID}:{url}"),
            title: url,
            subtitle: None,
            icon: Icon::Symbol {
                name: self.icon.clone(),
            },
            kind: self.kind.clone(),
            accessories: Vec::new(),
            primary_action: OPEN_TITLE.to_owned(),
            arguments: Vec::new(),
        };
        let matched = Match {
            tier: Tier::Exact,
            score: 1.0,
            length: 0,
        };
        sink.push_item(item, matched, Placement::Pinned(0));
    }

    fn key(&self, _: u32) -> &'static str {
        "" // every hit is pushed ready-made
    }

    fn resolve(&self, _: u32) -> Option<Item> {
        None
    }
}

pub struct UrlProvider {
    info: ProviderInfo,
    detector: Arc<Detector>,
}

impl UrlProvider {
    pub fn new(config: &UrlConfig) -> Self {
        Self {
            info: ProviderInfo {
                id: ID,
                weight: 1.0,
                section_title: config.section_title.clone(),
                ephemeral: true,
                hotkey_action: None,
                scope: None,
            },
            detector: Arc::new(Detector {
                rules: Rules::from_config(config),
                kind: config.kind.clone(),
                icon: config.icon.clone(),
            }),
        }
    }
}

impl Provider for UrlProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        Arc::clone(&self.detector) as Arc<dyn Snapshot>
    }

    fn actions(&self, _: &str) -> Option<Vec<Action>> {
        Some(vec![
            Action::new(OPEN, OPEN_TITLE, "safari"),
            Action::new(COPY, COPY_TITLE, "doc.on.doc"),
        ])
    }

    /// `url` is the item key without its prefix: the URL itself.
    fn activate(&self, url: &str, action: &str, _: &[String]) -> Result<Outcome, ProviderError> {
        match action {
            OPEN => Ok(Outcome::dismiss(vec![Effect::Open {
                target: url.to_owned(),
                app: None,
            }])),
            COPY => Ok(Outcome::dismiss(vec![Effect::copy_text(url)])),
            other => Err(ProviderError::UnknownAction(other.to_owned())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Rules {
        Rules {
            default_scheme: "https".into(),
            local_scheme: "http".into(),
            opaque_schemes: vec!["mailto".into(), "tel".into()],
        }
    }

    #[test]
    fn detects_urls() {
        let cases = [
            ("github.com", Some("https://github.com")),
            ("docs.rs/serde", Some("https://docs.rs/serde")),
            ("Example.COM/a?b=c#d", Some("https://Example.COM/a?b=c#d")),
            ("sub.domain.co.uk", Some("https://sub.domain.co.uk")),
            ("localhost:3000/api", Some("http://localhost:3000/api")),
            ("192.168.1.10:8080", Some("http://192.168.1.10:8080")),
            ("https://example.com/x", Some("https://example.com/x")),
            ("myapp://open?id=1", Some("myapp://open?id=1")),
            ("mailto:me@example.com", Some("mailto:me@example.com")),
            ("hello world", None),
            ("safari", None),
            ("1+2", None),
            ("foo.notarealtld", None),
            ("-bad.com", None),
            ("999.1.1.1", None),
            ("example.com:", None),
            ("example.com:80x", None),
            ("https://", None),
            ("C:/Users", None),
            ("", None),
        ];
        for (text, expected) in cases {
            assert_eq!(rules().detect(text).as_deref(), expected, "{text:?}");
        }
    }
}
