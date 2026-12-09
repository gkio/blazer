//! Script commands: executable files with `@blazer.*`
//! metadata, discovered in the configured directories and kept fresh by a
//! file watcher. Running one never blocks the caller; results arrive through
//! [`Host::outcome`].

pub mod metadata;
pub mod run;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwap;

use self::metadata::{Mode, ScriptCommand};
use self::run::{RunResult, RunSpec};
use crate::config::ScriptsConfig;
use crate::model::{Action, Argument, Effect, Icon, Item, Outcome, ToastStyle};
use crate::provider::{Host, Placement, Provider, ProviderError, ProviderInfo, Sink, Snapshot};
use crate::query::{Haystack, Query};
use crate::refresh::{Freshness, Refresher};
use crate::text::percent_encode;
use crate::watch::{Watch, expand_home, relative_to, watch};

pub const ID: &str = "scripts";

const RUN: &str = "run";
/// Runs a `needsConfirmation` script after the user agreed. Not listed in the
/// actions: it is only reachable through the `Confirm` effect `RUN` returns.
const RUN_CONFIRMED: &str = "run-confirmed";
const REVEAL: &str = "reveal";
const RUN_TITLE: &str = "Run Script";

/// Script discovery and execution settings, resolved from the config.
#[derive(Debug, Clone)]
pub struct Settings {
    pub directories: Vec<PathBuf>,
    pub max_depth: usize,
    pub skip_extensions: Vec<String>,
    pub max_file_bytes: u64,
    pub extra_path: Vec<PathBuf>,
    pub timeout: Duration,
    pub max_output_bytes: usize,
    pub kind: String,
    pub section_title: String,
    pub default_icon: String,
    pub keyword_weight: f32,
}

impl Settings {
    pub fn from_config(config: &ScriptsConfig, keyword_weight: f32) -> Self {
        Self {
            directories: config.directories.iter().map(|d| expand_home(d)).collect(),
            max_depth: config.max_depth,
            skip_extensions: config.skip_extensions.clone(),
            max_file_bytes: config.max_file_bytes,
            extra_path: config.extra_path.iter().map(|d| expand_home(d)).collect(),
            timeout: Duration::from_secs(config.timeout_seconds),
            max_output_bytes: config.max_output_bytes,
            kind: config.kind.clone(),
            section_title: config.section_title.clone(),
            default_icon: config.icon.clone(),
            keyword_weight,
        }
    }
}

#[derive(Debug)]
struct Script {
    key: String,
    path: PathBuf,
    subtitle: String,
    icon: Icon,
    command: ScriptCommand,
    /// Title, then package name.
    fields: Box<[(Haystack, f32)]>,
}

#[derive(Debug)]
pub struct ScriptIndex {
    scripts: Vec<Script>,
    by_key: HashMap<String, u32>,
    kind: String,
}

impl ScriptIndex {
    pub fn len(&self) -> usize {
        self.scripts.len()
    }

    pub fn is_empty(&self) -> bool {
        self.scripts.is_empty()
    }

    fn get(&self, key: &str) -> Option<&Script> {
        self.by_key.get(key).map(|&i| &self.scripts[i as usize])
    }
}

impl Snapshot for ScriptIndex {
    fn search(&self, query: &Query, sink: &mut Sink<'_>) {
        for (i, script) in (0u32..).zip(&self.scripts) {
            if let Some(matched) = sink.score(query, &script.fields) {
                sink.push(i, matched, Placement::Ranked);
            }
        }
    }

    fn key(&self, local: u32) -> &str {
        &self.scripts[local as usize].key
    }

