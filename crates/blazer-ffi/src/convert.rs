//! Conversions from `blazer-core` types to the records Swift sees.

use blazer_core::config::{Config, ConfigError};
use blazer_core::shortcut;

use crate::types::{Appearance, Behavior, EngineError, HyperKey, Modifiers, Settings, Shortcut};

impl From<shortcut::Shortcut> for Shortcut {
    fn from(s: shortcut::Shortcut) -> Self {
        let m = s.modifiers;
        Self {
            key_code: s.key.key_code,
            modifiers: Modifiers {
                command: m.command,
                option: m.option,
                control: m.control,
                shift: m.shift,
            },
        }
    }
}

impl TryFrom<Shortcut> for shortcut::Shortcut {
    type Error = EngineError;

    fn try_from(s: Shortcut) -> Result<Self, Self::Error> {
        let key = shortcut::Key::from_code(s.key_code).ok_or_else(|| EngineError::Config {
            message: format!("unsupported key code {}", s.key_code),
        })?;
        let m = s.modifiers;
        Ok(Self {
            key,
            modifiers: shortcut::Modifiers {
                command: m.command,
                option: m.option,
                control: m.control,
                shift: m.shift,
            },
        })
    }
}

impl From<ConfigError> for EngineError {
    fn from(e: ConfigError) -> Self {
        Self::Config {
            message: e.to_string(),
        }
    }
}

pub fn settings(config: &Config) -> Result<Settings, EngineError> {
    let hyper = config.hyper_key()?;
    let a = &config.appearance;
    Ok(Settings {
        launcher_shortcut: config.launcher_shortcut()?.map(Into::into),
        hyper_key: HyperKey {
            enabled: hyper.enabled,
            source_usage: hyper.source.hidutil_usage().unwrap_or_default(),
            proxy_usage: hyper.proxy.hidutil_usage().unwrap_or_default(),
            proxy_key_code: hyper.proxy.key_code,
            include_shift: hyper.include_shift,
        },
        appearance: Appearance {
            glass_style: a.glass_style.clone(),
            corner_radius: a.corner_radius,
            window_width: a.window_width,
            window_top_ratio: a.window_top_ratio,
            max_visible_rows: a.max_visible_rows,
            search_bar_height: a.search_bar_height,
            search_padding_x: a.search_padding_x,
            search_icon_symbol: a.search_icon_symbol.clone(),
            search_text_style: a.search_text_style.clone(),
            placeholder: a.placeholder.clone(),
            row_height: a.row_height,
            subtitle_row_height: a.subtitle_row_height,
            row_icon_size: a.row_icon_size,
            title_text_style: a.title_text_style.clone(),
            subtitle_text_style: a.subtitle_text_style.clone(),
            accessory_text_style: a.accessory_text_style.clone(),
            selected_symbol: a.selected_symbol.clone(),
            hyper_glyph: a.hyper_glyph.clone(),
            animation_seconds: a.animation_seconds,
            hud_seconds: a.hud_seconds,
            hud_bottom_ratio: a.hud_bottom_ratio,
        },
        behavior: Behavior {
            compact: config.behavior.compact,
            hide_on_blur: config.behavior.hide_on_blur,
            show_menu_bar_icon: config.behavior.show_menu_bar_icon,
        },
    })
}

// ---- Engine results and outcomes -------------------------------------------

use blazer_core::model as core;

use crate::types::{
    Accessory, Action, Argument, ArgumentKind, Choice, Detail, DetailValue, Effect, HotkeyBinding,
    Icon, Item, Outcome, Preview, Representation, RepresentationData, ScopeLayout, ToastStyle,
};

impl From<blazer_core::EngineError> for EngineError {
    fn from(e: blazer_core::EngineError) -> Self {
        use blazer_core::EngineError as E;
        match e {
            E::UnknownItem(key)
            | E::Provider(blazer_core::provider::ProviderError::UnknownItem(key)) => {
                Self::UnknownItem { key }
            }
            E::ShortcutTaken { key } => Self::ShortcutTaken { key },
            E::Config(e) => e.into(),
            // Requests the configuration does not allow (a hotkey on a
            // calculator answer, an action an item lacks).
            e @ (E::NoHotkeys { .. } | E::Provider(_)) => Self::Config {
                message: e.to_string(),
            },
        }
    }
}

impl From<core::Item> for Item {
    fn from(i: core::Item) -> Self {
        Self {
            key: i.key,
            title: i.title,
            subtitle: i.subtitle,
            icon: i.icon.into(),
            kind: i.kind,
            accessories: i.accessories.into_iter().map(Into::into).collect(),
            primary_action: i.primary_action,
            arguments: i.arguments.into_iter().map(Into::into).collect(),
        }
    }
}

impl From<core::Icon> for Icon {
    fn from(i: core::Icon) -> Self {
        match i {
            core::Icon::File { path } => Self::File { path },
            core::Icon::Image { path } => Self::Image { path },
            core::Icon::Symbol { name } => Self::Symbol { name },
            core::Icon::Emoji { text } => Self::Emoji { text },
            core::Icon::Url { url } => Self::Url { url },
            core::Icon::Bundled { name } => Self::Bundled { name },
            core::Icon::Layout {
                x,
                y,
                width,
                height,
            } => Self::Layout {
                x,
                y,
                width,
                height,
            },
            core::Icon::Color {
                red,
                green,
                blue,
                alpha,
            } => Self::Color {
                red,
                green,
                blue,
                alpha,
            },
        }
    }
}

