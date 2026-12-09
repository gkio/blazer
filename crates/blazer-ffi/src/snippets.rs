//! Text expansion across the FFI.
//!
//! The shell runs a listen-only keyboard event tap and forwards each key
//! press with [`Engine::snippet_key`]; when a keyword completes it fetches
//! the injection plan with [`Engine::snippet_take_expansion`]. The typed text
//! never crosses this boundary.

use blazer_core::snippets::{self as core, expander::Input};

use crate::engine::Engine;
use crate::types::{Argument, EngineError};

/// How to put the text into the frontmost app.
#[derive(Debug, Clone, Copy, uniffi::Enum)]
pub enum InjectionMethod {
    /// Synthesized key events carrying the text.
    Type,
    /// One ⌘V from the pasteboard.
    Paste,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct SnippetInjection {
    pub text: String,
    /// Left-arrow presses after injecting, to land on `{cursor}`.
    pub cursor_left: u32,
    pub method: InjectionMethod,
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum SnippetBody {
    Ready {
        injection: SnippetInjection,
    },
    /// Prompt for `arguments` (and read the clipboard or selection when
    /// flagged), then call `snippet_complete`. Delete the keyword only then.
    NeedsInput {
        arguments: Vec<Argument>,
        clipboard: bool,
        selection: bool,
    },
}

/// A keyword was typed.
#[derive(Debug, Clone, uniffi::Record)]
pub struct SnippetExpansion {
    pub key: String,
    /// Backspaces that delete the typed keyword.
    pub backspaces: u32,
    pub body: SnippetBody,
}

/// How the shell injects; durations are ceilings or opt-in delays.
#[derive(Debug, Clone, Copy, uniffi::Record)]
pub struct InjectionSettings {
    pub chunk_units: u32,
    pub key_delay_ms: u32,
    pub paste_restore_timeout_ms: u32,
    pub modifier_release_timeout_ms: u32,
    /// Put in `kCGEventSourceUserData` on synthesized events; skip events
    /// carrying it in the tap.
    pub event_marker: i64,
}

#[uniffi::export]
impl Engine {
    /// One key press from the keyboard monitor; returns whether a keyword
    /// completed (then call `snippet_take_expansion`). `chars`: the text
    /// the key produced with the active layout, empty for a dead key.
    /// `secure_input`: `IsSecureEventInputEnabled()` for this event.
    ///
    /// Hot path: scalars in, a bool out, so nothing is serialized across
    /// the boundary unless a keyword fired.
    pub fn snippet_key(
        &self,
        chars: String,
        key_code: u16,
        command: bool,
        secure_input: bool,
    ) -> bool {
        self.0.snippets().handle_and_hold(Input::Key {
            chars: (!chars.is_empty()).then_some(chars.as_str()),
            key_code,
            command,
            secure: secure_input,
        })
    }

    /// The expansion `snippet_key` reported, once.
    pub fn snippet_take_expansion(&self) -> Option<SnippetExpansion> {
        self.0.snippets().take_expansion().map(Into::into)
    }

    /// A mouse button went down: the caret may have moved.
    pub fn snippet_mouse(&self) {
        self.0.snippets().handle(Input::Mouse);
    }

    /// Another app became frontmost.
    pub fn snippet_app_changed(&self, bundle_id: Option<String>) {
        self.0
            .snippets()
            .handle(Input::AppChanged(bundle_id.as_deref()));
    }

    /// Finish the expansion that returned `NeedsInput`: argument values in
    /// order, clipboard texts newest first (empty: use clipboard history),
    /// and the selected text.
    pub fn snippet_complete(
        &self,
        values: Vec<String>,
        clipboard: Vec<String>,
        selection: Option<String>,
    ) -> Result<SnippetInjection, EngineError> {
        self.0
            .snippets()
            .complete(&values, &clipboard, selection.as_deref())
            .map(Into::into)
            .map_err(|e| EngineError::Failed {
                message: e.to_string(),
            })
    }

    pub fn snippet_injection_settings(&self) -> InjectionSettings {
        let s = self.0.snippets().injection();
        InjectionSettings {
            chunk_units: s.chunk_units,
            key_delay_ms: s.key_delay_ms,
            paste_restore_timeout_ms: s.paste_restore_timeout_ms,
            modifier_release_timeout_ms: s.modifier_release_timeout_ms,
            event_marker: s.event_marker,
        }
    }
}

impl From<core::Injection> for SnippetInjection {
    fn from(i: core::Injection) -> Self {
        Self {
            text: i.text,
            cursor_left: i.cursor_left,
            method: match i.method {
                core::Method::Type => InjectionMethod::Type,
                core::Method::Paste => InjectionMethod::Paste,
            },
        }
    }
}

impl From<core::Expansion> for SnippetExpansion {
    fn from(e: core::Expansion) -> Self {
        Self {
            key: e.key,
            backspaces: e.backspaces,
            body: match e.body {
                core::ExpansionBody::Ready(injection) => SnippetBody::Ready {
                    injection: injection.into(),
                },
                core::ExpansionBody::NeedsInput {
                    arguments,
                    clipboard,
                    selection,
                } => SnippetBody::NeedsInput {
                    arguments: arguments.into_iter().map(Into::into).collect(),
                    clipboard,
                    selection,
                },
            },
        }
    }
}
