//! Snippets: text that expands as you type its keyword, anywhere.
//!
//! The engine owns one [`Snippets`] store for its whole life (a config reload
//! reconfigures it in place), so typing state is never duplicated or lost
//! when providers are rebuilt. The shell feeds keyboard events from a
//! listen-only event tap into [`Snippets::handle`] and performs the returned
//! injection plan; definitions come from TOML files that are watched.

pub mod expander;
pub mod library;
pub mod trie;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};
use std::time::Duration;

use arc_swap::ArcSwap;
use chrono::{DateTime, Local};
use unicode_segmentation::UnicodeSegmentation;

use self::expander::{Case, Expander, Input};
use self::library::{Defaults, Library};
use crate::config::{ConfigError, PlaceholdersConfig, SnippetsConfig};
use crate::model::{Argument, ArgumentKind, Choice};
use crate::placeholders::{self, Context, DateFormats, Encoding, Kind, RenderError, Rendered};
use crate::provider::Host;
use crate::refresh::{Freshness, Refresher};
use crate::shortcut::Key;
use crate::watch::{Watch, expand_home, watch};

/// Key prefix of snippet items.
pub const ID: &str = "snippets";

/// Recent clipboard texts, newest first (`{clipboard offset=N}`).
pub trait ClipboardHistory: Send + Sync {
    fn text(&self, offset: usize) -> Option<String>;
}

/// How the shell injects text; every duration is a ceiling or a delay the
/// user chose, never a fixed sleep (0 = none).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InjectionSettings {
    /// Text longer than this many graphemes is pasted instead of typed.
    pub paste_threshold: u32,
    /// UTF-16 units per synthesized key event when typing.
    pub chunk_units: u32,
    /// Delay between synthesized key events.
    pub key_delay_ms: u32,
    /// Longest wait for the target app to read a paste before the previous
    /// clipboard is restored anyway.
    pub paste_restore_timeout_ms: u32,
    /// Longest wait for the user to release modifiers before injecting.
    pub modifier_release_timeout_ms: u32,
    /// Value stored in `kCGEventSourceUserData` on synthesized events, so the
    /// shell's tap can skip them.
    pub event_marker: i64,
}

/// Everything snippets need from the config, validated.
#[derive(Debug, Clone)]
pub struct Settings {
    pub directories: Vec<PathBuf>,
    pub max_depth: usize,
    pub freshness: Freshness,
    pub defaults: Defaults,
    pub expander: expander::Settings,
    pub injection: InjectionSettings,
    pub formats: DateFormats,
}

impl Settings {
    pub fn from_config(
        config: &SnippetsConfig,
        placeholders: &PlaceholdersConfig,
        keyword_weight: f32,
    ) -> Result<Self, ConfigError> {
        let key = |field: &'static str, name: &str| {
            Key::named(name)
                .map(|k| k.key_code)
                .ok_or_else(|| ConfigError::Key {
                    field,
                    name: name.to_owned(),
                })
        };
        let mut separators = config
            .separators
            .iter()
            .map(|s| {
                let mut chars = s.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) => Ok(c),
                    _ => Err(ConfigError::Key {
                        field: "providers.snippets.separators",
                        name: s.clone(),
                    }),
                }
            })
            .collect::<Result<Vec<char>, _>>()?;
        separators.sort_unstable();
        separators.dedup();
        let i = &config.injection;
        Ok(Self {
            directories: config.directories.iter().map(|d| expand_home(d)).collect(),
            max_depth: config.max_depth,
            freshness: Freshness {
                debounce: Duration::from_millis(config.watch_debounce_ms),
                max_age: Duration::from_secs(config.rescan_after_seconds),
            },
            defaults: Defaults {
                word: config.word,
                propagate_case: config.propagate_case,
                keyword_weight,
            },
            expander: expander::Settings {
                separators: separators.into(),
                history: config.history,
                reset_keys: config
                    .reset_keys
                    .iter()
                    .map(|k| key("providers.snippets.reset_keys", k))
                    .collect::<Result<_, _>>()?,
                undo_key: key("providers.snippets.undo_key", &config.undo_key)?,
            },
            injection: InjectionSettings {
                paste_threshold: i.paste_threshold,
                chunk_units: i.chunk_units,
                key_delay_ms: i.key_delay_ms,
                paste_restore_timeout_ms: i.paste_restore_timeout_ms,
                modifier_release_timeout_ms: i.modifier_release_timeout_ms,
                event_marker: i.event_marker,
            },
            formats: placeholders.date_formats(),
        })
    }
}