impl From<core::Accessory> for Accessory {
    fn from(a: core::Accessory) -> Self {
        match a {
            core::Accessory::Text { text } => Self::Text { text },
            core::Accessory::Tag { text } => Self::Tag { text },
            core::Accessory::Hotkey { shortcut } => Self::Hotkey {
                shortcut: shortcut.into(),
            },
        }
    }
}

impl From<core::Argument> for Argument {
    fn from(a: core::Argument) -> Self {
        let kind = match a.kind {
            core::ArgumentKind::Text => ArgumentKind::Text,
            core::ArgumentKind::Password => ArgumentKind::Password,
            core::ArgumentKind::Dropdown { choices } => ArgumentKind::Dropdown {
                choices: choices
                    .into_iter()
                    .map(|c| Choice {
                        title: c.title,
                        value: c.value,
                    })
                    .collect(),
            },
        };
        Self {
            placeholder: a.placeholder,
            required: a.required,
            kind,
        }
    }
}

impl From<core::Action> for Action {
    fn from(a: core::Action) -> Self {
        Self {
            id: a.id,
            title: a.title,
            icon: a.icon,
            shortcut: a.shortcut.map(Into::into),
        }
    }
}

impl From<core::Outcome> for Outcome {
    fn from(o: core::Outcome) -> Self {
        Self {
            effects: o.effects.into_iter().map(Into::into).collect(),
            dismiss: o.dismiss,
        }
    }
}

impl From<core::Effect> for Effect {
    fn from(e: core::Effect) -> Self {
        match e {
            core::Effect::Open { target, app } => Self::Open { target, app },
            core::Effect::LaunchApp { path, toggle } => Self::LaunchApp { path, toggle },
            core::Effect::Reveal { path } => Self::Reveal { path },
            core::Effect::Copy { content } => Self::Copy {
                content: content.into_iter().map(Into::into).collect(),
            },
            core::Effect::Paste { content } => Self::Paste {
                content: content.into_iter().map(Into::into).collect(),
            },
            core::Effect::EnterScope {
                scope,
                title,
                placeholder,
                layout,
                keep_open,
            } => Self::EnterScope {
                scope,
                title,
                placeholder,
                layout: match layout {
                    core::ScopeLayout::List => ScopeLayout::List,
                    core::ScopeLayout::Grid => ScopeLayout::Grid,
                    core::ScopeLayout::Preview => ScopeLayout::Preview,
                },
                keep_open,
            },
            core::Effect::SetQuery { text } => Self::SetQuery { text },
            core::Effect::RecordHotkey { key } => Self::RecordHotkey { key },
            core::Effect::Hud { text } => Self::Hud { text },
            core::Effect::Toast {
                style,
                title,
                message,
            } => Self::Toast {
                style: match style {
                    core::ToastStyle::Success => ToastStyle::Success,
                    core::ToastStyle::Failure => ToastStyle::Failure,
                },
                title,
                message,
            },
            core::Effect::Confirm {
                key,
                action_id,
                item_title,
                action_title,
            } => Self::Confirm {
                key,
                action_id,
                item_title,
                action_title,
            },
            core::Effect::ArrangeWindow { action } => Self::ArrangeWindow { action },
            core::Effect::ReloadConfig => Self::ReloadConfig,
            core::Effect::ShowDesktop => Self::ShowDesktop,
            core::Effect::Quit => Self::Quit,
        }
    }
}

impl From<blazer_core::HotkeyBinding> for HotkeyBinding {
    fn from(b: blazer_core::HotkeyBinding) -> Self {
        Self {
            key: b.key,
            action_id: b.action_id,
            shortcut: b.shortcut.into(),
        }
    }
}

impl From<core::Representation> for Representation {
    fn from(r: core::Representation) -> Self {
        Self {
            uti: r.uti,
            data: match r.data {
                core::RepresentationData::Text(text) => RepresentationData::Text { text },
                core::RepresentationData::File(path) => RepresentationData::File {
                    path: path.display().to_string(),
                },
            },
        }
    }
}

impl From<core::Preview> for Preview {
    fn from(p: core::Preview) -> Self {
        Self {
            text: p.text,
            image_path: p.image,
            details: p
                .details
                .into_iter()
                .map(|d| Detail {
                    label: d.label,
                    value: d.value.into(),
                })
                .collect(),
        }
    }
}

impl From<core::DetailValue> for DetailValue {
    fn from(v: core::DetailValue) -> Self {
        match v {
            core::DetailValue::Text(text) => Self::Text { text },
            core::DetailValue::Number(value) => Self::Number { value },
            core::DetailValue::Bytes(count) => Self::Bytes { count },
            core::DetailValue::Date(unix_ms) => Self::Date { unix_ms },
            core::DetailValue::App { name, bundle_id } => Self::App { name, bundle_id },
        }
    }
}
