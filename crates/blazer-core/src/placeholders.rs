//! Dynamic placeholders, shared by snippets and quicklinks.
//!
//! ```text
//! template    := (text | "{{" | "}}" | placeholder)*
//! placeholder := "{" name (WS attr)* (WS? "|" WS? modifier)* "}"
//! attr        := ident "=" ( '"' chars '"' | bare )
//! ```
//! Names: `clipboard`, `selection`, `cursor`, `date`, `time`, `datetime`,
//! `day`, `uuid`, `argument`, `snippet`. Modifiers: `uppercase`, `lowercase`,
//! `trim`, `percent-encode`, `json-stringify`, `raw`. Anything else in braces
//! stays literal text. `{{` and `}}` are literal braces.
//!
//! A template is parsed once; rendering is a pure function of a [`Context`],
//! so expansion is cheap and fully testable.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use chrono::{DateTime, Datelike, Duration, Local, Months};

use crate::text::percent_encode;

/// Formats used when a date placeholder has no `format`, as ICU patterns.
#[derive(Debug, Clone, PartialEq)]
pub struct DateFormats {
    pub date: String,
    pub time: String,
    pub datetime: String,
    pub day: String,
}

/// What rendering may read from the outside world.
pub trait Context {
    /// Clipboard text `offset` entries back in history (0 = current).
    fn clipboard(&self, offset: usize) -> Option<String>;
    /// Text selected in the frontmost app.
    fn selection(&self) -> Option<String>;
    fn now(&self) -> DateTime<Local>;
    /// The text of the snippet called `name`, unexpanded.
    fn snippet(&self, name: &str) -> Option<String>;
    fn formats(&self) -> &DateFormats;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Clipboard,
    Selection,
    Cursor,
    Date,
    Time,
    DateTime,
    Day,
    Uuid,
    Argument,
    Snippet,
}