    fn resolve(&self, local: u32) -> Option<Item> {
        let s = self.scripts.get(local as usize)?;
        Some(Item {
            key: s.key.clone(),
            title: s.command.title.clone(),
            subtitle: Some(s.subtitle.clone()),
            icon: s.icon.clone(),
            kind: self.kind.clone(),
            accessories: Vec::new(),
            primary_action: RUN_TITLE.to_owned(),
            arguments: s
                .command
                .arguments
                .iter()
                .map(|a| Argument {
                    placeholder: a.placeholder.clone(),
                    required: !a.optional,
                    kind: a.kind.clone(),
                })
                .collect(),
        })
    }
}

pub struct ScriptsProvider {
    info: ProviderInfo,
    index: Arc<ArcSwap<ScriptIndex>>,
    settings: Arc<Settings>,
    host: Arc<dyn Host>,
    refresher: Refresher,
    _watch: Option<Watch>,
}

impl ScriptsProvider {
    pub fn new(settings: Settings, weight: f32, freshness: Freshness, host: Arc<dyn Host>) -> Self {
        let settings = Arc::new(settings);
        let index = Arc::new(ArcSwap::from_pointee(scan(&settings)));
        let refresh = {
            let (index, settings, host) =
                (Arc::clone(&index), Arc::clone(&settings), Arc::clone(&host));
            move || {
                index.store(Arc::new(scan(&settings)));
                host.invalidated();
            }
        };
        let refresher = Refresher::new(freshness.max_age, refresh);
        let watch = watch(&settings.directories, freshness.debounce, {
            let refresher = refresher.clone();
            move || refresher.refresh_now()
        })
        .inspect_err(|e| log::warn!("script commands will not refresh automatically: {e}"))
        .ok();
        Self {
            info: ProviderInfo {
                id: ID,
                weight,
                section_title: settings.section_title.clone(),
                ephemeral: false,
                hotkey_action: Some(RUN),
                scope: None,
            },
            index,
            settings,
            host,
            refresher,
            _watch: watch,
        }
    }

    fn start(&self, script: &Script, arguments: &[String]) -> Result<Outcome, ProviderError> {
        let values = script
            .command
            .arguments
            .iter()
            .enumerate()
            .map(|(i, spec)| {
                let value = arguments.get(i).map_or("", String::as_str);
                if value.is_empty() && !spec.optional {
                    return Err(ProviderError::Failed(format!(
                        "{} is required",
                        spec.placeholder
                    )));
                }
                Ok(if spec.percent_encoded {
                    percent_encode(value)
                } else {
                    value.to_owned()
                })
            })
            .collect::<Result<Vec<_>, _>>()?;

        let script_dir = script
            .path
            .parent()
            .unwrap_or_else(|| Path::new("/"))
            .to_owned();
        let working_dir = script.command.current_directory.as_deref().map_or_else(
            || script_dir.clone(),
            |dir| script_dir.join(expand_home(dir)),
        );
        let spec = RunSpec {
            script: script.path.clone(),
            working_dir,
            arguments: values,
            extra_path: self.settings.extra_path.clone(),
            timeout: self.settings.timeout,
            max_output_bytes: self.settings.max_output_bytes,
        };
        let (mode, title, host) = (
            script.command.mode,
            script.command.title.clone(),
            Arc::clone(&self.host),
        );
        std::thread::Builder::new()
            .name("blazer-script".into())
            .spawn(move || host.outcome(present(mode, &title, run::run(&spec))))
            .map_err(|e| ProviderError::Failed(e.to_string()))?;
        Ok(Outcome {
            effects: Vec::new(),
            dismiss: mode == Mode::Silent,
        })
    }
}

