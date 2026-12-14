//! Configuration: compiled-in defaults overlaid with the user's file.
//!
//! `config/default.toml` is the single source of every default. The user's
//! file only needs the keys it changes; tables merge key by key. Unknown keys
//! are rejected so typos surface as errors instead of silently doing nothing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::shortcut::{Key, ParseShortcutError, Shortcut};

const DEFAULTS: &str = include_str!("../../../config/default.toml");

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("cannot read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid TOML in {origin}: {source}")]
    Syntax {
        origin: String,
        source: Box<toml::de::Error>,
    },
    #[error("invalid configuration: {0}")]
    Invalid(Box<toml::de::Error>),
    #[error("invalid shortcut `{text}` for {field}: {source}")]
    Shortcut {
        field: String,
        text: String,
        source: ParseShortcutError,
    },
    #[error("unknown key `{name}` for {field}")]
    Key { field: &'static str, name: String },
    #[error("cannot edit {path}: {source}")]
    Edit {
        path: PathBuf,
        source: Box<toml_edit::TomlError>,
    },
    #[error("invalid clipboard ignore pattern: {0}")]
    Pattern(Box<regex::Error>),
    #[error("cannot write {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub launcher_shortcut: Option<String>,
    pub hyper_key: HyperKeyConfig,
    pub behavior: BehaviorConfig,
    pub appearance: AppearanceConfig,
    pub search: SearchConfig,
    pub ranking: RankingConfig,
    pub placeholders: PlaceholdersConfig,
    pub providers: ProvidersConfig,
    /// Item key → shortcut text.
    #[serde(default)]
    pub hotkeys: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HyperKeyConfig {
    pub enabled: bool,
    pub source: String,
    pub proxy: String,
    pub include_shift: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BehaviorConfig {
    pub compact: bool,
    pub hide_on_blur: bool,
    pub show_menu_bar_icon: bool,
    pub config_reload_debounce_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppearanceConfig {
    pub glass_style: String,
    pub corner_radius: f64,
    pub window_width: f64,
    pub window_top_ratio: f64,
    pub max_visible_rows: u32,
    pub search_bar_height: f64,
    pub search_padding_x: f64,
    pub search_icon_symbol: String,
    pub search_text_style: String,
    pub placeholder: String,
    pub row_height: f64,
    pub subtitle_row_height: f64,
    pub row_icon_size: f64,
    pub title_text_style: String,
    pub subtitle_text_style: String,
    pub accessory_text_style: String,
    pub selected_symbol: String,
    pub hyper_glyph: String,
    pub animation_seconds: f64,
    pub hud_seconds: f64,
    pub hud_bottom_ratio: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchConfig {
    pub max_results: usize,
    pub scope_max_results: usize,
    pub group_by_provider: bool,
    pub top_hit_title: String,
    pub results_title: String,
    pub recents_title: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaceholdersConfig {
    pub date_format: String,
    pub time_format: String,
    pub datetime_format: String,
    pub day_format: String,
}

impl PlaceholdersConfig {
    pub fn date_formats(&self) -> crate::placeholders::DateFormats {
        crate::placeholders::DateFormats {
            date: self.date_format.clone(),
            time: self.time_format.clone(),
            datetime: self.datetime_format.clone(),
            day: self.day_format.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RankingConfig {
    pub frecency_weight: f32,
    pub frecency_half_life_days: f32,
    pub frecency_saturation: f32,
    pub frecency_write_delay_ms: u64,
    pub keyword_weight: f32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvidersConfig {
    pub apps: AppsConfig,
    pub calculator: CalculatorConfig,
    pub scripts: ScriptsConfig,
    pub commands: CommandsConfig,
    pub glyphs: GlyphsConfig,
    pub windows: crate::windows::WindowsConfig,
    pub snippets: SnippetsConfig,
    pub clipboard: ClipboardConfig,
    pub quicklinks: QuicklinksConfig,
    pub url: UrlConfig,
    pub ports: PortsConfig,
    pub system: crate::providers::system::SystemConfig,
    /// AI Commands; none unless the user writes some.
    #[serde(default)]
    pub assistant: AssistantConfig,
    /// "work hours": working days and hours as an answer.
    #[serde(default)]
    pub work_hours: WorkHoursConfig,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppsConfig {
    pub section_title: String,
    pub weight: f32,
    pub kind: String,
    pub max_depth: usize,
    pub directories: Vec<String>,
    pub extra: Vec<String>,
    pub exclude: Vec<String>,
    pub ignored_id_segments: Vec<String>,
    pub watch_debounce_ms: u64,
    pub rescan_after_seconds: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalculatorConfig {
    pub section_title: String,
    pub weight: f32,
    pub kind: String,
    pub icon: String,
    pub timeout_ms: u64,
    pub aliases: BTreeMap<String, String>,
    pub currency: CurrencyConfig,
    pub dates: DatesConfig,
}

/// Currency conversion through downloaded exchange rates.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CurrencyConfig {
    pub enabled: bool,
    /// Rates older than this are fetched again (still used until then).
    pub max_age_hours: u64,
    /// After a fetch that brought nothing, wait this long before the next.
    pub retry_after_minutes: u64,
    /// Decimal places of a converted amount.
    pub decimals: usize,
    /// ISO code a bare amount ("10 usd") is converted to; empty: none.
    pub default: String,
}

/// Date maths and time zones.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatesConfig {
    pub enabled: bool,
    /// strftime patterns (jiff): a date, a time of day, a weekday.
    pub date_format: String,
    pub time_format: String,
    /// Names for zones the IANA database has no city for, or abbreviations,
    /// lowercase: `pst = "America/Los_Angeles"`.
    pub zones: BTreeMap<String, String>,
}

/// Emoji & Symbols picker.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlyphsConfig {
    pub weight: f32,
    pub section_title: String,
    pub title: String,
    pub placeholder: String,
    pub icon: String,
    pub in_root: bool,
    pub layout: crate::model::ScopeLayout,
    /// Running an item keeps the launcher open in this view.
    pub keep_open: bool,
    pub include_symbols: bool,
    pub skin_tone: u8,
    pub emoji_kind: String,
    pub symbol_kind: String,
}

/// Text expansion: where definitions live and how keywords are detected.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnippetsConfig {
    pub weight: f32,
    pub section_title: String,
    pub kind: String,
    /// Label of the keyword row in the preview pane; empty hides it.
    pub keyword_label: String,
    pub title: String,
    pub placeholder: String,
    pub icon: String,
    pub in_root: bool,
    pub layout: crate::model::ScopeLayout,
    /// Running an item keeps the launcher open in this view.
    pub keep_open: bool,
    pub directories: Vec<String>,
    pub max_depth: usize,
    pub watch_debounce_ms: u64,
    pub rescan_after_seconds: u64,
    pub word: bool,
    pub propagate_case: bool,
    pub separators: Vec<String>,
    pub history: usize,
    pub reset_keys: Vec<String>,
    pub undo_key: String,
    pub injection: InjectionConfig,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InjectionConfig {
    pub paste_threshold: u32,
    pub chunk_units: u32,
    pub key_delay_ms: u32,
    pub paste_restore_timeout_ms: u32,
    pub modifier_release_timeout_ms: u32,
    pub event_marker: i64,
}

/// How text is matched inside Clipboard History.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipboardSearch {
    /// Every typed word appears in the clip, case-insensitively.
    Substring,
    /// The launcher's fuzzy matcher.
    Fuzzy,
}

/// Clipboard history: capture rules, retention and presentation.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipboardConfig {
    pub enabled: bool,
    pub weight: f32,
    pub section_title: String,
    pub title: String,
    pub placeholder: String,
    pub icon: String,
    pub in_root: bool,
    pub layout: crate::model::ScopeLayout,
    /// Running an item keeps the launcher open in this view.
    pub keep_open: bool,
    pub capture_poll_interval_ms: u64,
    pub capture_check_delays_ms: Vec<u64>,
    pub max_items: usize,
    pub max_age_days: u64,
    pub max_item_bytes: usize,
    pub max_representation_bytes: usize,
    pub inline_capture_max_bytes: usize,
    pub inline_text_max_bytes: usize,
    pub search_mode: ClipboardSearch,
    pub search_max_chars: usize,
    pub title_max_chars: usize,
    pub captured_types: Vec<String>,
    pub plain_text_type: String,
    pub file_url_type: String,
    pub image_types: Vec<String>,
    pub dropped_types: Vec<String>,
    pub dropped_type_prefixes: Vec<String>,
    pub ignored_types: Vec<String>,
    pub dedupe_ignored_types: Vec<String>,
    pub ignored_apps: Vec<String>,
    pub ignored_patterns: Vec<String>,
    pub marker_type: String,
    pub link_schemes: Vec<String>,
    pub text_label: String,
    pub link_label: String,
    pub image_label: String,
    pub files_label: String,
    pub color_label: String,
    pub pinned_label: String,
    pub text_icon: String,
    pub link_icon: String,
    /// Title of an image clip: `{label}`, `{width}`, `{height}`.
    pub image_title_format: String,
    pub preview: ClipboardPreviewConfig,
}

/// The clipboard preview pane: text limit and information-row labels (an
/// empty label hides its row).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipboardPreviewConfig {
    pub max_chars: usize,
    pub source: String,
    pub kind: String,
    pub characters: String,
    pub words: String,
    pub dimensions: String,
    /// The dimensions row's value: `{width}`, `{height}`.
    pub dimensions_format: String,
    pub size: String,
    /// A colour clip's value in each format.
    pub hex: String,
    pub rgb: String,
    pub hsl: String,
    pub copies: String,
    pub last_copied: String,
}

/// Quicklinks: named URL, deep-link or path templates.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuicklinksConfig {
    pub weight: f32,
    pub section_title: String,
    pub kind: String,
    /// SF Symbol for links without their own icon.
    pub icon: String,
    /// Label for unnamed `{argument}`s, followed by their position.
    pub argument_label: String,
    /// Link names offered, in order, when nothing matches a query; the
    /// query becomes their argument.
    #[serde(default)]
    pub fallbacks: Vec<String>,
    #[serde(default)]
    pub links: Vec<QuicklinkConfig>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuicklinkConfig {
    pub name: String,
    /// The template: a URL, deep link or path with placeholders.
    pub link: String,
    /// Bundle id or path of the app to open it with.
    pub open_with: Option<String>,
    pub icon: Option<String>,
    /// Typing the alias, a space and text runs the link with that text as
    /// its argument ("gh serde").
    pub alias: Option<String>,
}

/// Working days and hours ("work", "work hours march").
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct WorkHoursConfig {
    pub section_title: String,
    pub kind: String,
    pub icon: String,
    pub hours_per_day: f64,
    /// Weekdays off (public holidays, vacation), as YYYY-MM-DD.
    pub holidays: Vec<String>,
}

impl Default for WorkHoursConfig {
    fn default() -> Self {
        Self {
            section_title: "Work Hours".to_owned(),
            kind: "Work Hours".to_owned(),
            icon: "clock".to_owned(),
            hours_per_day: 8.0,
            holidays: Vec::new(),
        }
    }
}

/// AI Commands: titled prompts run on the selected text.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AssistantConfig {
    pub weight: f32,
    pub section_title: String,
    pub kind: String,
    pub commands: Vec<AssistantCommandConfig>,
}

impl Default for AssistantConfig {
    fn default() -> Self {
        Self {
            weight: 1.0,
            section_title: "AI Commands".to_owned(),
            kind: "AI Command".to_owned(),
            commands: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssistantCommandConfig {
    /// What the row and the answer card show.
    pub title: String,
    /// Sent to the assistant, never shown. `{selection}` is replaced by the
    /// selected text; without it the selection follows the prompt.
    pub prompt: String,
    /// `bundled:<name>`, `file:<path>` or an SF Symbol; a sparkle by default.
    pub icon: Option<String>,
    /// ⌥↩ on the answer replaces the selection with it (fix grammar...).
    #[serde(default)]
    pub replace: bool,
}

/// Kill Port: processes listening on network ports.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PortsConfig {
    pub weight: f32,
    pub section_title: String,
    pub title: String,
    pub placeholder: String,
    pub icon: String,
    pub in_root: bool,
    pub layout: crate::model::ScopeLayout,
    /// Running an item keeps the launcher open in this view.
    pub keep_open: bool,
    pub kind: String,
    pub refresh_after_ms: u64,
    pub include_udp: bool,
    pub confirm_kill: bool,
    pub title_format: String,
    pub subtitle_format: String,
}

/// "Open URL" for URL-shaped queries.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UrlConfig {
    pub section_title: String,
    pub kind: String,
    pub icon: String,
    /// Scheme added to a bare domain ("github.com").
    pub default_scheme: String,
    /// Scheme added to localhost and IP addresses.
    pub local_scheme: String,
    /// Schemes written without "//" ("mailto:me@example.com").
    pub opaque_schemes: Vec<String>,
}

/// Root commands that open a provider's scope.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandsConfig {
    pub section_title: String,
    pub weight: f32,
    pub kind: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptsConfig {
    pub section_title: String,
    pub weight: f32,
    pub kind: String,
    pub max_depth: usize,
    pub directories: Vec<String>,
    pub icon: String,
    pub skip_extensions: Vec<String>,
    pub max_file_bytes: u64,
    pub extra_path: Vec<String>,
    pub timeout_seconds: u64,
    pub max_output_bytes: usize,
    pub watch_debounce_ms: u64,
    pub rescan_after_seconds: u64,
}

/// The Hyper Key with its key names resolved.
#[derive(Debug, Clone, Copy)]
pub struct HyperKey {
    pub enabled: bool,
    pub source: Key,
    pub proxy: Key,
    pub include_shift: bool,
}

impl Config {
    /// Defaults overlaid with the user's file at `path`, if it exists.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let user = match std::fs::read_to_string(path) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(source) => {
                return Err(ConfigError::Read {
                    path: path.to_owned(),
                    source,
                });
            }
        };
        Self::from_overlay(user.as_deref(), &path.display().to_string())
    }

    /// Defaults overlaid with `user` TOML text.
    pub fn from_overlay(user: Option<&str>, origin: &str) -> Result<Self, ConfigError> {
        let mut table = parse(DEFAULTS, "built-in defaults")?;
        if let Some(text) = user {
            merge(&mut table, parse(text, origin)?);
        }
        let config: Self = table
            .try_into()
            .map_err(|e| ConfigError::Invalid(Box::new(e)))?;
        config.validate()?;
        Ok(config)
    }

    pub fn launcher_shortcut(&self) -> Result<Option<Shortcut>, ConfigError> {
        self.launcher_shortcut
            .as_deref()
            .map(|text| parse_shortcut("launcher_shortcut", text))
            .transpose()
    }

    pub fn hyper_key(&self) -> Result<HyperKey, ConfigError> {
        let key = |field, name: &str| {
            Key::named(name)
                .filter(|k| k.hid_usage.is_some())
                .ok_or_else(|| ConfigError::Key {
                    field,
                    name: name.to_owned(),
                })
        };
        Ok(HyperKey {
            enabled: self.hyper_key.enabled,
            source: key("hyper_key.source", &self.hyper_key.source)?,
            proxy: key("hyper_key.proxy", &self.hyper_key.proxy)?,
            include_shift: self.hyper_key.include_shift,
        })
    }

    /// Hotkeys bound to items, in key order.
    pub fn hotkeys(&self) -> Result<Vec<(String, Shortcut)>, ConfigError> {
        self.hotkeys
            .iter()
            .map(|(key, text)| {
                Ok((
                    key.clone(),
                    parse_shortcut(&format!("hotkeys.{key}"), text)?,
                ))
            })
            .collect()
    }

    fn validate(&self) -> Result<(), ConfigError> {
        let quicklinks = &self.providers.quicklinks;
        if let Some(missing) = quicklinks
            .fallbacks
            .iter()
            .find(|name| !quicklinks.links.iter().any(|l| &l.name == *name))
        {
            return Err(ConfigError::Key {
                field: "providers.quicklinks.fallbacks",
                name: missing.clone(),
            });
        }
        self.launcher_shortcut()?;
        self.hyper_key()?;
        self.hotkeys()?;
        crate::windows::Settings::from_config(&self.providers.windows).map_err(|e| {
            ConfigError::Key {
                field: e.field,
                name: e.value,
            }
        })?;
        regex::RegexSet::new(&self.providers.clipboard.ignored_patterns)
            .map_err(|e| ConfigError::Pattern(Box::new(e)))?;
        Ok(())
    }
}

/// Write `key = shortcut` (or remove it with `None`) in the `[hotkeys]` table
/// of the user's config, keeping their comments and formatting.
pub fn write_hotkey(path: &Path, key: &str, shortcut: Option<Shortcut>) -> Result<(), ConfigError> {
    // A symlinked config (dotfiles) is edited where it lives; renaming over
    // the link would replace it with a copy.
    let resolved = std::fs::canonicalize(path).ok();
    let path = resolved.as_deref().unwrap_or(path);
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(source) => {
            return Err(ConfigError::Read {
                path: path.to_owned(),
                source,
            });
        }
    };
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|source| ConfigError::Edit {
        path: path.to_owned(),
        source: Box::new(source),
    })?;
    let hotkeys = doc
        .entry("hotkeys")
        .or_insert_with(|| toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_like_mut()
        .ok_or_else(|| ConfigError::Key {
            field: "hotkeys",
            name: "hotkeys is not a table".into(),
        })?;
    match shortcut {
        Some(shortcut) => {
            hotkeys.insert(key, toml_edit::value(shortcut.to_string()));
        }
        None => {
            hotkeys.remove(key);
        }
    }
    let write_err = |source| ConfigError::Write {
        path: path.to_owned(),
        source,
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(write_err)?;
    }
    // Write to a sibling and rename, so a crash never leaves a torn config.
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, doc.to_string()).map_err(write_err)?;
    if let Ok(existing) = std::fs::metadata(path) {
        std::fs::set_permissions(&tmp, existing.permissions()).map_err(write_err)?;
    }
    std::fs::rename(&tmp, path).map_err(write_err)
}