impl Kind {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "clipboard" => Self::Clipboard,
            "selection" => Self::Selection,
            "cursor" => Self::Cursor,
            "date" => Self::Date,
            "time" => Self::Time,
            "datetime" => Self::DateTime,
            "day" => Self::Day,
            "uuid" => Self::Uuid,
            "argument" => Self::Argument,
            "snippet" => Self::Snippet,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Modifier {
    Uppercase,
    Lowercase,
    Trim,
    PercentEncode,
    JsonStringify,
    /// Opt out of automatic encoding (quicklinks).
    Raw,
}

impl Modifier {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "uppercase" => Self::Uppercase,
            "lowercase" => Self::Lowercase,
            "trim" => Self::Trim,
            "percent-encode" => Self::PercentEncode,
            "json-stringify" => Self::JsonStringify,
            "raw" => Self::Raw,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placeholder {
    pub kind: Kind,
    pub attrs: BTreeMap<String, String>,
    pub modifiers: Vec<Modifier>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    Placeholder(Placeholder),
}

/// An input the user fills before expansion (`{argument ...}`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argument {
    /// Same-named placeholders share one value; unnamed ones are distinct.
    pub name: Option<String>,
    pub default: Option<String>,
    pub options: Vec<String>,
}

impl Argument {
    pub fn is_required(&self) -> bool {
        self.default.is_none()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Template {
    parts: Vec<Part>,
    arguments: Vec<Argument>,
}

/// Rendered output. `cursor` is the char index `{cursor}` pointed at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    pub text: String,
    pub cursor: Option<usize>,
}

/// How substituted values are encoded when no modifier says otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// Insert as-is (snippets, file paths).
    Plain,
    /// Percent-encode (URLs); `| raw` opts out.
    Url,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RenderError {
    #[error("{0} is required")]
    MissingArgument(String),
    #[error("nothing on the clipboard")]
    EmptyClipboard,
    #[error("no text is selected")]
    NoSelection,
    #[error("no snippet called `{0}`")]
    UnknownSnippet(String),
    #[error("snippet `{0}` includes itself")]
    Recursive(String),
    #[error("invalid date offset `{0}`")]
    InvalidOffset(String),
}

/// Arguments beyond this many are ignored.
pub const MAX_ARGUMENTS: usize = 3;

impl Template {
    pub fn parse(source: &str) -> Self {
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut rest = source;
        while let Some(open) = rest.find(['{', '}']) {
            text.push_str(&rest[..open]);
            rest = &rest[open..];
            if let Some(after) = rest.strip_prefix("{{").or_else(|| rest.strip_prefix("}}")) {
                text.push(rest.as_bytes()[0].into());
                rest = after;
                continue;
            }
            let parsed = rest
                .starts_with('{')
                .then(|| rest.find('}'))
                .flatten()
                .and_then(|close| Some((parse_placeholder(&rest[1..close])?, close)));
            if let Some((placeholder, close)) = parsed {
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text)));
                }
                parts.push(Part::Placeholder(placeholder));
                rest = &rest[close + 1..];
            } else {
                text.push(rest.as_bytes()[0].into());
                rest = &rest[1..];
            }
        }
        text.push_str(rest);
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        let arguments = collect_arguments(&parts);
        Self { parts, arguments }
    }

    /// The inputs to ask for, in order of first appearance.
    pub fn arguments(&self) -> &[Argument] {
        &self.arguments
    }

    pub fn uses(&self, kind: Kind) -> bool {
        self.parts
            .iter()
            .any(|p| matches!(p, Part::Placeholder(ph) if ph.kind == kind))
    }

    /// Render with `values` for [`Self::arguments`] (empty → default).
    pub fn render(
        &self,
        context: &dyn Context,
        values: &[String],
        encoding: Encoding,
    ) -> Result<Rendered, RenderError> {
        self.render_nested(context, values, encoding, &mut Vec::new())
    }

    fn render_nested(
        &self,
        context: &dyn Context,
        values: &[String],
        encoding: Encoding,
        stack: &mut Vec<String>,
    ) -> Result<Rendered, RenderError> {
        let mut out = String::new();
        let mut cursor = None;
        let mut unnamed = 0;
        for part in &self.parts {
            let placeholder = match part {
                Part::Text(text) => {
                    out.push_str(text);
                    continue;
                }
                Part::Placeholder(p) => p,
            };
            let value = match placeholder.kind {
                Kind::Cursor => {
                    cursor.get_or_insert(out.chars().count());
                    continue;
                }
                Kind::Argument => self.argument_value(placeholder, values, &mut unnamed)?,
                Kind::Clipboard => {
                    let offset = placeholder
                        .attrs
                        .get("offset")
                        .and_then(|o| o.parse().ok())
                        .unwrap_or(0);
                    context
                        .clipboard(offset)
                        .ok_or(RenderError::EmptyClipboard)?
                }
                Kind::Selection => context.selection().ok_or(RenderError::NoSelection)?,
                Kind::Uuid => uuid::Uuid::new_v4().to_string(),
                Kind::Date | Kind::Time | Kind::DateTime | Kind::Day => {
                    format_date(placeholder, context)?
                }
                Kind::Snippet => {
                    let name = placeholder.attrs.get("name").cloned().unwrap_or_default();
                    if stack.contains(&name) {
                        return Err(RenderError::Recursive(name));
                    }
                    let source = context
                        .snippet(&name)
                        .ok_or_else(|| RenderError::UnknownSnippet(name.clone()))?;
                    stack.push(name);
                    let nested = Template::parse(&source).render_nested(
                        context,
                        &[],
                        Encoding::Plain,
                        stack,
                    )?;
                    stack.pop();
                    nested.text
                }
            };
            out.push_str(&apply(value, &placeholder.modifiers, encoding));
        }
        Ok(Rendered { text: out, cursor })
    }

    fn argument_value(
        &self,
        placeholder: &Placeholder,
        values: &[String],
        unnamed: &mut usize,
    ) -> Result<String, RenderError> {
        let name = placeholder.attrs.get("name");
        let index = if let Some(name) = name {
            self.arguments
                .iter()
                .position(|a| a.name.as_ref() == Some(name))
        } else {
            let index = self
                .arguments
                .iter()
                .enumerate()
                .filter(|(_, a)| a.name.is_none())
                .nth(*unnamed)
                .map(|(i, _)| i);
            *unnamed += 1;
            index
        };
        let Some(index) = index else {
            return Ok(String::new()); // beyond MAX_ARGUMENTS
        };
        let argument = &self.arguments[index];
        match values.get(index).filter(|v| !v.is_empty()) {
            Some(value) => Ok(value.clone()),
            None => argument.default.clone().ok_or_else(|| {
                RenderError::MissingArgument(
                    argument
                        .name
                        .clone()
                        .unwrap_or_else(|| format!("argument {}", index + 1)),
                )
            }),
        }
    }
}

