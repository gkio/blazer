//! Query results handed to Swift as an opaque object.
//!
//! Lifting a record into Swift costs microseconds per item (UniFFI's Swift
//! reader is generic over `Data`), far more than ranking it. So a query
//! returns a handle and rows are converted only when the UI displays them:
//! a keystroke costs the engine's work plus the visible rows, however many
//! results there are.

use blazer_core::results as core;

use crate::types::{Item, SectionRange};

#[derive(uniffi::Object)]
pub struct ResultSet(core::ResultSet);

#[uniffi::export]
impl ResultSet {
    /// Increases with every query; the UI ignores sets older than the one shown.
    pub fn generation(&self) -> u64 {
        self.0.generation
    }

    /// Number of items across all sections.
    pub fn count(&self) -> u32 {
        u32::try_from(self.0.len()).unwrap_or(u32::MAX)
    }

    pub fn sections(&self) -> Vec<SectionRange> {
        self.0
            .sections()
            .iter()
            .map(|s| SectionRange {
                title: s.title.clone(),
                start: u32::try_from(s.start).unwrap_or(u32::MAX),
                count: u32::try_from(s.count).unwrap_or(u32::MAX),
            })
            .collect()
    }

    /// The item at `index` in the flat list, built on demand.
    pub fn item(&self, index: u32) -> Option<Item> {
        self.0.item(index as usize).map(Into::into)
    }

    /// Whether the item at `index` has a subtitle (row height), without
    /// building it.
    pub fn has_subtitle(&self, index: u32) -> bool {
        self.0.has_subtitle(index as usize)
    }
}

impl From<core::ResultSet> for ResultSet {
    fn from(set: core::ResultSet) -> Self {
        Self(set)
    }
}

/// A span of text in UTF-16 units (`NSRange`-compatible).
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct TextRange {
    pub start: u32,
    pub length: u32,
}

/// The parts of `text` (a row's title) that `query` matches, for drawing
/// matched letters in bold; empty when it doesn't match.
#[uniffi::export]
pub fn highlights(query: String, text: String) -> Vec<TextRange> {
    blazer_core::query::highlights(&query, &text)
        .into_iter()
        .map(|range| TextRange {
            start: range.start,
            length: range.end - range.start,
        })
        .collect()
}