/// How the shell should put text into the frontmost app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Synthesized key events carrying the text.
    Type,
    /// One ⌘V from the pasteboard.
    Paste,
}

/// Text ready to inject, with where to leave the caret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Injection {
    pub text: String,
    /// Left-arrow presses after injecting (graphemes after `{cursor}`).
    pub cursor_left: u32,
    pub method: Method,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpansionBody {
    Ready(Injection),
    /// Ask for these first (and read the clipboard or selection if flagged),
    /// then call [`Snippets::complete`]. Delete the keyword only after that.
    NeedsInput {
        arguments: Vec<Argument>,
        clipboard: bool,
        selection: bool,
    },
}

/// A keyword was typed: what to delete and what to put in its place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expansion {
    pub key: String,
    /// Backspaces that delete the typed keyword.
    pub backspaces: u32,
    pub body: ExpansionBody,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SnippetError {
    #[error(transparent)]
    Render(#[from] RenderError),
    #[error("no expansion is waiting for input")]
    NothingPending,
    #[error("unknown snippet `{0}`")]
    UnknownSnippet(String),
}

/// An expansion waiting for the shell to collect its inputs.
struct Pending {
    library: Arc<Library>,
    snippet: u32,
    case: Case,
    suffix: Option<char>,
}

/// Keyboard state, guarded by one lock taken once per event.
struct Typing {
    /// The library the expander's paths refer to.
    library: Arc<Library>,
    expander: Expander,
    pending: Option<Pending>,
}

struct Inner {
    settings: ArcSwap<Settings>,
    library: ArcSwap<Library>,
    typing: Mutex<Typing>,
    clipboard: RwLock<Option<Arc<dyn ClipboardHistory>>>,
    host: Arc<dyn Host>,
    watching: Mutex<Option<(Refresher, Option<Watch>)>>,
    /// The last expansion from `handle_and_hold`, until taken.
    held: Mutex<Option<Expansion>>,
}

/// The engine-owned snippet store.
pub struct Snippets {
    inner: Arc<Inner>,
}

impl Snippets {
    pub fn new(settings: Settings, host: Arc<dyn Host>) -> Self {
        let library = Arc::new(library::load(
            &settings.directories,
            settings.max_depth,
            &settings.defaults,
        ));
        let inner = Arc::new(Inner {
            typing: Mutex::new(Typing {
                library: Arc::clone(&library),
                expander: Expander::new(settings.expander.clone()),
                pending: None,
            }),
            library: ArcSwap::new(library),
            settings: ArcSwap::from_pointee(settings),
            clipboard: RwLock::new(None),
            host,
            watching: Mutex::new(None),
            held: Mutex::new(None),
        });
        Inner::watch(&inner);
        Self { inner }
    }

    /// Apply changed settings: reload the definitions and start over.
    pub fn reconfigure(&self, settings: Settings) {
        let expander = Expander::new(settings.expander.clone());
        self.inner.settings.store(Arc::new(settings));
        self.inner.rescan();
        self.inner.typing().expander = expander;
        Inner::watch(&self.inner);
    }

    /// Source for `{clipboard}` when the shell doesn't pass clipboard text.
    pub fn set_clipboard_history(&self, history: Option<Arc<dyn ClipboardHistory>>) {
        *self
            .inner
            .clipboard
            .write()
            .unwrap_or_else(PoisonError::into_inner) = history;
    }

    pub fn library(&self) -> Arc<Library> {
        self.inner.library.load_full()
    }

    /// Rescan in the background if the definitions may be stale (cheap).
    pub fn poke(&self) {
        if let Some((refresher, _)) = &*self
            .inner
            .watching
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
        {
            refresher.poke();
        }
    }

    pub fn injection(&self) -> InjectionSettings {
        self.inner.settings.load().injection
    }

    /// Feed one keyboard event. Hot path: one lock, no allocation unless a
    /// keyword fires.
    pub fn handle(&self, input: Input<'_>) -> Option<Expansion> {
        let library = self.inner.library.load();
        let mut typing = self.inner.typing();
        if !Arc::ptr_eq(&typing.library, &library) {
            typing.library = Arc::clone(&library);
            typing.expander.reset();
        }
        let fired = typing.expander.handle(&library.triggers, input)?;
        let snippet = &library.snippets[fired.snippet as usize];
        let settings = self.inner.settings.load();
        let pending = |typing: &mut Typing| {
            typing.pending = Some(Pending {
                library: Arc::clone(&library),
                snippet: fired.snippet,
                case: fired.case,
                suffix: fired.suffix,
            });
        };
        let needs_input = |arguments: &[placeholders::Argument]| ExpansionBody::NeedsInput {
            arguments: arguments.iter().enumerate().map(to_argument).collect(),
            clipboard: snippet.template.uses(Kind::Clipboard),
            selection: snippet.template.uses(Kind::Selection),
        };
        // Clipboard snippets ask the shell, like for arguments: the current
        // clipboard must come from the live pasteboard, and reading history
        // (possibly a file) must stay off this keystroke path.
        let body =
            if snippet.template.arguments().is_empty() && !snippet.template.uses(Kind::Clipboard) {
                let history = self.inner.history();
                let context = RenderContext {
                    library: &library,
                    clipboard: Clipboard {
                        live: &[],
                        history: history.as_deref(),
                    },
                    selection: None,
                    formats: &settings.formats,
                };
                match snippet.template.render(&context, &[], Encoding::Plain) {
                    Ok(rendered) => ExpansionBody::Ready(inject(
                        &rendered,
                        fired.case,
                        fired.suffix,
                        settings.injection.paste_threshold,
                    )),
                    Err(RenderError::EmptyClipboard | RenderError::NoSelection) => {
                        pending(&mut typing);
                        needs_input(&[])
                    }
                    Err(e) => {
                        log::warn!("snippet {} not expanded: {e}", snippet.key);
                        return None;
                    }
                }
            } else {
                pending(&mut typing);
                needs_input(snippet.template.arguments())
            };
        Some(Expansion {
            key: snippet.key.clone(),
            backspaces: fired.backspaces,
            body,
        })
    }

    /// [`Self::handle`] for callers where returning data costs more than the
    /// work (an FFI hot path): keeps the expansion for
    /// [`Self::take_expansion`] and only reports whether one is waiting. A
    /// keystroke that expands nothing takes no extra lock.
    pub fn handle_and_hold(&self, input: Input<'_>) -> bool {
        let Some(expansion) = self.handle(input) else {
            return false;
        };
        *self
            .inner
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(expansion);
        true
    }

    pub fn take_expansion(&self) -> Option<Expansion> {
        self.inner
            .held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// Finish the expansion that returned `NeedsInput`, with argument
    /// `values` (in order), clipboard texts (newest first; empty = use the
    /// history) and the current selection.
    pub fn complete(
        &self,
        values: &[String],
        clipboard: &[String],
        selection: Option<&str>,
    ) -> Result<Injection, SnippetError> {
        let pending = self
            .inner
            .typing()
            .pending
            .take()
            .ok_or(SnippetError::NothingPending)?;
        let snippet = &pending.library.snippets[pending.snippet as usize];
        let settings = self.inner.settings.load();
        let history = self.inner.history();
        let context = RenderContext {
            library: &pending.library,
            clipboard: Clipboard {
                live: clipboard,
                history: history.as_deref(),
            },
            selection,
            formats: &settings.formats,
        };
        let rendered = snippet.template.render(&context, values, Encoding::Plain)?;
        Ok(inject(
            &rendered,
            pending.case,
            pending.suffix,
            settings.injection.paste_threshold,
        ))
    }

    /// Render the snippet `key` as plain text (search results: paste, copy).
    pub fn render(&self, key: &str, values: &[String]) -> Result<String, SnippetError> {
        let library = self.inner.library.load();
        let (_, snippet) = library
            .get(key)
            .ok_or_else(|| SnippetError::UnknownSnippet(key.to_owned()))?;
        let settings = self.inner.settings.load();
        let history = self.inner.history();
        let context = RenderContext {
            library: &library,
            clipboard: Clipboard {
                live: &[],
                history: history.as_deref(),
            },
            selection: None,
            formats: &settings.formats,
        };
        Ok(snippet
            .template
            .render(&context, values, Encoding::Plain)?
            .text)
    }
}

impl Inner {
    fn typing(&self) -> std::sync::MutexGuard<'_, Typing> {
        self.typing.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn history(&self) -> Option<Arc<dyn ClipboardHistory>> {
        self.clipboard
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn rescan(&self) {
        let settings = self.settings.load();
        self.library.store(Arc::new(library::load(
            &settings.directories,
            settings.max_depth,
            &settings.defaults,
        )));
        self.host.invalidated();
    }

    /// (Re)start watching the configured folders.
    fn watch(this: &Arc<Self>) {
        let settings = this.settings.load();
        let weak: Weak<Self> = Arc::downgrade(this);
        let refresher = Refresher::new(settings.freshness.max_age, move || {
            if let Some(inner) = weak.upgrade() {
                inner.rescan();
            }
        });
        let watch = watch(&settings.directories, settings.freshness.debounce, {
            let refresher = refresher.clone();
            move || refresher.refresh_now()
        })
        .inspect_err(|e| log::warn!("snippets will not reload automatically: {e}"))
        .ok();
        *this.watching.lock().unwrap_or_else(PoisonError::into_inner) = Some((refresher, watch));
    }
}

/// Clipboard texts for rendering: the live pasteboard as the shell read it
/// (newest first; offset 0 is the current clipboard), then history for
/// offsets beyond it. History alone can be stale: the last copy may have
/// been concealed, ignored, an image, or made while history was paused.
struct Clipboard<'a> {
    live: &'a [String],
    history: Option<&'a dyn ClipboardHistory>,
}

struct RenderContext<'a> {
    library: &'a Library,
    clipboard: Clipboard<'a>,
    selection: Option<&'a str>,
    formats: &'a DateFormats,
}

impl Context for RenderContext<'_> {
    fn clipboard(&self, offset: usize) -> Option<String> {
        let clipboard = &self.clipboard;
        clipboard
            .live
            .get(offset)
            .cloned()
            .or_else(|| clipboard.history.and_then(|h| h.text(offset)))
    }

    fn selection(&self) -> Option<String> {
        self.selection.map(str::to_owned)
    }

    fn now(&self) -> DateTime<Local> {
        Local::now()
    }

    fn snippet(&self, name: &str) -> Option<String> {
        self.library.by_name(name).map(|s| s.text.clone())
    }

    fn formats(&self) -> &DateFormats {
        self.formats
    }
}