fn parse_placeholder(inner: &str) -> Option<Placeholder> {
    let mut segments = inner.split('|');
    let head = segments.next()?.trim();
    let (name, mut rest) = head.split_once(char::is_whitespace).unwrap_or((head, ""));
    let kind = Kind::parse(name)?;
    let mut attrs = BTreeMap::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let (key, after) = rest.split_once('=')?;
        let key = key.trim();
        if key.is_empty() || key.contains(char::is_whitespace) {
            return None;
        }
        let after = after.trim_start();
        let (value, remaining) = if let Some(quoted) = after.strip_prefix('"') {
            let end = quoted.find('"')?;
            (&quoted[..end], &quoted[end + 1..])
        } else {
            let end = after.find(char::is_whitespace).unwrap_or(after.len());
            (&after[..end], &after[end..])
        };
        attrs.insert(key.to_owned(), value.to_owned());
        rest = remaining;
    }
    let modifiers = segments
        .map(|m| Modifier::parse(m.trim()))
        .collect::<Option<Vec<_>>>()?;
    Some(Placeholder {
        kind,
        attrs,
        modifiers,
    })
}

fn collect_arguments(parts: &[Part]) -> Vec<Argument> {
    let mut arguments: Vec<Argument> = Vec::new();
    for part in parts {
        let Part::Placeholder(p) = part else { continue };
        if p.kind != Kind::Argument || arguments.len() == MAX_ARGUMENTS {
            continue;
        }
        let name = p.attrs.get("name").cloned();
        if name.is_some() && arguments.iter().any(|a| a.name == name) {
            continue;
        }
        arguments.push(Argument {
            name,
            default: p.attrs.get("default").cloned(),
            options: p.attrs.get("options").map_or_else(Vec::new, |o| {
                o.split(',').map(|s| s.trim().to_owned()).collect()
            }),
        });
    }
    arguments
}

fn apply(mut value: String, modifiers: &[Modifier], encoding: Encoding) -> String {
    let mut encoded = false;
    for modifier in modifiers {
        value = match modifier {
            Modifier::Uppercase => value.to_uppercase(),
            Modifier::Lowercase => value.to_lowercase(),
            Modifier::Trim => value.trim().to_owned(),
            Modifier::PercentEncode => {
                encoded = true;
                percent_encode(&value)
            }
            Modifier::JsonStringify => serde_json::to_string(&value).unwrap_or_default(),
            Modifier::Raw => {
                encoded = true;
                value
            }
        };
    }
    if encoding == Encoding::Url && !encoded {
        percent_encode(&value)
    } else {
        value
    }
}

fn format_date(placeholder: &Placeholder, context: &dyn Context) -> Result<String, RenderError> {
    let mut when = context.now();
    if let Some(offset) = placeholder.attrs.get("offset") {
        when = apply_offset(when, offset)?;
    }
    let formats = context.formats();
    let pattern = placeholder.attrs.get("format").map_or_else(
        || match placeholder.kind {
            Kind::Time => &formats.time,
            Kind::DateTime => &formats.datetime,
            Kind::Day => &formats.day,
            _ => &formats.date,
        },
        |f| f,
    );
    Ok(format_icu(when, pattern))
}

