//! Records and enums exchanged with the Swift shell.

/// Where a section sits in a `ResultSet`'s flat item list.
#[derive(Debug, Clone, uniffi::Record)]
pub struct SectionRange {
    pub title: String,
    pub start: u32,
    pub count: u32,
}

/// A row in the list, materialised on demand by `ResultSet::item`. Actions
/// are fetched lazily with `Engine::actions`.
#[derive(Debug, Clone, uniffi::Record)]
pub struct Item {
    /// Stable `<provider>:<id>` key: frecency, hotkeys and activation use it.
    pub key: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub icon: Icon,
    /// Right-aligned kind label, e.g. "Application".
    pub kind: String,
    pub accessories: Vec<Accessory>,
    /// Title of the primary (↵) action, shown in the footer.
    pub primary_action: String,
    /// Inline arguments the primary action needs (script commands).
    pub arguments: Vec<Argument>,
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum Icon {
    /// Icon of an application bundle or any file/folder at `path`.
    File {
        path: String,
    },
    /// Image file on disk (png, jpg, icns).
    Image {
        path: String,
    },
    /// SF Symbol name.
    Symbol {
        name: String,
    },
    Emoji {
        text: String,
    },
    Url {
        url: String,
    },
    /// An image shipped with the app, by name (the app's resources).
    Bundled {
        name: String,
    },
    /// A screen diagram highlighting an area (window layouts): a rect in
    /// units (0...1) of the usable screen, origin top-left.
    Layout {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
    },
    /// A swatch of an sRGB colour.
    Color {
        red: u8,
        green: u8,
        blue: u8,
        alpha: u8,
    },
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum Accessory {
    Text { text: String },
    Tag { text: String },
    Hotkey { shortcut: Shortcut },
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Argument {
    pub placeholder: String,
    pub required: bool,
    pub kind: ArgumentKind,
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum ArgumentKind {
    Text,
    Password,
    Dropdown { choices: Vec<Choice> },
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Choice {
    pub title: String,
    pub value: String,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Action {
    pub id: String,
    pub title: String,
    /// SF Symbol name.
    pub icon: Option<String>,
    pub shortcut: Option<Shortcut>,
}

/// A key combination. `key_code` is a macOS virtual key code (layout
/// independent); the UI renders it with the active keyboard layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Record)]
pub struct Shortcut {
    pub key_code: u16,
    pub modifiers: Modifiers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, uniffi::Record)]
pub struct Modifiers {
    pub command: bool,
    pub option: bool,
    pub control: bool,
    pub shift: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct HotkeyBinding {
    pub key: String,
    pub action_id: String,
    pub shortcut: Shortcut,
}

/// What the shell must do after an activation, in order.
#[derive(Debug, Clone, uniffi::Record)]
pub struct Outcome {
    pub effects: Vec<Effect>,
    /// Hide the launcher window before performing the effects.
    pub dismiss: bool,
}

/// Side effects only the shell (AppKit) can perform.
#[derive(Debug, Clone, uniffi::Enum)]
pub enum Effect {
    /// Open a path or URL; with `app` (bundle id or path), in that app.
    Open {
        target: String,
        app: Option<String>,
    },
    /// Launch or activate an app; with `toggle`, hide it when already frontmost.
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
    /// Start recording a shortcut for the item `key`; the shell reports back
    /// through `Engine::set_hotkey`.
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
    /// Show only `scope`'s items; query with `Engine::query_scope` until the
    /// user leaves the scope.
    EnterScope {
        scope: String,
        title: String,
        placeholder: String,
        layout: ScopeLayout,
        /// Ignore `Outcome::dismiss` while the scope is shown.
        keep_open: bool,
    },
    /// Ask before running `action_id` on `key`; on approval the shell calls
    /// `Engine::activate(key, action_id)`. Carries data, not copy: the shell
    /// writes the (localised) question.
    Confirm {
        key: String,
        action_id: String,
        item_title: String,
        action_title: String,
    },
    /// Arrange the focused window with window action `action` (e.g.
    /// `left-half`): read the window and screens, call
    /// `Engine::arrange_window`, write what the target says changed.
    ArrangeWindow {
        action: String,
    },
    /// Re-read the settings file now and apply it (as when it's saved).
    ReloadConfig,
    /// Move every window aside to show the desktop, or bring them back.
    ShowDesktop,
    /// Quit Blazer.
    Quit,
}

/// How a scope's items are presented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ScopeLayout {
    List,
    Grid,
    /// Rows beside a preview of the selected item.
    Preview,
}

/// One pasteboard representation: a UTI and its data.
#[derive(Debug, Clone, uniffi::Record)]
pub struct Representation {
    pub uti: String,
    pub data: RepresentationData,
}

#[derive(Debug, Clone, uniffi::Enum)]
pub enum RepresentationData {
    Text {
        text: String,
    },
    /// Raw bytes stored in a file (images, large blobs).
    File {
        path: String,
    },
}

#[derive(Debug, Clone, Copy, uniffi::Enum)]
pub enum ToastStyle {
    Success,
    Failure,
}

/// User settings, resolved from the embedded defaults plus the user's config.
#[derive(Debug, Clone, uniffi::Record)]
pub struct Settings {
    pub launcher_shortcut: Option<Shortcut>,
    pub hyper_key: HyperKey,
    pub appearance: Appearance,
    pub behavior: Behavior,
}

/// Turn a physical key into ⌃⌥⇧⌘ while held (the Hyper Key).
#[derive(Debug, Clone, uniffi::Record)]
pub struct HyperKey {
    pub enabled: bool,
    /// HID usage of the physical source key (e.g. Caps Lock).
    pub source_usage: u64,
    /// HID usage of the otherwise unused key it is remapped to (e.g. F18).
    pub proxy_usage: u64,
    /// Virtual key code of `proxy_usage`, as seen by the event tap.
    pub proxy_key_code: u16,
    pub include_shift: bool,
}

/// Launcher geometry and typography. Everything else (colors, selection,
/// materials) is stock AppKit, so the window follows system settings.
#[derive(Debug, Clone, uniffi::Record)]
pub struct Appearance {
    /// Liquid Glass style: "regular" or "clear".
    pub glass_style: String,
    pub corner_radius: f64,
    pub window_width: f64,
    /// Top edge of the window as a fraction of the screen's visible height.
    pub window_top_ratio: f64,
    /// The window grows with the results up to this many rows, then scrolls.
    pub max_visible_rows: u32,
    pub search_bar_height: f64,
    pub search_padding_x: f64,
    /// SF Symbol name.
    pub search_icon_symbol: String,
    /// NSFont.TextStyle names: largeTitle, title1, title2, title3, headline, body, callout, subheadline, footnote, caption1, caption2.
    pub search_text_style: String,
    pub placeholder: String,
    /// Height of a one-line row.
    pub row_height: f64,
    /// Height of a row with a subtitle line.
    pub subtitle_row_height: f64,
    pub row_icon_size: f64,
    pub title_text_style: String,
    pub subtitle_text_style: String,
    pub accessory_text_style: String,
    /// SF Symbol shown at the end of the selected row.
    pub selected_symbol: String,
    pub hyper_glyph: String,
    pub animation_seconds: f64,
    /// How long a HUD confirmation stays visible.
    pub hud_seconds: f64,
    /// HUD position: bottom edge as a fraction of the screen's visible height.
    pub hud_bottom_ratio: f64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Behavior {
    /// Show only the search bar until the first keystroke.
    pub compact: bool,
    pub hide_on_blur: bool,
    /// Show Blazer's icon in the menu bar.
    pub show_menu_bar_icon: bool,
}

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum EngineError {
    #[error("configuration error: {message}")]
    Config { message: String },
    #[error("storage error: {message}")]
    Storage { message: String },
    #[error("unknown item: {key}")]
    UnknownItem { key: String },
    #[error("shortcut already used by {key}")]
    ShortcutTaken { key: String },
    /// An operation failed in a way the user can act on.
    #[error("{message}")]
    Failed { message: String },
}

/// The preview pane's content for one item.
#[derive(Debug, Clone, uniffi::Record)]
pub struct Preview {
    /// Full text, cut to the provider's limit.
    pub text: Option<String>,
    /// An image file to show.
    pub image_path: Option<String>,
    /// Information rows, in order.
    pub details: Vec<Detail>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct Detail {
    pub label: String,
    pub value: DetailValue,
}

/// A detail's value; format numbers, sizes and dates for the user's locale.
#[derive(Debug, Clone, uniffi::Enum)]
pub enum DetailValue {
    Text {
        text: String,
    },
    Number {
        value: u64,
    },
    /// A size in bytes (`ByteCountFormatter`).
    Bytes {
        count: u64,
    },
    /// Unix time in milliseconds.
    Date {
        unix_ms: u64,
    },
    /// An app: its name, and bundle id for its icon when known.
    App {
        name: String,
        bundle_id: Option<String>,
    },
}
