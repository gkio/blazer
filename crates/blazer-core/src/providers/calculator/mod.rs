//! Inline calculator: `1+2`, `10% of 200`, `5 km to miles`, `100 usd to
//! eur`, and date and time phrases (see [`dates`]).
//!
//! Uses fend's preview mode, which never mutates state and already discards
//! results unfit for a live preview (unit-only answers, echoes of the input,
//! multi-line output). A deadline interrupts runaway expressions so a
//! keystroke can never stall. Currencies are fend's own units, valued
//! through [`rates::Rates`], which only ever answers from memory.

pub mod dates;
pub mod rates;

use std::cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use fend_core::{ExchangeRateFnV2, ExchangeRateFnV2Options, SpanKind};
use jiff::ZonedDateTime;

use self::dates::Dates;
use self::rates::Rates;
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
    /// `rates`: exchange rates for currency conversion (`None`: none).
    pub fn new(config: &CalculatorConfig, rates: Option<Arc<Rates>>) -> Self {
        Self {
            info: ProviderInfo {
                id: ID,
                weight: config.weight,
                section_title: config.section_title.clone(),
                ephemeral: true,
                hotkey_action: None,
                scope: None,
            },
            snapshot: Arc::new(Calculator::new(config, rates)),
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
    dates: Option<Dates>,
    /// Decimal places of a converted amount.
    decimals: usize,
    /// ISO code bare amounts are converted to (`None`: they aren't).
    default_currency: Option<String>,
    kind: String,
    icon: String,
}

impl Calculator {
    pub fn new(config: &CalculatorConfig, rates: Option<Arc<Rates>>) -> Self {
        let mut aliases: Vec<_> = config
            .aliases
            .iter()
            // An empty word would match everywhere and never advance.
            .filter(|(word, _)| !word.trim().is_empty())
            .map(|(word, op)| (word.to_lowercase(), op.clone()))
            .collect();
        aliases.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        let mut context = fend_core::Context::new();
        let default_currency = Some(config.currency.default.trim().to_uppercase())
            .filter(|code| !code.is_empty() && config.currency.enabled);
        if let Some(rates) = rates.filter(|_| config.currency.enabled) {
            context.set_exchange_rate_handler_v2(Exchange {
                rates,
                default: default_currency.clone(),
            });
        }
        Self {
            context,
            aliases,
            timeout: Duration::from_millis(config.timeout_ms),
            dates: config.dates.enabled.then(|| Dates::new(&config.dates)),
            decimals: config.currency.decimals,
            default_currency,
            kind: config.kind.clone(),
            icon: config.icon.clone(),
        }
    }

    /// The answer for `input`, if it is a calculation or a date or time
    /// phrase.
    pub fn evaluate(&self, input: &str) -> Option<String> {
        self.evaluate_at(input, ZonedDateTime::now)
    }

    /// [`Self::evaluate`] with the clock read from `now`.
    pub fn evaluate_at(&self, input: &str, now: impl FnOnce() -> ZonedDateTime) -> Option<String> {
        if let Some(answer) = self.dates.as_ref().and_then(|d| d.evaluate(input, now)) {
            return Some(answer);
        }
        if !input.chars().any(|c| c.is_ascii_digit()) {
            return None;
        }
        let expression = self.rewrite(input);
        let (mut result, money, foreign) = self.run(&expression);
        if money && !has_operation(&expression) {
            // A bare amount ("10 usd", "$10") is shown in the default
            // currency. Only when written as an amount: currency codes are
            // ordinary words too ("top 10", "cop 26").
            let default = self.default_currency.as_deref()?;
            if !foreign || !reads_as_amount(&expression) {
                return None;
            }
            result = self.run(&format!("{expression} to {default}")).0;
        }
        let answer = if money {
            // An amount of money: cents, not fend's ten significant digits.
            result
                .get_main_result_spans()
                .map(|span| match span.kind() {
                    SpanKind::Number => round(span.string(), self.decimals),
                    _ => span.string().to_owned(),
                })
                .collect()
        } else {
            result.get_main_result().to_owned()
        };
        // fend marks rounded answers "approx."; the answer is what gets copied.
        let answer = answer.trim().trim_start_matches(APPROXIMATE).trim();
        (!answer.is_empty() && answer != input.trim()).then(|| answer.to_owned())
    }

    /// fend's preview of `expression`, whether it valued a currency, and
    /// whether one other than the default.
    fn run(&self, expression: &str) -> (fend_core::FendResult, bool, bool) {
        let deadline = Deadline(Instant::now() + self.timeout);
        MONEY.set(false);
        FOREIGN.set(false);
        let result =
            fend_core::evaluate_preview_with_interrupt(expression, &self.context, &deadline);
        (result, MONEY.get(), FOREIGN.get())
    }

    fn rewrite(&self, input: &str) -> String {
        let mut text = input.to_lowercase();
        for (word, op) in &self.aliases {
            text = replace_word(&text, word, op);
        }
        text
    }
}

thread_local! {
    /// Set while fend evaluates on this thread when it valued a currency,
    /// and when that currency wasn't the default one.
    static MONEY: Cell<bool> = const { Cell::new(false) };
    static FOREIGN: Cell<bool> = const { Cell::new(false) };
}

/// fend's exchange rate hook: units of a currency per euro, from memory.
struct Exchange {
    rates: Arc<Rates>,
    default: Option<String>,
}

impl ExchangeRateFnV2 for Exchange {
    fn relative_to_base_currency(
        &self,
        currency: &str,
        _: &ExchangeRateFnV2Options,
    ) -> Result<f64, Box<dyn std::error::Error + Send + Sync + 'static>> {
        MONEY.set(true);
        if self.default.as_deref() != Some(currency) {
            FOREIGN.set(true);
        }
        self.rates
            .per_euro(currency, rates::now_ms())
            .ok_or_else(|| format!("no exchange rate for {currency} yet").into())
    }
}

