//! Parser for script command metadata.
//!
//! A script command is any executable with `@blazer.<key> <value>` lines in
//! its leading comments (`#`, `//`, `--` or `;`). Keys are case-insensitive,
//! values are trimmed and unknown keys are ignored, so new keys can be added
//! without breaking older scripts.

use serde::Deserialize;

use crate::model::{ArgumentKind, Choice};

const PREFIX: &str = "@blazer.";
const COMMENT_MARKERS: [&str; 4] = ["#", "//", "--", ";"];
const MAX_ARGUMENTS: usize = 3;

#[derive(Debug, Clone, PartialEq)]
pub struct ScriptCommand {
    pub title: String,
    pub mode: Mode,
    pub package: Option<String>,
    pub icon: Option<String>,
    pub current_directory: Option<String>,
    pub needs_confirmation: bool,
    pub description: Option<String>,
    pub arguments: Vec<ArgumentSpec>,
}

/// How the script's output is presented.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// All output, in its own view.
    FullOutput,
    /// The last line, in a toast.
    Compact,
    /// The window closes; the last line shows in a HUD.
    Silent,
    /// The first line, shown on the item and refreshed periodically.
    Inline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgumentSpec {
    pub placeholder: String,
    pub optional: bool,
    pub percent_encoded: bool,
    pub kind: ArgumentKind,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MetadataError {
    #[error("not a script command (no @blazer.title)")]
    NotAScriptCommand,
    #[error("missing @blazer.mode")]
    MissingMode,
    #[error("unknown mode `{0}`")]
    UnknownMode(String),
    #[error("unsupported schema version `{0}`")]
    UnsupportedSchema(String),
    #[error("not for macOS (platform `{0}`)")]
    UnsupportedPlatform(String),
    #[error("argument {index}: {reason}")]
    InvalidArgument { index: usize, reason: String },
}

/// Parse the metadata of a script's source.
pub fn parse(source: &str) -> Result<ScriptCommand, MetadataError> {
    let mut title = None;
    let mut mode = None;
    let mut refresh_time = None;
    let mut command = ScriptCommand {
        title: String::new(),
        mode: Mode::Compact,
        package: None,
        icon: None,
        current_directory: None,
        needs_confirmation: false,
        description: None,
        arguments: Vec::new(),
    };
    let mut arguments: [Option<ArgumentSpec>; MAX_ARGUMENTS] = Default::default();

    for (key, value) in source.lines().filter_map(entry) {
        let value = value.to_owned();
        match key.to_ascii_lowercase().as_str() {
            "schemaversion" if value != "1" => return Err(MetadataError::UnsupportedSchema(value)),
            "title" => title = Some(value),
            "mode" => mode = Some(value),
            "refreshtime" => refresh_time = Some(value),
            "package" => command.package = Some(value),
            "icon" => command.icon = Some(value),
            "currentdirectorypath" => command.current_directory = Some(value),
            "needsconfirmation" => command.needs_confirmation = value.eq_ignore_ascii_case("true"),
            "description" => command.description = Some(value),
            "platform" if !value.eq_ignore_ascii_case("macos") => {
                return Err(MetadataError::UnsupportedPlatform(value));
            }
            other => {
                if let Some(slot) = argument_slot(other) {
                    arguments[slot] = Some(parse_argument(slot + 1, &value)?);
                }
            }
        }
    }

    command.title = title
        .filter(|t| !t.is_empty())
        .ok_or(MetadataError::NotAScriptCommand)?;
    command.mode = parse_mode(
        mode.as_deref().ok_or(MetadataError::MissingMode)?,
        refresh_time.is_some(),
    )?;
    command.arguments = arguments.into_iter().flatten().collect();
    Ok(command)
}

/// `(key, value)` of a metadata comment line.
fn entry(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start();
    let body = COMMENT_MARKERS.iter().find_map(|m| line.strip_prefix(m))?;
    let rest = body.trim_start().strip_prefix(PREFIX)?;
    let key_end = rest
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(rest.len());
    let (key, value) = rest.split_at(key_end);
    (!key.is_empty()).then(|| (key, value.trim()))
}

/// `argument1..3` → slot `0..3`.
fn argument_slot(key: &str) -> Option<usize> {
    let n: usize = key.strip_prefix("argument")?.parse().ok()?;
    (1..=MAX_ARGUMENTS).contains(&n).then(|| n - 1)
}

fn parse_mode(text: &str, has_refresh_time: bool) -> Result<Mode, MetadataError> {
    let mode = match text.to_ascii_lowercase().as_str() {
        "fulloutput" => Mode::FullOutput,
        "silent" => Mode::Silent,
        "inline" if has_refresh_time => Mode::Inline,
        // Inline output needs a refresh time; without one it behaves as compact.
        "compact" | "inline" => Mode::Compact,
        _ => return Err(MetadataError::UnknownMode(text.to_owned())),
    };
    Ok(mode)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawArgument {
    #[serde(rename = "type")]
    kind: String,
    placeholder: String,
    #[serde(default)]
    optional: bool,
    #[serde(default)]
    percent_encoded: bool,
    /// Deprecated spelling of `"type": "password"`.
    #[serde(default)]
    secure: bool,
    #[serde(default)]
    data: Vec<RawChoice>,
}

#[derive(Deserialize)]
struct RawChoice {
    title: String,
    value: String,
}

fn parse_argument(index: usize, json: &str) -> Result<ArgumentSpec, MetadataError> {
    let invalid = |reason: String| MetadataError::InvalidArgument { index, reason };
    let raw: RawArgument = serde_json::from_str(json).map_err(|e| invalid(e.to_string()))?;
    let kind = match raw.kind.to_ascii_lowercase().as_str() {
        "text" if raw.secure => ArgumentKind::Password,
        "text" => ArgumentKind::Text,
        "password" => ArgumentKind::Password,
        "dropdown" if raw.data.is_empty() => return Err(invalid("dropdown without data".into())),
        "dropdown" => ArgumentKind::Dropdown {
            choices: raw
                .data
                .into_iter()
                .map(|c| Choice {
                    title: c.title,
                    value: c.value,
                })
                .collect(),
        },
        other => return Err(invalid(format!("unknown type `{other}`"))),
    };
    Ok(ArgumentSpec {
        placeholder: raw.placeholder,
        optional: raw.optional,
        percent_encoded: raw.percent_encoded,
        kind,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> ScriptCommand {
        let path = format!(
            "{}/tests/fixtures/scripts/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        parse(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    #[test]
    fn parses_bash_dropdown_script() {
        let c = fixture("set-volume.sh");
        assert_eq!(
            (c.title.as_str(), c.mode, c.package.as_deref()),
            ("Set Volume", Mode::Silent, Some("System"))
        );
    }

    #[test]
    fn parses_dropdown_choices() {
        let c = fixture("set-volume.sh");
        assert!(
            matches!(&c.arguments[0].kind, ArgumentKind::Dropdown { choices } if choices.len() == 3)
        );
    }

    #[test]
    fn parses_slash_comment_markers() {
        assert_eq!(fixture("make-table.js").arguments.len(), 2);
    }

    #[test]
    fn inline_without_refresh_time_is_compact() {
        assert_eq!(fixture("title-case.py").mode, Mode::Compact);
    }

    #[test]
    fn parses_applescript() {
        assert_eq!(
            fixture("paste-plain.applescript").icon.as_deref(),
            Some("📋")
        );
    }

    #[test]
    fn keys_are_case_insensitive() {
        let c = parse("# @blazer.title T\n# @blazer.mode compact\n# @blazer.package P").unwrap();
        assert_eq!(c.package.as_deref(), Some("P"));
    }

    #[test]
    fn missing_title_is_not_a_script_command() {
        assert_eq!(
            parse("#!/bin/bash\necho hi"),
            Err(MetadataError::NotAScriptCommand)
        );
    }

    #[test]
    fn missing_mode_is_rejected() {
        assert_eq!(parse("# @blazer.title T"), Err(MetadataError::MissingMode));
    }

    #[test]
    fn windows_scripts_are_rejected() {
        let source = "# @blazer.title T\n# @blazer.mode silent\n# @blazer.platform windows";
        assert!(matches!(
            parse(source),
            Err(MetadataError::UnsupportedPlatform(_))
        ));
    }

    #[test]
    fn secure_text_is_password() {
        let source = "# @blazer.title T\n# @blazer.mode silent\n# @blazer.argument1 {\"type\":\"text\",\"placeholder\":\"p\",\"secure\":true}";
        assert_eq!(
            parse(source).unwrap().arguments[0].kind,
            ArgumentKind::Password
        );
    }

    #[test]
    fn metadata_outside_comments_is_ignored() {
        assert_eq!(
            parse("echo \"@blazer.title Nope\""),
            Err(MetadataError::NotAScriptCommand)
        );
    }
}