impl Provider for ScriptsProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        self.refresher.poke();
        self.index.load_full()
    }

    fn actions(&self, id: &str) -> Option<Vec<Action>> {
        self.index.load().get(&format!("{ID}:{id}"))?;
        Some(vec![
            Action::new(RUN, RUN_TITLE, "play"),
            Action::new(REVEAL, "Show in Finder", "folder"),
        ])
    }

    fn activate(
        &self,
        id: &str,
        action: &str,
        arguments: &[String],
    ) -> Result<Outcome, ProviderError> {
        let key = format!("{ID}:{id}");
        let index = self.index.load();
        let script = index
            .get(&key)
            .ok_or_else(|| ProviderError::UnknownItem(key.clone()))?;
        match action {
            RUN if script.command.needs_confirmation => Ok(Outcome {
                effects: vec![Effect::Confirm {
                    key,
                    action_id: RUN_CONFIRMED.to_owned(),
                    item_title: script.command.title.clone(),
                    action_title: RUN_TITLE.to_owned(),
                }],
                dismiss: false,
            }),
            RUN | RUN_CONFIRMED => self.start(script, arguments),
            REVEAL => Ok(Outcome::dismiss(vec![Effect::Reveal {
                path: script.path.display().to_string(),
            }])),
            other => Err(ProviderError::UnknownAction(other.to_owned())),
        }
    }
}

/// How a finished run is shown, per the script's mode.
fn present(mode: Mode, title: &str, result: std::io::Result<RunResult>) -> Outcome {
    let failure = |message: Option<String>| {
        Outcome::stay(vec![Effect::Toast {
            style: ToastStyle::Failure,
            title: title.to_owned(),
            message,
        }])
    };
    let result = match result {
        Ok(result) => result,
        Err(e) => return failure(Some(e.to_string())),
    };
    if !result.success {
        let reason = if result.timed_out {
            Some("Timed out".to_owned())
        } else {
            result.last_line().map(str::to_owned)
        };
        return failure(reason);
    }
    let effects = match mode {
        Mode::Silent => result
            .last_line()
            .map(|text| Effect::Hud {
                text: text.to_owned(),
            })
            .into_iter()
            .collect(),
        Mode::Compact | Mode::Inline => vec![Effect::Toast {
            style: ToastStyle::Success,
            title: result.last_line().unwrap_or(title).to_owned(),
            message: None,
        }],
        Mode::FullOutput => vec![Effect::Toast {
            style: ToastStyle::Success,
            title: title.to_owned(),
            message: Some(result.output.trim().to_owned()).filter(|m| !m.is_empty()),
        }],
    };
    Outcome::stay(effects)
}

/// Candidate files under `roots`: no dotfiles, templates or skipped
/// extensions, at most `max_depth` directories deep.
pub fn discover(roots: &[PathBuf], max_depth: usize, skip: &[String]) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth_left: usize, skip: &[String], out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || name.contains(".template.") {
                continue;
            }
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                if depth_left > 0 {
                    walk(&path, depth_left - 1, skip, out);
                }
            } else if !path
                .extension()
                .is_some_and(|e| skip.iter().any(|s| e.eq_ignore_ascii_case(s.as_str())))
            {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    for root in roots {
        walk(root, max_depth, skip, &mut out);
    }
    out
}

/// Build the script index from the file system.
pub fn scan(settings: &Settings) -> ScriptIndex {
    let files = discover(
        &settings.directories,
        settings.max_depth,
        &settings.skip_extensions,
    );
    let mut keys = HashSet::new();
    let mut scripts: Vec<Script> = files
        .into_iter()
        .filter_map(|path| load(path, settings))
        // The first directory wins when two define the same relative path.
        .filter(|s| keys.insert(s.key.clone()))
        .collect();
    scripts.sort_by(|a, b| {
        a.command
            .title
            .cmp(&b.command.title)
            .then_with(|| a.key.cmp(&b.key))
    });
    let by_key = (0u32..)
        .zip(&scripts)
        .map(|(i, s)| (s.key.clone(), i))
        .collect();
    ScriptIndex {
        scripts,
        by_key,
        kind: settings.kind.clone(),
    }
}

