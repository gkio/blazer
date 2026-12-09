//! Inline calculator: `1+2`, `10% of 200`, `5 km to miles`.
//!
//! Uses fend's preview mode, which never mutates state and already discards
//! results unfit for a live preview (unit-only answers, echoes of the input,
//! multi-line output). A deadline interrupts runaway expressions so a
//! keystroke can never stall.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::config::CalculatorConfig;
use crate::model::{Action, Effect, Icon, Item, Outcome};
use crate::provider::{Placement, Provider, ProviderError, ProviderInfo, Sink, Snapshot};
use crate::query::{Match, Query, Tier};

pub const ID: &str = "calculator";

const COPY: &str = "copy";
const PASTE: &str = "paste";
const COPY_TITLE: &str = "Copy Answer";
const APPROXIMATE: &str = "approx.";

pub struct CalculatorProvider {
    info: ProviderInfo,
    snapshot: Arc<Calculator>,
}

impl CalculatorProvider {
    pub fn new(config: &CalculatorConfig) -> Self {
        Self {
            info: ProviderInfo {
                id: ID,
                weight: config.weight,
                section_title: config.section_title.clone(),
                ephemeral: true,
                hotkey_action: None,
                scope: None,
            },
            snapshot: Arc::new(Calculator::new(config)),
        }
    }
}

impl Provider for CalculatorProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        Arc::clone(&self.snapshot) as Arc<dyn Snapshot>
    }

    fn actions(&self, _answer: &str) -> Option<Vec<Action>> {
        Some(vec![
            Action::new(COPY, COPY_TITLE, "doc.on.doc"),
            Action::new(PASTE, "Paste Answer", "doc.on.clipboard"),
        ])
    }

    fn activate(
        &self,
        answer: &str,
        action: &str,
        _arguments: &[String],
    ) -> Result<Outcome, ProviderError> {
        let text = answer.to_owned();
        match action {
            COPY => Ok(Outcome::dismiss(vec![Effect::copy_text(text)])),
            PASTE => Ok(Outcome::dismiss(vec![Effect::paste_text(text)])),
            other => Err(ProviderError::UnknownAction(other.to_owned())),
        }
    }
}

/// The stateless evaluator; also the provider's (only) snapshot.
pub struct Calculator {
    context: fend_core::Context,
    /// Word operators, longest first so "multiplied by" wins over "by".
    aliases: Vec<(String, String)>,
    timeout: Duration,
    kind: String,
    icon: String,
}

impl Calculator {
    pub fn new(config: &CalculatorConfig) -> Self {
        let mut aliases: Vec<_> = config
            .aliases
            .iter()
            .map(|(word, op)| (word.to_lowercase(), op.clone()))
            .collect();
        aliases.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        Self {
            context: fend_core::Context::new(),
            aliases,
            timeout: Duration::from_millis(config.timeout_ms),
            kind: config.kind.clone(),
            icon: config.icon.clone(),
        }
    }

    /// The answer for `input`, if it is a calculation.
    pub fn evaluate(&self, input: &str) -> Option<String> {
        if !input.chars().any(|c| c.is_ascii_digit()) {
            return None;
        }
        let expression = self.rewrite(input);
        let deadline = Deadline(Instant::now() + self.timeout);
        let result =
            fend_core::evaluate_preview_with_interrupt(&expression, &self.context, &deadline);
        // fend marks rounded answers "approx."; the answer is what gets copied.
        let answer = result
            .get_main_result()
            .trim()
            .trim_start_matches(APPROXIMATE)
            .trim();
        (!answer.is_empty() && answer != input.trim()).then(|| answer.to_owned())
    }

    fn rewrite(&self, input: &str) -> String {
        let mut text = input.to_lowercase();
        for (word, op) in &self.aliases {
            text = replace_word(&text, word, op);
        }
        text
    }
}

impl Snapshot for Calculator {
    fn search(&self, query: &Query, sink: &mut Sink<'_>) {
        let Some(answer) = self.evaluate(&query.raw) else {
            return;
        };
        let item = Item {
            key: format!("{ID}:{answer}"),
            title: answer,
            subtitle: Some(query.raw.clone()),
            icon: Icon::Symbol {
                name: self.icon.clone(),
            },
            kind: self.kind.clone(),
            accessories: Vec::new(),
            primary_action: COPY_TITLE.to_owned(),
            arguments: Vec::new(),
        };
        sink.push_item(
            item,
            Match {
                tier: Tier::Exact,
                score: 1.0,
                length: 0,
            },
            Placement::Pinned(0),
        );
    }

    fn key(&self, _local: u32) -> &str {
        ID
    }

    fn resolve(&self, _local: u32) -> Option<Item> {
        None
    }
}

struct Deadline(Instant);

impl fend_core::Interrupt for Deadline {
    fn should_interrupt(&self) -> bool {
        Instant::now() >= self.0
    }
}

/// Replace whole-word occurrences of `word` (so "plus" leaves "surplus").
fn replace_word(text: &str, word: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(word) {
        let before = rest[..at].chars().next_back();
        let after = rest[at + word.len()..].chars().next();
        let bounded =
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric);
        out.push_str(&rest[..at]);
        out.push_str(if bounded { replacement } else { word });
        rest = &rest[at + word.len()..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn calc() -> Calculator {
        Calculator::new(
            &Config::from_overlay(None, "test")
                .unwrap()
                .providers
                .calculator,
        )
    }

    #[test]
    fn adds() {
        assert_eq!(calc().evaluate("1+2").as_deref(), Some("3"));
    }

    #[test]
    fn rewrites_word_operators() {
        assert_eq!(calc().evaluate("1 plus 2").as_deref(), Some("3"));
    }

    #[test]
    fn rewrites_multi_word_operators() {
        assert_eq!(calc().evaluate("10 divided by 4").as_deref(), Some("2.5"));
    }

    #[test]
    fn computes_percentages() {
        assert_eq!(calc().evaluate("10% of 200").as_deref(), Some("20"));
    }

    #[test]
    fn converts_units() {
        assert!(
            calc()
                .evaluate("5 km to miles")
                .is_some_and(|a| a.starts_with("3.1") && a.ends_with("miles"))
        );
    }

    #[test]
    fn ignores_words_without_digits() {
        assert_eq!(
            (calc().evaluate("ar"), calc().evaluate("cal")),
            (None, None)
        );
    }

    #[test]
    fn ignores_plain_numbers() {
        assert_eq!(calc().evaluate("42"), None);
    }

    #[test]
    fn ignores_app_names_with_digits() {
        assert_eq!(calc().evaluate("1password"), None);
    }

    #[test]
    fn replace_word_respects_boundaries() {
        assert_eq!(replace_word("surplus plus 1", "plus", "+"), "surplus + 1");
    }
}
