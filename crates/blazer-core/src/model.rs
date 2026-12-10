//! Domain types the engine produces. `blazer-ffi` mirrors them for Swift.

use crate::shortcut::Shortcut;

#[derive(Debug, Clone)]
pub struct Section {
    pub title: String,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// Stable `<provider>:<id>` key.
    pub key: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub icon: Icon,
    pub kind: String,
    pub accessories: Vec<Accessory>,
    pub primary_action: String,
    pub arguments: Vec<Argument>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Icon {
    /// The icon of an app or any file/folder at `path`.
    File {
        path: String,
    },
    Image {
        path: String,
    },
    /// SF Symbol.
    Symbol {
        name: String,
    },
    Emoji {
        text: String,
    },
    Url {
        url: String,
    },
    /// An image shipped with the app, by name.
    Bundled {
        name: String,
    },
    /// A screen diagram highlighting an area (window layouts): a rect in
    /// units of the usable screen, origin top-left.
    Layout {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
    /// A swatch of an sRGB colour (a copied colour).
    Color {
        red: u8,
        green: u8,
        blue: u8,
        alpha: u8,
    },
}

impl Icon {
    /// The site's icon for an http(s) URL (the shell shows its favicon).
    pub fn website(url: &str) -> Option<Self> {
        let scheme = url.split_once("://")?.0;
        (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")).then(|| {
            Self::Url {
                url: url.to_owned(),
            }
        })
    }

    /// An icon as written in the config: `bundled:<name>` (shipped with the
    /// app), `file:<path>` (an app's or a file's icon), otherwise an SF
    /// Symbol name.
    pub fn from_spec(spec: &str) -> Self {
        if let Some(name) = spec.strip_prefix("bundled:") {
            Self::Bundled {
                name: name.to_owned(),
            }
        } else if let Some(path) = spec.strip_prefix("file:") {
            Self::File {
                path: path.to_owned(),
            }
        } else {
            Self::Symbol {
                name: spec.to_owned(),
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Accessory {
    Text { text: String },
    Tag { text: String },
    Hotkey { shortcut: Shortcut },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argument {
    pub placeholder: String,
    pub required: bool,
    pub kind: ArgumentKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArgumentKind {
    Text,
    Password,
    Dropdown { choices: Vec<Choice> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub title: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub id: String,
    pub title: String,
    /// SF Symbol name.
    pub icon: Option<String>,
    pub shortcut: Option<Shortcut>,
}

impl Action {
    pub fn new(id: &str, title: impl Into<String>, icon: &str) -> Self {
        Self {
            id: id.to_owned(),
            title: title.into(),
            icon: Some(icon.to_owned()),
            shortcut: None,
        }
    }
}

/// What the shell must do after an activation.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outcome {
    pub effects: Vec<Effect>,
    /// Hide the launcher window before performing the effects.
    pub dismiss: bool,
}

/// How a scope's items are presented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScopeLayout {
    /// Rows, like root search.
    List,
    /// A grid of large icons (emoji).
    Grid,
    /// Rows beside a preview of the selected item (clipboard, snippets).
    Preview,
}

/// One pasteboard representation of a piece of content (a UTI and its data).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Representation {
    pub uti: String,
    pub data: RepresentationData,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepresentationData {
    Text(String),
    /// Raw bytes stored in a file (images, large blobs).
    File(std::path::PathBuf),
}

/// The plain-text UTI every app understands.
pub const PLAIN_TEXT_UTI: &str = "public.utf8-plain-text";

impl Effect {
    pub fn copy_text(text: impl Into<String>) -> Self {
        Self::Copy {
            content: vec![Representation::text(text)],
        }
    }

    pub fn paste_text(text: impl Into<String>) -> Self {
        Self::Paste {
            content: vec![Representation::text(text)],
        }
    }
}

impl Representation {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            uti: PLAIN_TEXT_UTI.to_owned(),
            data: RepresentationData::Text(text.into()),
        }
    }
}

impl Outcome {
    pub fn dismiss(effects: Vec<Effect>) -> Self {
        Self {
            effects,
            dismiss: true,
        }
    }

    pub fn stay(effects: Vec<Effect>) -> Self {
        Self {
            effects,
            dismiss: false,
        }
    }
}

/// The preview pane's content for one item.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Preview {
    /// Full text, cut to the provider's limit.
    pub text: Option<String>,
    /// An image file to show.
    pub image: Option<String>,
    /// Information rows, in order.
    pub details: Vec<Detail>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail {
    pub label: String,
    pub value: DetailValue,
}

/// A detail's value, typed so the shell formats it for the user's locale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailValue {
    Text(String),
    Number(u64),
    /// A size in bytes.
    Bytes(u64),
    /// Unix time in milliseconds.
    Date(u64),
    /// An app: its name, and bundle id for its icon when known.
    App {
        name: String,
        bundle_id: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Open a path or URL; with `app` (bundle id or path), in that app.
    Open {
        target: String,
        app: Option<String>,
    },
    LaunchApp {
        path: String,
        toggle: bool,
    },
    Reveal {
        path: String,
    },
    /// Put `content` on the pasteboard.
    Copy {
        content: Vec<Representation>,
    },
    /// Put `content` on the pasteboard and paste it into the frontmost app.
    Paste {
        content: Vec<Representation>,
    },
    SetQuery {
        text: String,
    },
    RecordHotkey {
        key: String,
    },
    Hud {
        text: String,
    },
    Toast {
        style: ToastStyle,
        title: String,
        message: Option<String>,
    },
    /// Show only `scope`'s items (Clipboard History, Emoji...): the shell
    /// queries with `query_scope` until the user leaves it.
    EnterScope {
        scope: String,
        title: String,
        placeholder: String,
        layout: ScopeLayout,
        /// Running an item doesn't close the launcher while the scope is
        /// shown, even with `dismiss`; Esc or a click elsewhere does.
        keep_open: bool,
    },
    /// Ask the user before running `action_id` on `key`; the shell calls
    /// `activate(key, action_id)` only if they agree.
    Confirm {
        key: String,
        action_id: String,
        item_title: String,
        action_title: String,
    },
    /// Arrange the focused window with window action `action` (an id such
    /// as `left-half`): the shell reads the window and screens, then calls
    /// the engine's `arrange_window`.
    ArrangeWindow {
        action: String,
    },
    /// Re-read the settings file now and apply it.
    ReloadConfig,
    /// Move every window aside to show the desktop, or bring them back.
    ShowDesktop,
    /// Quit Blazer.
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastStyle {
    Success,
    Failure,
}