/// Apply case and the trailing separator, place the caret, pick a method.
fn inject(rendered: &Rendered, case: Case, suffix: Option<char>, threshold: u32) -> Injection {
    let split = rendered.cursor.map_or(rendered.text.len(), |chars| {
        rendered
            .text
            .char_indices()
            .nth(chars)
            .map_or(rendered.text.len(), |(byte, _)| byte)
    });
    let (head, tail) = rendered.text.split_at(split);
    let (head, tail) = if head.is_empty() {
        (String::new(), case.apply(tail))
    } else {
        let tail = if case == Case::Upper {
            tail.to_uppercase()
        } else {
            tail.to_owned()
        };
        (case.apply(head), tail)
    };
    let mut after_cursor = tail;
    if let Some(c) = suffix {
        after_cursor.push(c);
    }
    let cursor_left = if rendered.cursor.is_some() {
        after_cursor.graphemes(true).count()
    } else {
        0
    };
    let text = head + &after_cursor;
    let long = text.graphemes(true).count() > threshold as usize;
    Injection {
        text,
        cursor_left: u32::try_from(cursor_left).unwrap_or(u32::MAX),
        method: if long { Method::Paste } else { Method::Type },
    }
}

pub(crate) fn to_argument((index, argument): (usize, &placeholders::Argument)) -> Argument {
    Argument {
        placeholder: argument
            .name
            .clone()
            .unwrap_or_else(|| format!("Argument {}", index + 1)),
        required: argument.is_required(),
        kind: if argument.options.is_empty() {
            ArgumentKind::Text
        } else {
            ArgumentKind::Dropdown {
                choices: argument
                    .options
                    .iter()
                    .map(|o| Choice {
                        title: o.clone(),
                        value: o.clone(),
                    })
                    .collect(),
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendered(text: &str, cursor: Option<usize>) -> Rendered {
        Rendered {
            text: text.to_owned(),
            cursor,
        }
    }

    #[test]
    fn cursor_counts_graphemes_after_it_including_the_suffix() {
        let i = inject(&rendered("Hi !", Some(3)), Case::Keep, Some(' '), 100);
        assert_eq!((i.text.as_str(), i.cursor_left), ("Hi ! ", 2));
    }

    #[test]
    fn long_text_is_pasted() {
        assert_eq!(
            inject(&rendered("abc", None), Case::Keep, None, 2).method,
            Method::Paste
        );
    }

    #[test]
    fn capitalize_applies_before_the_cursor() {
        assert_eq!(
            inject(
                &rendered("hello there", Some(0)),
                Case::Capitalize,
                None,
                100
            )
            .text,
            "Hello there"
        );
    }

    #[test]
    fn uppercase_covers_both_sides_of_the_cursor() {
        assert_eq!(
            inject(&rendered("ab", Some(1)), Case::Upper, None, 100).text,
            "AB"
        );
    }
}
