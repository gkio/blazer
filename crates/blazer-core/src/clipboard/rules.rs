//! Which copies are recorded, and which of their types are kept.
//!
//! Capture is two-phase so the shell never reads data that is thrown away:
//! [`Rules::plan`] decides from the type names alone (no data read), then
//! [`Rules::accept`] applies the rules that need the bytes.

use std::collections::HashSet;

use regex::RegexSet;

use crate::config::ClipboardConfig;

use super::{Capture, Data, Offer};

#[derive(Debug, thiserror::Error)]
#[error("invalid clipboard ignore pattern: {0}")]
pub struct PatternError(#[from] regex::Error);

#[derive(Debug)]
pub struct Rules {
    captured: HashSet<String>,
    ignored_types: HashSet<String>,
    ignored_apps: HashSet<String>,
    dropped: HashSet<String>,
    dropped_prefixes: Vec<String>,
    patterns: RegexSet,
    marker: String,
    plain_text: String,
    file_url: String,
    image_types: Vec<String>,
    max_item_bytes: usize,
    max_representation_bytes: usize,
}

/// An accepted copy: its representations, flattened across pasteboard items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    pub data: Vec<Data>,
    pub source_app: Option<String>,
    pub source_name: Option<String>,
}

impl Rules {
    pub fn new(config: &ClipboardConfig) -> Result<Self, PatternError> {
        let set = |v: &[String]| v.iter().cloned().collect::<HashSet<_>>();
        Ok(Self {
            captured: set(&config.captured_types),
            ignored_types: set(&config.ignored_types),
            ignored_apps: set(&config.ignored_apps),
            dropped: set(&config.dropped_types),
            dropped_prefixes: config.dropped_type_prefixes.clone(),
            patterns: RegexSet::new(&config.ignored_patterns)?,
            marker: config.marker_type.clone(),
            plain_text: config.plain_text_type.clone(),
            file_url: config.file_url_type.clone(),
            image_types: config.image_types.clone(),
            max_item_bytes: config.max_item_bytes,
            max_representation_bytes: config.max_representation_bytes,
        })
    }

    /// The types to read for each pasteboard item, or `None` to ignore the
    /// copy. Uses only type names and the source app.
    pub fn plan(&self, offer: &Offer) -> Option<Vec<Vec<String>>> {
        let all = || offer.items.iter().flatten().map(String::as_str);
        if !self.wants(offer.source_app.as_deref(), all()) {
            return None;
        }
        Some(
            offer
                .items
                .iter()
                .map(|types| types.iter().filter(|t| self.keeps(t)).cloned().collect())
                .collect(),
        )
    }

    /// The copy to store, or `None` if it must not be recorded.
    pub fn accept(&self, capture: Capture) -> Option<Accepted> {
        let types = capture.items.iter().flatten().map(|d| d.uti.as_str());
        if !self.wants(capture.source_app.as_deref(), types) {
            return None;
        }
        let data: Vec<Data> = capture
            .items
            .into_iter()
            .flatten()
            .filter(|d| self.keeps(&d.uti) && d.len() <= self.max_representation_bytes as u64)
            .collect();
        let total: u64 = data.iter().map(Data::len).sum();
        if total > self.max_item_bytes as u64
            || !data.iter().any(|d| self.captured.contains(&d.uti))
        {
            return None;
        }
        let plain = data
            .iter()
            .find(|d| d.uti == self.plain_text)
            .and_then(Data::inline)
            .and_then(|bytes| std::str::from_utf8(bytes).ok());
        let has_other = data
            .iter()
            .any(|d| d.uti == self.file_url || self.image_types.contains(&d.uti));
        if let Some(text) = plain
            && ((text.trim().is_empty() && !has_other) || self.patterns.is_match(text))
        {
            return None;
        }
        Some(Accepted {
            data,
            source_app: capture.source_app,
            source_name: capture.source_name,
        })
    }

