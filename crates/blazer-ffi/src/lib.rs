//! The seam between the Swift shell and the Rust engine.
//!
//! Everything the UI may know crosses here as plain data. Behaviour stays in
//! `blazer-core`; this crate only mirrors its types for UniFFI and converts.
//! The contract is deliberately small: query, list actions, activate, and
//! settings/hotkeys. New capabilities arrive as new `Effect`s or providers,
//! not as new methods.

#![allow(clippy::needless_pass_by_value)] // UniFFI passes owned values across the boundary.

mod clipboard;
mod convert;
mod engine;
mod results;
mod types;

pub use clipboard::{
    ClipboardCapture, ClipboardOffer, ClipboardSettings, PasteboardContent, PasteboardData,
};
pub use engine::{Engine, EngineListener};
pub use results::ResultSet;
pub use types::*;

uniffi::setup_scaffolding!();
