//! Working days and hours, as an answer like the calculator's: "work" shows
//! this month's hours ("184 h", with "December · 23 working days × 8 h"
//! above), and ↩ copies the number. "work hours week", "working days
//! march", "work hours next month" pick another period; "days" answers in
//! days. Weekdays count, minus the configured holidays.

use std::sync::Arc;

use chrono::{Datelike, Duration, Local, Months, NaiveDate, Weekday};

use crate::config::WorkHoursConfig;
use crate::model::{Action, Effect, Icon, Item, Outcome};
use crate::provider::{Placement, Provider, ProviderError, ProviderInfo, Sink, Snapshot};
use crate::query::{Match, Query, Tier};

pub const ID: &str = "workhours";
const COPY: &str = "copy";
const COPY_TITLE: &str = "Copy Number";
/// The phrases that ask; any prefix of four letters or more counts
/// ("work", "working d").
const PHRASES: [(&str, Unit); 4] = [
    ("work hours", Unit::Hours),
    ("working hours", Unit::Hours),
    ("work days", Unit::Days),
    ("working days", Unit::Days),
];
const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Hours,
    Days,
}

/// A span of dates, both ends included, and how to name it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Period {
    name: String,
    first: NaiveDate,
    last: NaiveDate,
}

struct WorkHours {
    hours_per_day: f64,
    holidays: Vec<NaiveDate>,
    icon: String,
    kind: String,
}

impl WorkHours {
    fn working_days(&self, period: &Period) -> u32 {
        let days = period
            .first
            .iter_days()
            .take_while(|day| *day <= period.last)
            .filter(|day| {
                !matches!(day.weekday(), Weekday::Sat | Weekday::Sun)
                    && !self.holidays.contains(day)
            })
            .count();
        u32::try_from(days).unwrap_or(u32::MAX)
    }

    /// The answer for `text` on `today`, if `text` asks for one.
    fn answer(&self, text: &str, today: NaiveDate) -> Option<Item> {
        let (unit, rest) = parse(text)?;
        let period = period(rest, today)?;
        let days = self.working_days(&period);
        let hours = f64::from(days) * self.hours_per_day;
        let (number, title) = match unit {
            Unit::Hours => {
                let number = format_number(hours);
                let title = format!("{number} h");
                (number, title)
            }
            Unit::Days => (days.to_string(), format!("{days} days")),
        };
        Some(Item {
            key: format!("{ID}:{number}"),
            title,
            subtitle: Some(format!(
                "{} · {days} working days × {} h",
                period.name,
                format_number(self.hours_per_day)
            )),
            icon: Icon::from_spec(&self.icon),
            kind: self.kind.clone(),
            accessories: Vec::new(),
            primary_action: COPY_TITLE.to_owned(),
            arguments: Vec::new(),
        })
    }
}

impl Snapshot for WorkHours {
    fn search(&self, query: &Query, sink: &mut Sink<'_>) {
        if let Some(item) = self.answer(&query.raw, Local::now().date_naive()) {
            let matched = Match {
                tier: Tier::Exact,
                score: 1.0,
                length: 0,
            };
            sink.push_item(item, matched, Placement::Pinned(0));
        }
    }

    fn key(&self, _local: u32) -> &str {
        ID
    }

    fn resolve(&self, _local: u32) -> Option<Item> {
        None
    }
}

/// "work hours march" → (Hours, "march"); "work" → (Hours, "").
fn parse(text: &str) -> Option<(Unit, &str)> {
    let text = text.trim();
    let lower = text.to_lowercase();
    for (phrase, unit) in PHRASES {
        if lower.len() >= 4 && phrase.starts_with(&lower) {
            return Some((unit, ""));
        }
        if let Some(rest) = lower
            .strip_prefix(phrase)
            .and_then(|rest| rest.strip_prefix(' '))
        {
            return Some((unit, &text[text.len() - rest.len()..]));
        }
    }
    None
}

/// The period `words` names around `today`: this month by default, "week",
/// "next|last week|month", a month name ("mar", "march 2027"), "year".
fn period(words: &str, today: NaiveDate) -> Option<Period> {
    let words = words.trim().to_lowercase();
    let words = words.strip_prefix("in ").unwrap_or(&words).trim();
    let (shift, unit) = match words.split_once(' ') {
        Some(("this", unit)) => (0, unit),
        Some(("next", unit)) => (1, unit),
        Some(("last", unit)) => (-1, unit),
        _ => (0, words),
    };
    match unit {
        "" | "month" => Some(month_period(add_months(first_of_month(today), shift))),
        "week" => {
            let monday = today - Duration::days(i64::from(today.weekday().num_days_from_monday()))
                + Duration::weeks(shift.into());
            Some(Period {
                name: if shift == 0 {
                    "This week".to_owned()
                } else {
                    format!("Week of {}", monday.format("%-d %b"))
                },
                first: monday,
                last: monday + Duration::days(4),
            })
        }
        "year" => {
            let year = today.year() + shift;
            Some(Period {
                name: year.to_string(),
                first: NaiveDate::from_ymd_opt(year, 1, 1)?,
                last: NaiveDate::from_ymd_opt(year, 12, 31)?,
            })
        }
        _ => {
            // "march", "mar", "march 2027"
            let (name, year) = match unit.split_once(' ') {
                Some((name, year)) => (name, year.parse().ok()?),
                None => (unit, today.year()),
            };
            let index = MONTHS
                .iter()
                .position(|m| name.len() >= 3 && m.starts_with(name))?;
            let month = u32::try_from(index).ok()? + 1;
            Some(month_period(NaiveDate::from_ymd_opt(year, month, 1)?))
        }
    }
}