/// Whether `expression` starts like an amount: a number or a currency sign
/// (`10 usd`, `$10`), not a word (`top 10`).
fn reads_as_amount(expression: &str) -> bool {
    expression
        .trim_start()
        .starts_with(|c: char| c.is_ascii_digit() || c == '.' || "$€£¥₹₽₴₩".contains(c))
}

/// Whether `expression` converts or computes: an operator or `to`/`in`/`as`.
fn has_operation(expression: &str) -> bool {
    expression.contains(['+', '-', '*', '/', '^', '%', '×', '÷'])
        || expression
            .split_whitespace()
            .any(|word| matches!(word, "to" | "in" | "as"))
}

/// `number` with `decimals` places; unchanged if it isn't a plain number.
fn round(number: &str, decimals: usize) -> String {
    number
        .parse::<f64>()
        .map_or_else(|_| number.to_owned(), |value| format!("{value:.decimals$}"))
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
            icon: Icon::from_spec(&self.icon),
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
            None,
        )
    }

    #[test]
    fn adds() {
        assert_eq!(calc().evaluate("1+2").as_deref(), Some("3"));
    }

    #[test]
    fn an_empty_alias_is_ignored() {
        let config =
            Config::from_overlay(Some("[providers.calculator.aliases]\n\"\" = \"+\""), "test")
                .unwrap();
        assert_eq!(
            Calculator::new(&config.providers.calculator, None)
                .evaluate("1+2")
                .as_deref(),
            Some("3")
        );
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

    fn with_rates() -> Calculator {
        let config = Config::from_overlay(None, "test")
            .unwrap()
            .providers
            .calculator;
        let rates = with_rates_for(&config);
        Calculator::new(&config, Some(rates))
    }

    fn with_rates_for(config: &CalculatorConfig) -> Arc<Rates> {
        let rates = Arc::new(Rates::new(
            &config.currency,
            None,
            Arc::new(|_: &str| {}),
            Box::new(|| {}),
        ));
        let mut body = String::new();
        for (code, rate) in [
            ("USD", "1.25"),
            ("PHP", "60"),
            ("TOP", "2.5"),
            ("COP", "4500"),
            ("JPY", "160"),
            ("GBP", "0.8"),
            ("CHF", "0.9"),
            ("SEK", "11"),
            ("NOK", "11"),
            ("DKK", "7.4"),
        ] {
            body.push_str("<Cube currency='");
            body.push_str(code);
            body.push_str("' rate='");
            body.push_str(rate);
            body.push_str("'/>");
        }
        assert!(rates.fetched(
            rates::Source::CentralBank.url(),
            body.as_bytes(),
            rates::now_ms()
        ));
        rates
    }

    #[test]
    fn conversions_and_sums_of_money_answer_in_cents() {
        let calc = with_rates();
        assert_eq!(
            calc.evaluate("100 usd to eur").as_deref(),
            Some("80.00 EUR")
        );
        assert_eq!(
            calc.evaluate("100 usd + 50 usd").as_deref(),
            Some("150.00 USD")
        );
        assert_eq!(
            calc.evaluate("10 eur in jpy").as_deref(),
            Some("1600.00 JPY")
        );
    }

    #[test]
    fn a_bare_amount_is_shown_in_the_default_currency() {
        let calc = with_rates();
        for text in ["10 usd", "10 USD", "10usd", "$10"] {
            assert_eq!(calc.evaluate(text).as_deref(), Some("8.00 EUR"), "{text}");
        }
        assert_eq!(calc.evaluate("1600 jpy").as_deref(), Some("10.00 EUR"));
    }

    #[test]
    fn currency_code_words_and_amounts_already_in_euros_are_not_converted() {
        let calc = with_rates();
        for text in ["php 8", "top 10", "cop 26", "10 eur", "10 euros", "€10"] {
            assert_eq!(calc.evaluate(text), None, "{text}");
        }
    }

    #[test]
    fn without_a_default_currency_bare_amounts_stay_searches() {
        let mut config = Config::from_overlay(None, "test")
            .unwrap()
            .providers
            .calculator;
        config.currency.default = String::new();
        let rates = with_rates_for(&config);
        assert_eq!(
            Calculator::new(&config, Some(rates)).evaluate("10 usd"),
            None
        );
    }
}