fn load(path: PathBuf, settings: &Settings) -> Option<Script> {
    if std::fs::metadata(&path).ok()?.len() > settings.max_file_bytes {
        return None;
    }
    let command = metadata::parse(&std::fs::read_to_string(&path).ok()?)
        .inspect_err(|e| log::debug!("skipping {}: {e}", path.display()))
        .ok()?;
    let relative = relative_to(&path, &settings.directories)?
        .to_string_lossy()
        .into_owned();
    let dir = path.parent()?;
    let subtitle = command.package.clone().unwrap_or_else(|| {
        dir.file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
    });
    let icon = command.icon.as_deref().map_or_else(
        || Icon::Symbol {
            name: settings.default_icon.clone(),
        },
        |icon| resolve_icon(icon, dir),
    );
    let mut fields = vec![(Haystack::new(&command.title), 1.0)];
    if !subtitle.is_empty() {
        fields.push((Haystack::new(&subtitle), settings.keyword_weight));
    }
    Some(Script {
        key: format!("{ID}:{relative}"),
        path,
        subtitle,
        icon,
        command,
        fields: fields.into_boxed_slice(),
    })
}

/// `@blazer.icon` is an emoji, an https URL, or an image path relative to
/// the script.
fn resolve_icon(icon: &str, script_dir: &Path) -> Icon {
    if icon.starts_with("https://") || icon.starts_with("http://") {
        Icon::Url {
            url: icon.to_owned(),
        }
    } else if icon.contains('/') || Path::new(icon).extension().is_some() {
        Icon::Image {
            path: script_dir.join(expand_home(icon)).display().to_string(),
        }
    } else {
        Icon::Emoji {
            text: icon.to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn settings(dir: &Path) -> Settings {
        let config = Config::from_overlay(None, "test").unwrap();
        let mut s = Settings::from_config(&config.providers.scripts, config.ranking.keyword_weight);
        s.directories = vec![dir.to_owned()];
        s
    }

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/scripts")
    }

    #[test]
    fn indexes_fixture_scripts() {
        assert_eq!(scan(&settings(&fixtures())).len(), 5);
    }

    #[test]
    fn keys_are_relative_paths() {
        let index = scan(&settings(&fixtures()));
        assert!(index.get("scripts:set-volume.sh").is_some());
    }

    #[test]
    fn subtitle_falls_back_to_directory_name() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("tools")).unwrap();
        std::fs::write(
            dir.path().join("tools/a.sh"),
            "# @blazer.title A\n# @blazer.mode silent\n",
        )
        .unwrap();
        assert_eq!(scan(&settings(dir.path())).scripts[0].subtitle, "tools");
    }

    #[test]
    fn templates_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("a.template.sh"),
            "# @blazer.title A\n# @blazer.mode silent\n",
        )
        .unwrap();
        assert!(scan(&settings(dir.path())).is_empty());
    }

    #[test]
    fn icons_resolve_by_kind() {
        let dir = Path::new("/s");
        assert_eq!(
            [
                resolve_icon("🤖", dir),
                resolve_icon("./i.png", dir),
                resolve_icon("https://x/i.png", dir)
            ],
            [
                Icon::Emoji {
                    text: "🤖".into()
                },
                Icon::Image {
                    path: "/s/./i.png".into()
                },
                Icon::Url {
                    url: "https://x/i.png".into()
                }
            ]
        );
    }

    #[test]
    fn silent_success_shows_last_line_in_hud() {
        let result = RunResult {
            success: true,
            timed_out: false,
            output: "a\nb\n".into(),
        };
        assert_eq!(
            present(Mode::Silent, "T", Ok(result)).effects,
            vec![Effect::Hud { text: "b".into() }]
        );
    }

    #[test]
    fn failure_shows_last_line_in_toast() {
        let result = RunResult {
            success: false,
            timed_out: false,
            output: "boom\n".into(),
        };
        assert!(matches!(
            &present(Mode::Compact, "T", Ok(result)).effects[0],
            Effect::Toast { style: ToastStyle::Failure, message: Some(m), .. } if m == "boom"
        ));
    }
}