fn parse_shortcut(field: &str, text: &str) -> Result<Shortcut, ConfigError> {
    text.parse().map_err(|source| ConfigError::Shortcut {
        field: field.to_owned(),
        text: text.to_owned(),
        source,
    })
}

fn parse(text: &str, origin: &str) -> Result<toml::Table, ConfigError> {
    text.parse().map_err(|source| ConfigError::Syntax {
        origin: origin.to_owned(),
        source: Box::new(source),
    })
}

/// Recursively overlay `top` onto `base`: tables merge, other values replace.
fn merge(base: &mut toml::Table, top: toml::Table) {
    for (key, value) in top {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(base)), toml::Value::Table(top)) => merge(base, top),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        Config::from_overlay(None, "test").unwrap();
    }

    #[test]
    fn user_overlay_replaces_only_given_keys() {
        let defaults = Config::from_overlay(None, "test").unwrap();
        let c = Config::from_overlay(Some("[appearance]\nrow_height = 99"), "test").unwrap();
        assert_eq!(
            (c.appearance.row_height, c.appearance.window_width),
            (99.0, defaults.appearance.window_width)
        );
    }

    #[test]
    fn unknown_key_is_rejected() {
        assert!(matches!(
            Config::from_overlay(Some("[appearance]\nrow_hieght = 44"), "test"),
            Err(ConfigError::Invalid(_))
        ));
    }

    #[test]
    fn invalid_hotkey_is_rejected() {
        let err = Config::from_overlay(Some("[hotkeys]\n\"apps:x\" = \"hyper+nope\""), "test")
            .unwrap_err();
        assert!(matches!(err, ConfigError::Shortcut { .. }));
    }

    #[test]
    fn write_hotkey_preserves_comments_and_round_trips() {
        let dir = std::env::temp_dir().join(format!("blazer-config-{}", std::process::id()));
        let path = dir.join("config.toml");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&path, "# mine\n[behavior]\ncompact = false\n").unwrap();
        write_hotkey(&path, "apps:com.example", Some("hyper+a".parse().unwrap())).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let config = Config::load(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(text.starts_with("# mine"));
        assert_eq!(config.hotkeys().unwrap()[0].1.to_string(), "hyper+a");
    }

    #[test]
    fn write_hotkey_edits_a_symlinked_config_in_place() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = std::env::temp_dir().join(format!("blazer-config-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join("dotfiles.toml");
        let link = dir.join("config.toml");
        std::fs::write(&real, "# mine\n").unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&real, &link).unwrap();
        write_hotkey(&link, "apps:x", Some("hyper+a".parse().unwrap())).unwrap();
        let is_link = std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink();
        let text = std::fs::read_to_string(&real).unwrap();
        let mode = std::fs::metadata(&real).unwrap().permissions().mode() & 0o777;
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(
            is_link && text.contains("hyper+a") && mode == 0o600,
            "{is_link} {mode:o} {text}"
        );
    }
}
