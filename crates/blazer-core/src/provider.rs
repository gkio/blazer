//! The contract every source of results implements: built-ins (apps,
//! calculator, script commands) and, later, out-of-process plugins.
//!
//! A query takes one [`Snapshot`] per provider, so the ids a provider pushes
//! stay valid until the engine resolves the winners, even if the provider's
//! index is rebuilt in the meantime. Providers push cheap hits; only the top
//! results are materialised into [`Item`]s.

use std::sync::Arc;

use crate::model::{Action, Item, Outcome};
use crate::query::{Haystack, Match, Matcher, Query};

/// Static facts about a provider.
#[derive(Debug, Clone)]
pub struct ProviderInfo {
    /// Prefix of every item key: `<id>:<local id>`.
    pub id: &'static str,
    /// Multiplies match scores; from the provider's config.
    pub weight: f32,
    /// Items are transient (calculator answers): no usage history.
    pub ephemeral: bool,
    /// Action a global hotkey runs, if the provider's items can have one.
    pub hotkey_action: Option<&'static str>,
}

/// Where a hit is placed, before any score comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Placement {
    /// Shown in its own section above the results, in this order.
    Pinned(u8),
    Ranked,
}

/// A consistent view of a provider's data for one query.
pub trait Snapshot: Send + Sync {
    /// Push every match for `query` into `sink`. Hot path: no I/O, no
    /// allocation per candidate.
    fn search(&self, query: &Query, sink: &mut Sink<'_>);

    /// Stable key of a hit pushed with [`Sink::push`].
    fn key(&self, local: u32) -> &str;

    /// Materialise a hit pushed with [`Sink::push`].
    fn resolve(&self, local: u32) -> Option<Item>;
}

pub trait Provider: Send + Sync {
    fn info(&self) -> &ProviderInfo;

    fn snapshot(&self) -> Arc<dyn Snapshot>;

    /// Actions for the item with local id `id` (the key without the prefix),
    /// primary first; `None` if the item is unknown.
    fn actions(&self, id: &str) -> Option<Vec<Action>>;

    fn activate(
        &self,
        id: &str,
        action: &str,
        arguments: &[String],
    ) -> Result<Outcome, ProviderError>;
}

/// Callbacks from providers to the engine; safe to call from any thread.
pub trait Host: Send + Sync {
    /// The provider's data changed; the shell should re-run its query.
    fn invalidated(&self);
    /// Work started by `activate` finished.
    fn outcome(&self, outcome: Outcome);
}

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("unknown item `{0}`")]
    UnknownItem(String),
    #[error("unknown action `{0}`")]
    UnknownAction(String),
    #[error("{0}")]
    Failed(String),
}

#[derive(Debug)]
pub(crate) enum HitSource {
    /// Resolve later through the snapshot.
    Lazy(u32),
    /// Already materialised (single dynamic results such as an answer).
    Ready(Box<Item>),
}

#[derive(Debug)]
pub(crate) struct Hit {
    pub provider: usize,
    pub source: HitSource,
    pub placement: Placement,
    pub matched: Match,
    /// Final score: weighted match plus usage bonus; set by the engine.
    pub rank: f32,
}

/// Collects one query's hits from all providers.
pub struct Sink<'a> {
    pub(crate) matcher: &'a mut Matcher,
    pub(crate) hits: &'a mut Vec<Hit>,
    pub(crate) provider: usize,
}

impl Sink<'_> {
    /// Score `query` against weighted fields with the shared matcher.
    pub fn score(&mut self, query: &Query, fields: &[(Haystack, f32)]) -> Option<Match> {
        self.matcher.score(query, fields)
    }

    pub fn push(&mut self, local: u32, matched: Match, placement: Placement) {
        self.add(HitSource::Lazy(local), matched, placement);
    }

    pub fn push_item(&mut self, item: Item, matched: Match, placement: Placement) {
        self.add(HitSource::Ready(Box::new(item)), matched, placement);
    }

    fn add(&mut self, source: HitSource, matched: Match, placement: Placement) {
        self.hits.push(Hit {
            provider: self.provider,
            source,
            placement,
            matched,
            rank: 0.0,
        });
    }
}