    fn wants<'a>(
        &self,
        app: Option<&str>,
        mut types: impl Iterator<Item = &'a str> + Clone,
    ) -> bool {
        let ignored_app = app.is_some_and(|a| self.ignored_apps.contains(a));
        let ignored_type = types
            .clone()
            .any(|t| t == self.marker || self.ignored_types.contains(t));
        !ignored_app && !ignored_type && types.any(|t| self.captured.contains(t))
    }

    fn keeps(&self, uti: &str) -> bool {
        !self.dropped.contains(uti) && !self.dropped_prefixes.iter().any(|p| uti.starts_with(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn config() -> ClipboardConfig {
        Config::from_overlay(None, "test")
            .unwrap()
            .providers
            .clipboard
    }

    fn rules() -> Rules {
        Rules::new(&config()).unwrap()
    }

    fn offer(types: &[&str]) -> Offer {
        Offer {
            change_count: 1,
            source_app: None,
            items: vec![types.iter().map(|&t| t.to_owned()).collect()],
        }
    }

    fn capture(data: &[(&str, &str)]) -> Capture {
        Capture {
            change_count: 1,
            source_app: None,
            source_name: None,
            items: vec![
                data.iter()
                    .map(|&(uti, text)| Data::bytes(uti, text.as_bytes()))
                    .collect(),
            ],
        }
    }

    const TEXT: &str = "public.utf8-plain-text";

    #[test]
    fn plain_text_is_planned() {
        assert_eq!(
            rules().plan(&offer(&[TEXT])),
            Some(vec![vec![TEXT.to_owned()]])
        );
    }

    #[test]
    fn concealed_copies_are_ignored() {
        assert_eq!(
            rules().plan(&offer(&[TEXT, "org.nspasteboard.ConcealedType"])),
            None
        );
    }

    #[test]
    fn transient_copies_are_ignored() {
        assert_eq!(
            rules().plan(&offer(&[TEXT, "org.nspasteboard.TransientType"])),
            None
        );
    }

    #[test]
    fn blazer_marker_is_ignored() {
        assert_eq!(rules().plan(&offer(&[TEXT, "dev.blazer.clipboard"])), None);
    }

    #[test]
    fn copies_without_a_captured_type_are_ignored() {
        assert_eq!(rules().plan(&offer(&["com.example.private"])), None);
    }

    #[test]
    fn ignored_apps_are_ignored() {
        let mut c = config();
        c.ignored_apps = vec!["com.example.vault".into()];
        let mut o = offer(&[TEXT]);
        o.source_app = Some("com.example.vault".into());
        assert_eq!(Rules::new(&c).unwrap().plan(&o), None);
    }

    #[test]
    fn dropped_types_are_not_read() {
        let planned = rules().plan(&offer(&[TEXT, "com.apple.webarchive", "dyn.ah62d4rv4gu8y"]));
        assert_eq!(planned, Some(vec![vec![TEXT.to_owned()]]));
    }

    #[test]
    fn accept_rechecks_ignored_types() {
        assert_eq!(
            rules().accept(capture(&[
                (TEXT, "secret"),
                ("org.nspasteboard.ConcealedType", "")
            ])),
            None
        );
    }

    #[test]
    fn whitespace_only_text_is_ignored() {
        assert_eq!(rules().accept(capture(&[(TEXT, " \n\t ")])), None);
    }

    #[test]
    fn matching_patterns_are_ignored() {
        let mut c = config();
        c.ignored_patterns = vec![r"^\d{16}$".into()];
        let rules = Rules::new(&c).unwrap();
        assert_eq!(rules.accept(capture(&[(TEXT, "4111111111111111")])), None);
    }

    #[test]
    fn invalid_patterns_are_rejected() {
        let mut c = config();
        c.ignored_patterns = vec!["(".into()];
        assert!(Rules::new(&c).is_err());
    }

    #[test]
    fn oversized_representations_are_dropped() {
        let mut c = config();
        c.max_representation_bytes = 4;
        let accepted = Rules::new(&c)
            .unwrap()
            .accept(capture(&[
                (TEXT, "tiny"),
                ("public.html", "<b>much longer</b>"),
            ]))
            .unwrap();
        assert_eq!(accepted.data.len(), 1);
    }

    #[test]
    fn oversized_copies_are_ignored() {
        let mut c = config();
        c.max_item_bytes = 3;
        assert_eq!(
            Rules::new(&c).unwrap().accept(capture(&[(TEXT, "four")])),
            None
        );
    }

    #[test]
    fn items_are_flattened() {
        let mut two = capture(&[(TEXT, "a")]);
        two.items
            .push(vec![Data::bytes("public.html", b"<p>a</p>".as_slice())]);
        assert_eq!(rules().accept(two).unwrap().data.len(), 2);
    }
}
