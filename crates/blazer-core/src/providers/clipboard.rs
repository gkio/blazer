//! Clipboard history as a scoped provider ("Clipboard History").
//!
//! Reads the store's published index, so listing and searching never touch
//! the disk. Browsing shows pinned clips first, then the most recent.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::clipboard::{ClipIndex, ClipboardStore, ID, Kind};
use crate::color::Rgba;
use crate::config::{ClipboardConfig, ClipboardPreviewConfig, ClipboardSearch};
use crate::model::{Accessory, Action, Detail, DetailValue, Effect, Icon, Item, Outcome, Preview};
use crate::provider::{
    Host, Placement, Provider, ProviderError, ProviderInfo, Scope, Sink, Snapshot,
};
use crate::query::{Haystack, Match, Query, Tier};
use crate::text::format_bytes;

const PASTE: &str = "paste";
const COPY: &str = "copy";
const PASTE_PLAIN: &str = "paste-plain";
const PASTE_HEX: &str = "paste-hex";
const PASTE_RGB: &str = "paste-rgb";
const PASTE_HSL: &str = "paste-hsl";
const PASTE_PATHS: &str = "paste-paths";
const OPEN_LINK: &str = "open-link";
const PIN: &str = "pin";
const UNPIN: &str = "unpin";
const DELETE: &str = "delete";
const CLEAR: &str = "clear";
/// Reached only through the `Confirm` effect `CLEAR` returns.
const CLEAR_CONFIRMED: &str = "clear-confirmed";
const PASTE_TITLE: &str = "Paste";
const CLEAR_TITLE: &str = "Clear History";

/// How clips are labelled; from the config.
struct Look {
    search: ClipboardSearch,
    text: String,
    link: String,
    image: String,
    files: String,
    color: String,
    pinned: String,
    text_icon: String,
    link_icon: String,
    preview: ClipboardPreviewConfig,
    image_title_format: String,
}

/// `format` with `{label}`, `{width}` and `{height}` filled in.
fn dimensions(format: &str, label: &str, (width, height): (u32, u32)) -> String {
    format
        .replace("{label}", label)
        .replace("{width}", &width.to_string())
        .replace("{height}", &height.to_string())
}

impl Look {
    fn label(&self, kind: Kind) -> &str {
        match kind {
            Kind::Text => &self.text,
            Kind::Link => &self.link,
            Kind::Image => &self.image,
            Kind::Files => &self.files,
            Kind::Color => &self.color,
        }
    }
}

struct View {
    index: Arc<ClipIndex>,
    look: Arc<Look>,
}

impl Snapshot for View {
    fn search(&self, query: &Query, sink: &mut Sink<'_>) {
        let count = self.index.entries.len();
        for (local, entry) in (0u32..).zip(&self.index.entries) {
            let matched = match self.look.search {
                ClipboardSearch::Fuzzy => sink.score(query, &entry.fields),
                ClipboardSearch::Substring => {
                    contains_words(query, &entry.fields[0].0, recency(local, count))
                }
            };
            if let Some(matched) = matched {
                sink.push(local, matched, Placement::Ranked);
            }
        }
    }

    fn browse(&self, sink: &mut Sink<'_>) {
        for local in (0u32..).take(self.index.entries.len()) {
            sink.list(local);
        }
    }

    fn key(&self, local: u32) -> &str {
        &self.index.entries[local as usize].key
    }

    fn resolve(&self, local: u32) -> Option<Item> {
        let entry = self.index.entries.get(local as usize)?;
        let look = &self.look;
        let preview = || entry.preview.as_ref().map(|p| p.display().to_string());
        let icon = match entry.kind {
            Kind::Image => preview().map(|path| Icon::Image { path }),
            Kind::Files => preview().map(|path| Icon::File { path }),
            Kind::Color => entry.color.map(swatch),
            Kind::Link | Kind::Text => None,
        }
        .unwrap_or_else(|| {
            Icon::from_spec(if entry.kind == Kind::Link {
                &look.link_icon
            } else {
                &look.text_icon
            })
        });
        let mut accessories = Vec::new();
        if entry.pinned {
            accessories.push(Accessory::Tag {
                text: look.pinned.clone(),
            });
        }
        if matches!(entry.kind, Kind::Image | Kind::Files) {
            accessories.push(Accessory::Text {
                text: format_bytes(entry.bytes),
            });
        }
        Some(Item {
            key: entry.key.clone(),
            title: match (entry.title.is_empty(), entry.dimensions) {
                (false, _) => entry.title.clone(),
                (true, Some(size)) => {
                    dimensions(&look.image_title_format, look.label(entry.kind), size)
                }
                (true, None) => look.label(entry.kind).to_owned(),
            },
            subtitle: entry.source_name.clone(),
            icon,
            kind: look.label(entry.kind).to_owned(),
            accessories,
            primary_action: PASTE_TITLE.to_owned(),
            arguments: Vec::new(),
        })
    }
}