/// `"+2y +5M -3d +1h +30m"`: years, months, days, hours, minutes.
fn apply_offset(mut when: DateTime<Local>, offset: &str) -> Result<DateTime<Local>, RenderError> {
    let invalid = || RenderError::InvalidOffset(offset.to_owned());
    for term in offset.split_whitespace() {
        let (sign, body) = match term.as_bytes().first() {
            Some(b'-') => (-1i64, &term[1..]),
            Some(b'+') => (1, &term[1..]),
            _ => (1, term),
        };
        let unit = body.chars().last().ok_or_else(invalid)?;
        let amount: i64 = body[..body.len() - unit.len_utf8()]
            .parse()
            .map_err(|_| invalid())?;
        // A typed offset can be any size: every step is checked, never panics.
        let signed = amount.checked_mul(sign).ok_or_else(invalid)?;
        let shift = |delta: Option<Duration>| delta.and_then(|d| when.checked_add_signed(d));
        when = match unit {
            'm' => shift(Duration::try_minutes(signed)).ok_or_else(invalid)?,
            'h' => shift(Duration::try_hours(signed)).ok_or_else(invalid)?,
            'd' => shift(Duration::try_days(signed)).ok_or_else(invalid)?,
            'M' | 'y' => {
                let months = amount
                    .checked_mul(if unit == 'y' { 12 } else { 1 })
                    .and_then(|months| u32::try_from(months).ok())
                    .ok_or_else(invalid)?;
                if sign < 0 {
                    when.checked_sub_months(Months::new(months))
                } else {
                    when.checked_add_months(Months::new(months))
                }
                .ok_or_else(invalid)?
            }
            _ => return Err(invalid()),
        };
    }
    Ok(when)
}

