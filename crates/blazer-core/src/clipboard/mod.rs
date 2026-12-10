//! Clipboard history.
//!
//! The shell polls the pasteboard and hands copies over in two steps:
//! [`ClipboardStore::plan`] (type names only, so ignored or unwanted data is
//! never read) and [`ClipboardStore::capture`] (the chosen bytes). Memory is
//! the source of truth: a capture updates in-memory maps and republishes a
//! lock-free [`ClipIndex`] in microseconds, and a background writer mirrors
//! the change to SQLite and content-addressed files. Queries never touch the
//! disk.

mod persist;
mod rules;
mod store;

pub use persist::PersistError;
pub use rules::PatternError;
pub use store::{ClipDetails, ClipIndex, ClipboardStore, Entry, ID, StoreError};

/// What the pasteboard offers: the type names on each item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// `NSPasteboard.changeCount` when the offer was read.
    pub change_count: i64,
    /// Bundle id of the frontmost app when the copy was noticed.
    pub source_app: Option<String>,
    pub items: Vec<Vec<String>>,
}

/// The data the shell read for a planned offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    pub change_count: i64,
    pub source_app: Option<String>,
    /// Display name of the source app.
    pub source_name: Option<String>,
    pub items: Vec<Vec<Data>>,
}

/// One type's data from a pasteboard item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Data {
    pub uti: String,
    pub content: Content,
}

/// Small data travels inline; large data (images) as a file the shell wrote
/// into the spool directory, which the store then owns: it is moved into
/// the history or deleted, never copied through memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    Bytes(Vec<u8>),
    File { path: std::path::PathBuf, len: u64 },
}

impl Data {
    pub fn bytes(uti: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            uti: uti.into(),
            content: Content::Bytes(bytes.into()),
        }
    }

    /// Size in bytes; for files, as measured when the store admitted them.
    pub fn len(&self) -> u64 {
        match &self.content {
            Content::Bytes(bytes) => bytes.len() as u64,
            Content::File { len, .. } => *len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The bytes, when they are inline.
    pub fn inline(&self) -> Option<&[u8]> {
        match &self.content {
            Content::Bytes(bytes) => Some(bytes),
            Content::File { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Link,
    Image,
    Files,
    /// Text that is one colour literal.
    Color,
}

/// A stored representation: text inline, larger or binary data in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rep {
    pub uti: String,
    pub data: RepData,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum RepData {
    Text(String),
    /// Content hash naming a file in the history's directory.
    Blob(String),
}

/// `{clipboard offset=N}` in snippets and quicklinks: the Nth most recent
/// copied text, newest first. Pinned clips are kept, not recent copies, so
/// they are skipped.
impl crate::snippets::ClipboardHistory for ClipboardStore {
    fn text(&self, offset: usize) -> Option<String> {
        let index = self.index();
        let entry = index
            .entries
            .iter()
            .filter(|e| !e.pinned && e.has_plain_text)
            .nth(offset)?;
        self.contents(entry.id, true)?
            .into_iter()
            .find_map(|representation| match representation.data {
                crate::model::RepresentationData::Text(text) => Some(text),
                crate::model::RepresentationData::File(path) => std::fs::read_to_string(path).ok(),
            })
    }
}

#[cfg(test)]
mod tests;