pub struct ClipboardProvider {
    info: ProviderInfo,
    store: Arc<ClipboardStore>,
    look: Arc<Look>,
    host: Arc<dyn Host>,
}

impl ClipboardProvider {
    pub fn new(config: &ClipboardConfig, store: Arc<ClipboardStore>, host: Arc<dyn Host>) -> Self {
        Self {
            info: ProviderInfo {
                id: ID,
                weight: config.weight,
                section_title: config.section_title.clone(),
                // Clips are ordered by recency, not by usage history.
                ephemeral: true,
                hotkey_action: None,
                scope: Some(Scope {
                    title: config.title.clone(),
                    placeholder: config.placeholder.clone(),
                    icon: Icon::from_spec(&config.icon),
                    in_root: config.in_root,
                    layout: config.layout,
                    recents: 0,
                    keep_open: config.keep_open,
                }),
            },
            store,
            look: Arc::new(Look {
                search: config.search_mode,
                text: config.text_label.clone(),
                link: config.link_label.clone(),
                image: config.image_label.clone(),
                files: config.files_label.clone(),
                color: config.color_label.clone(),
                pinned: config.pinned_label.clone(),
                text_icon: config.text_icon.clone(),
                link_icon: config.link_icon.clone(),
                preview: config.preview.clone(),
                image_title_format: config.image_title_format.clone(),
            }),
            host,
        }
    }

    /// The colour of colour clip `id`, from the published index.
    fn color(&self, id: &str) -> Option<Rgba> {
        let id: u64 = id.parse().ok()?;
        self.store
            .index()
            .entries
            .iter()
            .find(|e| e.id == id)?
            .color
    }

    fn changed(&self) -> Outcome {
        self.host.invalidated();
        Outcome::stay(Vec::new())
    }
}