fn first_of_month(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

/// The first of the month `months` away (negative: back).
fn add_months(first: NaiveDate, months: i32) -> NaiveDate {
    let step = Months::new(months.unsigned_abs());
    if months < 0 {
        first.checked_sub_months(step)
    } else {
        first.checked_add_months(step)
    }
    .unwrap_or(first)
}

fn month_period(first: NaiveDate) -> Period {
    let last = add_months(first, 1) - Duration::days(1);
    Period {
        name: first.format("%B %Y").to_string(),
        first,
        last,
    }
}

/// 184 → "184", 7.5 → "7.5".
fn format_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value}")
    }
}

pub struct WorkHoursProvider {
    info: ProviderInfo,
    snapshot: Arc<WorkHours>,
}

impl WorkHoursProvider {
    pub fn new(config: &WorkHoursConfig) -> Self {
        let holidays = config
            .holidays
            .iter()
            .filter_map(|day| {
                NaiveDate::parse_from_str(day, "%Y-%m-%d")
                    .inspect_err(|_| {
                        log::warn!("work hours: ignoring holiday `{day}` (expected YYYY-MM-DD)");
                    })
                    .ok()
            })
            .collect();
        Self {
            info: ProviderInfo {
                id: ID,
                weight: 1.0,
                section_title: config.section_title.clone(),
                ephemeral: true,
                hotkey_action: None,
                scope: None,
            },
            snapshot: Arc::new(WorkHours {
                hours_per_day: config.hours_per_day,
                holidays,
                icon: config.icon.clone(),
                kind: config.kind.clone(),
            }),
        }
    }
}

impl Provider for WorkHoursProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        Arc::clone(&self.snapshot) as Arc<dyn Snapshot>
    }

    fn actions(&self, _number: &str) -> Option<Vec<Action>> {
        Some(vec![Action::new(COPY, COPY_TITLE, "doc.on.doc")])
    }

    /// The id is the number itself: ↩ copies "184".
    fn activate(&self, number: &str, action: &str, _: &[String]) -> Result<Outcome, ProviderError> {
        match action {
            COPY => Ok(Outcome::dismiss(vec![Effect::copy_text(number.to_owned())])),
            other => Err(ProviderError::UnknownAction(other.to_owned())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
    }

    fn hours(holidays: &[&str]) -> WorkHours {
        WorkHours {
            hours_per_day: 8.0,
            holidays: holidays.iter().map(|d| day(d)).collect(),
            icon: "clock".into(),
            kind: "Work Hours".into(),
        }
    }

    #[test]
    fn this_month_by_default() {
        let item = hours(&[]).answer("work", day("2026-12-09")).unwrap();
        assert_eq!(item.title, "184 h");
        assert_eq!(item.key, "workhours:184");
        assert_eq!(
            item.subtitle.as_deref(),
            Some("December 2026 · 23 working days × 8 h")
        );
    }

    #[test]
    fn days_weeks_months_and_holidays() {
        let today = day("2026-12-09");
        let w = hours(&["2026-12-31"]);
        assert_eq!(w.answer("working days", today).unwrap().title, "22 days");
        assert_eq!(w.answer("work hours week", today).unwrap().title, "40 h");
        assert_eq!(
            w.answer("work hours next month", today)
                .unwrap()
                .subtitle
                .as_deref(),
            Some("January 2027 · 21 working days × 8 h")
        );
        assert_eq!(
            w.answer("work hours feb 2027", today).unwrap().title,
            "160 h"
        );
        assert_eq!(
            w.answer("work hours march", today)
                .unwrap()
                .subtitle
                .as_deref(),
            Some("March 2026 · 22 working days × 8 h")
        );
    }

    #[test]
    fn other_queries_are_not_answers() {
        let w = hours(&[]);
        let today = day("2026-12-09");
        for query in ["wor", "workflow", "work hours yesterday-ish", "safari"] {
            assert!(w.answer(query, today).is_none(), "{query}");
        }
    }
}
