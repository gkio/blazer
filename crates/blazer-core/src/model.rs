//! Domain types the engine produces. `blazer-ffi` mirrors them for Swift.

use crate::shortcut::Shortcut;

/// One snapshot of results for a query.
#[derive(Debug, Clone, Default)]
pub struct ResultSet {
    pub generation: u64,
    pub sections: Vec<Section>,
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Icon {
    File { path: String },
    Image { path: String },
    Symbol { name: String },
    Emoji { text: String },
    Url { url: String },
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Open {
        target: String,
    },
    LaunchApp {
        path: String,
        toggle: bool,
    },
    Reveal {
        path: String,
    },
    Copy {
        text: String,
    },
    Paste {
        text: String,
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
    /// Ask the user before running `action_id` on `key`; the shell calls
    /// `activate(key, action_id)` only if they agree.
    Confirm {
        key: String,
        action_id: String,
        item_title: String,
        action_title: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastStyle {
    Success,
    Failure,
}