impl Provider for ClipboardProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        Arc::new(View {
            index: self.store.index(),
            look: Arc::clone(&self.look),
        })
    }

    fn actions(&self, id: &str) -> Option<Vec<Action>> {
        let id: u64 = id.parse().ok()?;
        let index = self.store.index();
        let entry = index.entries.iter().find(|e| e.id == id)?;
        let mut actions = vec![
            Action::new(PASTE, PASTE_TITLE, "doc.on.clipboard"),
            Action::new(COPY, "Copy to Clipboard", "doc.on.doc"),
        ];
        match entry.kind {
            Kind::Color => actions.extend([
                Action::new(PASTE_HEX, "Paste as HEX", "number"),
                Action::new(PASTE_RGB, "Paste as RGB", "paintpalette"),
                Action::new(PASTE_HSL, "Paste as HSL", "circle.lefthalf.filled"),
            ]),
            Kind::Link => actions.push(Action::new(OPEN_LINK, "Open Link", "safari")),
            Kind::Files => {
                actions.push(Action::new(PASTE_PATHS, "Paste as Paths", "text.alignleft"));
            }
            Kind::Text | Kind::Image => {}
        }
        if entry.has_plain_text && entry.kind != Kind::Files {
            actions.push(Action::new(
                PASTE_PLAIN,
                "Paste as Plain Text",
                "textformat",
            ));
        }
        actions.push(if entry.pinned {
            Action::new(UNPIN, "Unpin", "pin.slash")
        } else {
            Action::new(PIN, "Pin", "pin")
        });
        actions.push(Action::new(DELETE, "Delete", "trash"));
        actions.push(Action::new(CLEAR, CLEAR_TITLE, "trash.slash"));
        Some(actions)
    }

    fn preview(&self, id: &str) -> Option<Preview> {
        let look = &self.look;
        let labels = &look.preview;
        let clip = self.store.details(id.parse().ok()?, labels.max_chars)?;
        let source = clip
            .source_name
            .clone()
            .or_else(|| clip.source_app.clone())
            .map(|name| DetailValue::App {
                name,
                bundle_id: clip.source_app.clone(),
            });
        let (characters, words) = clip.counts.unzip();
        let size = matches!(clip.kind, Kind::Image | Kind::Files).then_some(clip.bytes);
        let color = self.color(id);
        let format = |f: fn(Rgba) -> String| color.map(|c| DetailValue::Text(f(c)));
        let rows = [
            (&labels.source, source),
            (
                &labels.kind,
                Some(DetailValue::Text(look.label(clip.kind).to_owned())),
            ),
            (&labels.characters, characters.map(DetailValue::Number)),
            (&labels.words, words.map(DetailValue::Number)),
            (
                &labels.dimensions,
                clip.dimensions
                    .map(|size| DetailValue::Text(dimensions(&labels.dimensions_format, "", size))),
            ),
            (&labels.size, size.map(DetailValue::Bytes)),
            (&labels.hex, format(Rgba::hex)),
            (&labels.rgb, format(Rgba::rgb)),
            (&labels.hsl, format(Rgba::hsl)),
            (&labels.copies, Some(DetailValue::Number(clip.copies))),
            (
                &labels.last_copied,
                Some(DetailValue::Date(clip.last_copied)),
            ),
        ];
        Some(Preview {
            text: clip.text,
            image: clip.image.map(|path| path.display().to_string()),
            details: rows
                .into_iter()
                .filter(|(label, _)| !label.is_empty())
                .filter_map(|(label, value)| {
                    Some(Detail {
                        label: label.clone(),
                        value: value?,
                    })
                })
                .collect(),
        })
    }

    fn activate(&self, id: &str, action: &str, _: &[String]) -> Result<Outcome, ProviderError> {
        let unknown = || ProviderError::UnknownItem(format!("{ID}:{id}"));
        let clip: u64 = id.parse().map_err(|_| unknown())?;
        match action {
            PASTE | COPY | PASTE_PLAIN => {
                let content = self
                    .store
                    .contents(clip, action == PASTE_PLAIN)
                    .ok_or_else(unknown)?;
                self.store.touch(clip, now());
                self.host.invalidated();
                let effect = if action == COPY {
                    Effect::Copy { content }
                } else {
                    Effect::Paste { content }
                };
                Ok(Outcome::dismiss(vec![effect]))
            }
            PASTE_HEX | PASTE_RGB | PASTE_HSL => {
                let color = self.color(id).ok_or_else(unknown)?;
                let text = match action {
                    PASTE_HEX => color.hex(),
                    PASTE_RGB => color.rgb(),
                    _ => color.hsl(),
                };
                self.store.touch(clip, now());
                self.host.invalidated();
                Ok(Outcome::dismiss(vec![Effect::paste_text(text)]))
            }
            PASTE_PATHS => {
                // The files' paths, one per line, as plain text (a terminal
                // gets paths it can use; Finder's copy pastes the files).
                let paths = self
                    .store
                    .details(clip, usize::MAX)
                    .filter(|c| c.kind == Kind::Files)
                    .and_then(|c| c.text)
                    .ok_or_else(unknown)?;
                self.store.touch(clip, now());
                self.host.invalidated();
                Ok(Outcome::dismiss(vec![Effect::paste_text(paths)]))
            }
            OPEN_LINK => {
                let url = self
                    .store
                    .details(clip, usize::MAX)
                    .filter(|c| c.kind == Kind::Link)
                    .and_then(|c| c.text)
                    .ok_or_else(unknown)?;
                Ok(Outcome::dismiss(vec![Effect::Open {
                    target: url.trim().to_owned(),
                    app: None,
                }]))
            }
            PIN | UNPIN => {
                if !self.store.set_pinned(clip, action == PIN, now()) {
                    return Err(unknown());
                }
                Ok(self.changed())
            }
            DELETE => {
                if !self.store.delete(clip) {
                    return Err(unknown());
                }
                Ok(self.changed())
            }
            CLEAR => Ok(Outcome::stay(vec![Effect::Confirm {
                key: format!("{ID}:{id}"),
                action_id: CLEAR_CONFIRMED.to_owned(),
                item_title: self
                    .info
                    .scope
                    .as_ref()
                    .map_or_else(String::new, |s| s.title.clone()),
                action_title: CLEAR_TITLE.to_owned(),
            }])),
            CLEAR_CONFIRMED => {
                self.store.clear_unpinned();
                Ok(self.changed())
            }
            other => Err(ProviderError::UnknownAction(other.to_owned())),
        }
    }
}

/// Every word of `query` appears in `haystack`. Exact and prefix matches
/// rank above the rest; `score` (recency) orders equal tiers.
fn contains_words(query: &Query, haystack: &Haystack, score: f32) -> Option<Match> {
    let text = haystack.folded();
    if !query
        .folded
        .split_whitespace()
        .all(|word| text.contains(word))
    {
        return None;
    }
    let tier = if text == query.folded {
        Tier::Exact
    } else if text.starts_with(query.folded.as_str()) {
        Tier::Prefix
    } else {
        Tier::Substring
    };
    // Length is a tiebreak for fuzzy matches; recency already orders these.
    Some(Match {
        tier,
        score,
        length: 0,
    })
}

fn swatch(color: Rgba) -> Icon {
    let Rgba {
        red,
        green,
        blue,
        alpha,
    } = color;
    Icon::Color {
        red,
        green,
        blue,
        alpha,
    }
}

/// Position in the history as a score in `(0, 1]`: newest is highest.
#[expect(
    clippy::cast_precision_loss,
    reason = "history positions stay far below 2^24"
)]
fn recency(local: u32, count: usize) -> f32 {
    1.0 - local as f32 / (count.max(1) as f32 + 1.0)
}

/// Unix milliseconds.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}
