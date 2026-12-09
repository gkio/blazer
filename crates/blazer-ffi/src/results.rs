//! Query results handed to Swift as an opaque object.
//!
//! Lifting a record into Swift costs microseconds per item (UniFFI's Swift
//! reader is generic over `Data`), far more than ranking it. So a query
//! returns a handle and rows are converted only when the UI displays them:
//! a keystroke costs the engine's work plus the visible rows, however many
//! results there are.

use blazer_core::model as core;

use crate::types::{Item, SectionRange};

#[derive(uniffi::Object)]
pub struct ResultSet {
    generation: u64,
    sections: Vec<SectionRange>,
    items: Vec<core::Item>,
}

#[uniffi::export]
impl ResultSet {
    /// Increases with every query; the UI ignores sets older than the one shown.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Number of items across all sections.
    pub fn count(&self) -> u32 {
        u32::try_from(self.items.len()).unwrap_or(u32::MAX)
    }

    pub fn sections(&self) -> Vec<SectionRange> {
        self.sections.clone()
    }

    /// The item at `index` in the flat list, converted on demand.
    pub fn item(&self, index: u32) -> Option<Item> {
        self.items.get(index as usize).cloned().map(Into::into)
    }

    /// Whether the item at `index` has a subtitle (row height), without
    /// materialising it.
    pub fn has_subtitle(&self, index: u32) -> bool {
        self.items
            .get(index as usize)
            .is_some_and(|i| i.subtitle.is_some())
    }
}

impl From<core::ResultSet> for ResultSet {
    fn from(set: core::ResultSet) -> Self {
        let mut sections = Vec::with_capacity(set.sections.len());
        let mut items = Vec::with_capacity(set.sections.iter().map(|s| s.items.len()).sum());
        for section in set.sections {
            sections.push(SectionRange {
                title: section.title,
                start: u32::try_from(items.len()).unwrap_or(u32::MAX),
                count: u32::try_from(section.items.len()).unwrap_or(u32::MAX),
            });
            items.extend(section.items);
        }
        Self {
            generation: set.generation,
            sections,
            items,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(title: &str) -> core::Item {
        core::Item {
            key: format!("test:{title}"),
            title: title.into(),
            subtitle: None,
            icon: core::Icon::Symbol {
                name: "star".into(),
            },
            kind: "Test".into(),
            accessories: Vec::new(),
            primary_action: "Open".into(),
            arguments: Vec::new(),
        }
    }

    #[test]
    fn flattens_sections_into_ranges() {
        let set: ResultSet = core::ResultSet {
            generation: 7,
            sections: vec![
                core::Section {
                    title: "A".into(),
                    items: vec![item("1")],
                },
                core::Section {
                    title: "B".into(),
                    items: vec![item("2"), item("3")],
                },
            ],
        }
        .into();
        let ranges: Vec<(u32, u32)> = set.sections().iter().map(|s| (s.start, s.count)).collect();
        assert_eq!((set.count(), ranges), (3, vec![(0, 1), (1, 2)]));
    }

    #[test]
    fn out_of_range_item_is_none() {
        let set: ResultSet = core::ResultSet {
            generation: 1,
            sections: Vec::new(),
        }
        .into();
        assert!(set.item(0).is_none());
    }
}