/// Format with an ICU/Unicode date pattern (`yyyy-MM-dd`, `EEEE`, `h:mm a`).
/// Letters in `'quotes'` are literal; `''` is a quote.
pub fn format_icu(when: DateTime<Local>, pattern: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            if chars.get(i + 1) == Some(&'\'') {
                out.push('\'');
                i += 2;
                continue;
            }
            let end = chars[i + 1..]
                .iter()
                .position(|&x| x == '\'')
                .map_or(chars.len(), |p| i + 1 + p);
            out.extend(&chars[i + 1..end]);
            i = end + 1;
            continue;
        }
        if !c.is_ascii_alphabetic() {
            out.push(c);
            i += 1;
            continue;
        }
        let run = chars[i..].iter().take_while(|&&x| x == c).count();
        let field = match (c, run) {
            ('y', 2) => format!("{:02}", when.year() % 100),
            ('y', _) => when.year().to_string(),
            ('M', 1) => when.month().to_string(),
            ('M', 2) => format!("{:02}", when.month()),
            ('M', 3) => when.format("%b").to_string(),
            ('M', _) => when.format("%B").to_string(),
            ('d', 1) => when.day().to_string(),
            ('d', _) => format!("{:02}", when.day()),
            ('E', 1..=3) => when.format("%a").to_string(),
            ('E', _) => when.format("%A").to_string(),
            ('H', 1) => when.format("%-H").to_string(),
            ('H', _) => when.format("%H").to_string(),
            ('h', 1) => when.format("%-I").to_string(),
            ('h', _) => when.format("%I").to_string(),
            ('m', 1) => when.format("%-M").to_string(),
            ('m', _) => when.format("%M").to_string(),
            ('s', 1) => when.format("%-S").to_string(),
            ('s', _) => when.format("%S").to_string(),
            ('S', _) => when.format("%3f").to_string()[..run.min(3)].to_owned(),
            ('a', _) => when.format("%p").to_string(),
            ('Z', _) => when.format("%z").to_string(),
            _ => chars[i..i + run].iter().collect(),
        };
        let _ = write!(out, "{field}");
        i += run;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    struct Fixed {
        clipboard: Vec<String>,
        formats: DateFormats,
    }

    impl Fixed {
        fn new() -> Self {
            Self {
                clipboard: vec!["copied".into(), "older".into()],
                formats: DateFormats {
                    date: "d MMM yyyy".into(),
                    time: "HH:mm".into(),
                    datetime: "d MMM yyyy 'at' HH:mm".into(),
                    day: "EEEE".into(),
                },
            }
        }
    }

    impl Context for Fixed {
        fn clipboard(&self, offset: usize) -> Option<String> {
            self.clipboard.get(offset).cloned()
        }
        fn selection(&self) -> Option<String> {
            None
        }
        fn now(&self) -> DateTime<Local> {
            Local.with_ymd_and_hms(2026, 12, 9, 14, 5, 9).unwrap()
        }
        fn snippet(&self, name: &str) -> Option<String> {
            match name {
                "sig" => Some("— G, {date format=\"yyyy\"}".into()),
                "loop" => Some("{snippet name=\"loop\"}".into()),
                _ => None,
            }
        }
        fn formats(&self) -> &DateFormats {
            &self.formats
        }
    }

    fn render(source: &str, values: &[&str]) -> Result<Rendered, RenderError> {
        let values: Vec<String> = values.iter().map(|&v| v.to_owned()).collect();
        Template::parse(source).render(&Fixed::new(), &values, Encoding::Plain)
    }

    fn text(source: &str) -> String {
        render(source, &[]).unwrap().text
    }

    #[test]
    fn plain_text_is_unchanged() {
        assert_eq!(text("hello world"), "hello world");
    }

    #[test]
    fn unknown_braces_stay_literal() {
        assert_eq!(text("a {nope} b { c"), "a {nope} b { c");
    }

    #[test]
    fn doubled_braces_are_literal() {
        assert_eq!(text("{{clipboard}}"), "{clipboard}");
    }

    #[test]
    fn clipboard_with_offset() {
        assert_eq!(text("{clipboard} / {clipboard offset=1}"), "copied / older");
    }

    #[test]
    fn default_date_formats_come_from_context() {
        assert_eq!(text("{date} {time} {day}"), "9 Dec 2026 14:05 Wednesday");
    }

    #[test]
    fn explicit_format_and_offset() {
        assert_eq!(
            text("{date format=\"yyyy-MM-dd\" offset=\"+1M -2d\"}"),
            "2027-01-07"
        );
    }

    #[test]
    fn offsets_past_the_calendar_are_errors_not_panics() {
        for offset in [
            "+999999999999d",
            "+100000000d",
            "--9223372036854775808m",
            "+999999999999999999y",
        ] {
            assert!(
                matches!(
                    render(&format!("{{date offset=\"{offset}\"}}"), &[]),
                    Err(RenderError::InvalidOffset(_))
                ),
                "{offset}"
            );
        }
    }

    #[test]
    fn quoted_literals_in_formats() {
        assert_eq!(text("{datetime}"), "9 Dec 2026 at 14:05");
    }

    #[test]
    fn cursor_position_is_reported_in_chars() {
        assert_eq!(render("héllo {cursor}world", &[]).unwrap().cursor, Some(6));
    }

    #[test]
    fn modifiers_apply_in_order() {
        assert_eq!(text("{clipboard | uppercase | percent-encode}"), "COPIED");
    }

    #[test]
    fn named_arguments_share_a_value() {
        let t = Template::parse("{argument name=\"who\"} and {argument name=\"who\"}");
        assert_eq!(t.arguments().len(), 1);
    }

    #[test]
    fn arguments_take_values_then_defaults() {
        assert_eq!(
            render(
                "{argument name=\"a\"}-{argument name=\"b\" default=\"x\"}",
                &["1"]
            )
            .unwrap()
            .text,
            "1-x"
        );
    }

    #[test]
    fn missing_required_argument_is_an_error() {
        assert_eq!(
            render("{argument name=\"query\"}", &[]),
            Err(RenderError::MissingArgument("query".into()))
        );
    }

    #[test]
    fn at_most_three_arguments() {
        let t = Template::parse("{argument}{argument}{argument}{argument}");
        assert_eq!(t.arguments().len(), MAX_ARGUMENTS);
    }

    #[test]
    fn options_become_choices() {
        let t = Template::parse("{argument name=\"tone\" options=\"happy, sad\"}");
        assert_eq!(t.arguments()[0].options, ["happy", "sad"]);
    }

    #[test]
    fn url_encoding_applies_unless_raw() {
        let t = Template::parse("q={argument}&raw={argument | raw}");
        let values = ["a b".to_owned(), "c d".to_owned()];
        assert_eq!(
            t.render(&Fixed::new(), &values, Encoding::Url)
                .unwrap()
                .text,
            "q=a%20b&raw=c d"
        );
    }

    #[test]
    fn nested_snippets_expand() {
        assert_eq!(text("{snippet name=\"sig\"}"), "— G, 2026");
    }

    #[test]
    fn recursive_snippets_are_an_error() {
        assert_eq!(
            render("{snippet name=\"loop\"}", &[]),
            Err(RenderError::Recursive("loop".into()))
        );
    }

    #[test]
    fn uuid_is_a_v4() {
        assert_eq!(
            uuid::Uuid::parse_str(&text("{uuid}"))
                .unwrap()
                .get_version_num(),
            4
        );
    }

    #[test]
    fn json_stringify_quotes() {
        assert_eq!(text("{clipboard | json-stringify}"), "\"copied\"");
    }
}
