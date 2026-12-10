//! Blazer engine: indexing, search, ranking and plugins.
//!
//! [`Engine`] is the whole interface: query, list actions, activate, and
//! manage hotkeys. Sources of results implement [`provider::Provider`].

#![forbid(unsafe_code)]

pub mod clipboard;
pub mod color;
pub mod config;
pub mod engine;
pub mod frecency;
pub mod model;
pub mod placeholders;
pub mod provider;
pub mod providers;
pub mod query;
pub mod refresh;
pub mod results;
pub mod shortcut;
pub mod snippets;
pub mod text;
pub mod watch;
pub mod windows;

pub use engine::{Engine, EngineError, HotkeyBinding, Listener};
