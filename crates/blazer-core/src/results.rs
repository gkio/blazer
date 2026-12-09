//! Query results that resolve rows on demand.
//!
//! Ranking needs only cheap hits; building an [`Item`] (strings, icons,
//! accessories) costs far more. A [`ResultSet`] keeps the ranked hits and the
//! provider snapshots they came from, and resolves a row only when the UI
//! asks for it, so a query costs the same whether it found 10 results or
//! 2,000.

use std::collections::HashMap;
use std::sync::Arc;

use crate::model::{Accessory, Item, Section};
use crate::provider::{HitSource, Snapshot};
use crate::shortcut::Shortcut;

/// Where a section sits in the flat row list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionRange {
    pub title: String,
    pub start: usize,
    pub count: usize,
}

pub(crate) struct Row {
    pub provider: usize,
    pub source: HitSource,
}

pub struct ResultSet {
    /// Increases with every query; the UI ignores older sets.
    pub generation: u64,
    sections: Vec<SectionRange>,
    rows: Vec<Row>,
    snapshots: Vec<Option<Arc<dyn Snapshot>>>,
    hotkeys: Arc<HashMap<String, Shortcut>>,
}

impl ResultSet {
    pub(crate) fn empty(generation: u64) -> Self {
        Self {
            generation,
            sections: Vec::new(),
            rows: Vec::new(),
            snapshots: Vec::new(),
            hotkeys: Arc::default(),
        }
    }

    pub(crate) fn new(
        generation: u64,
        sections: Vec<SectionRange>,
        rows: Vec<Row>,
        snapshots: Vec<Option<Arc<dyn Snapshot>>>,
        hotkeys: Arc<HashMap<String, Shortcut>>,
    ) -> Self {
        Self {
            generation,
            sections,
            rows,
            snapshots,
            hotkeys,
        }
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn sections(&self) -> &[SectionRange] {
        &self.sections
    }

    /// The row at `index`, built now. `None` past the end, or if the
    /// provider's data changed so that the row no longer exists.
    pub fn item(&self, index: usize) -> Option<Item> {
        let row = self.rows.get(index)?;
        let mut item = match &row.source {
            HitSource::Lazy(local) => self
                .snapshots
                .get(row.provider)?
                .as_ref()?
                .resolve(*local)?,
            HitSource::Ready(item) => (**item).clone(),
        };
        if let Some(&shortcut) = self.hotkeys.get(&item.key) {
            item.accessories.push(Accessory::Hotkey { shortcut });
        }
        Some(item)
    }

    /// Whether the row has a subtitle (for its height), without building it.
    pub fn has_subtitle(&self, index: usize) -> bool {
        self.rows.get(index).is_some_and(|row| match &row.source {
            HitSource::Lazy(local) => self
                .snapshots
                .get(row.provider)
                .and_then(Option::as_ref)
                .is_some_and(|s| s.has_subtitle(*local)),
            HitSource::Ready(item) => item.subtitle.is_some(),
        })
    }

    /// Every section with its rows built: for tests and tools, not the UI.
    pub fn materialised(&self) -> Vec<Section> {
        self.sections
            .iter()
            .map(|range| Section {
                title: range.title.clone(),
                items: (range.start..range.start + range.count)
                    .filter_map(|i| self.item(i))
                    .collect(),
            })
            .collect()
    }
}
