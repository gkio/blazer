//! Date maths and time zones for the calculator:
//!
//! - `now`, `today`, `tomorrow`, `next friday`, `dec 25`, `2027-03-01`
//! - `now + 3 weeks`, `dec 25 - 10 days`, `in 2 hours`, `3 weeks ago`,
//!   `3 days from tomorrow`
//! - `days until dec 25`, `weeks since 2026-01-01`, `time until friday`
//! - `time in tokyo`, `tokyo time`, `3pm london in new york`, `15:30 pst to cet`
//! - `3pm london`, `3 pst` (in local time), `3pm london moscow` (in Moscow)
//!
//! Only a whole, valid phrase answers: anything typed on the way to an app
//! name ("time in", "now") is left to the search below. Zones are IANA
//! names, their cities ("new york") and the configured names; the clock is
//! passed in, so answers are testable. Arithmetic is jiff's: calendar-aware
//! (months have their length, days are calendar days across DST changes).

use std::collections::HashMap;
use std::sync::OnceLock;

use jiff::civil::{Date, Time, Weekday};
use jiff::fmt::friendly::{Designator, Spacing, SpanPrinter};
use jiff::tz::TimeZone;
use jiff::{Span, Unit, ZonedDateTime, ZonedDateTimeDifference};

use crate::config::DatesConfig;

/// Every phrase starts with one of these, a digit, or ends in a zone: a
/// query that doesn't is rejected before any parsing.
const LEADS: &[&str] = &[
    "now",
    "today",
    "tomorrow",
    "yesterday",
    "next",
    "last",
    "in",
    "time",
    "days",
    "weeks",
    "months",
    "years",
    "hours",
    "minutes",
    "mon",
    "tue",
    "wed",
    "thu",
    "fri",
    "sat",
    "sun",
    "jan",
    "feb",
    "mar",
    "apr",
    "may",
    "jun",
    "jul",
    "aug",
    "sep",
    "oct",
    "nov",
    "dec",
    "noon",
    "midnight",
];

pub struct Dates {
    date_format: String,
    time_format: String,
    /// Configured names, lowercase → IANA name.
    zones: HashMap<String, String>,
}

impl Dates {
    pub fn new(config: &DatesConfig) -> Self {
        cities_in_background();
        Self {
            date_format: config.date_format.clone(),
            time_format: config.time_format.clone(),
            zones: config
                .zones
                .iter()
                .map(|(name, zone)| (name.trim().to_lowercase(), zone.clone()))
                .collect(),
        }
    }

    /// The answer to `input`, if it is a date or time phrase. `now` is read
    /// only for a query that passes the cheap first-word check.
    pub fn evaluate(&self, input: &str, now: impl FnOnce() -> ZonedDateTime) -> Option<String> {
        let text = input.trim().to_lowercase();
        let first = text.split_whitespace().next()?;
        let leads = LEADS.iter().any(|lead| first.starts_with(lead))
            || first.starts_with(|c: char| c.is_ascii_digit())
            || text.ends_with(" time");
        if !leads {
            return None;
        }
        let now = &now();
        self.zone_phrase(&text, now)
            .or_else(|| Self::count(&text, now))
            .or_else(|| self.arithmetic(&text, now))
    }

    /// `time in X`, `now in X`, `X time`, `<clock> [Y] in|to X`.
    fn zone_phrase(&self, text: &str, now: &ZonedDateTime) -> Option<String> {
        if let Some(zone) = text
            .strip_prefix("time in ")
            .or_else(|| text.strip_prefix("now in "))
            .or_else(|| text.strip_suffix(" time"))
        {
            let zone = self.zone(zone)?;
            return Some(self.in_zone(&now.with_time_zone(zone), now));
        }
        // `<clock> [zone] in|to <zone>`
        if let Some((from, to)) = split_once_word(text, &["in", "to"])
            && let Some(target) = self.zone(to)
        {
            let (clock, source) = clock_time(from)
                .map(|clock| (clock, now.time_zone().clone()))
                .or_else(|| self.clock_and_zone(from))?;
            return self.convert(clock, source, target, now);
        }
        // `<clock> <zone>` in local time, `<clock> <zone> <zone>` in the second.
        let (clock, source, target) = text.match_indices(' ').find_map(|(at, _)| {
            let clock = zoned_clock_time(&text[..at])?;
            let rest = &text[at + 1..];
            if let Some(source) = self.zone(rest) {
                return Some((clock, source, now.time_zone().clone()));
            }
            rest.match_indices(' ').find_map(|(at, _)| {
                Some((clock, self.zone(&rest[..at])?, self.zone(&rest[at + 1..])?))
            })
        })?;
        self.convert(clock, source, target, now)
    }

    /// `3 pm london`, `15:30 new york`, `3 pst`: a clock and the zone it is
    /// read in.
    fn clock_and_zone(&self, text: &str) -> Option<(Time, TimeZone)> {
        text.match_indices(' ')
            .find_map(|(at, _)| Some((zoned_clock_time(&text[..at])?, self.zone(&text[at + 1..])?)))
    }

    /// `clock` today in `source`, shown in `target`.
    fn convert(
        &self,
        clock: Time,
        source: TimeZone,
        target: TimeZone,
        now: &ZonedDateTime,
    ) -> Option<String> {
        let at = now
            .with_time_zone(source.clone())
            .date()
            .to_datetime(clock)
            .to_zoned_datetime(source)
            .ok()?;
        Some(self.in_zone(&at.with_time_zone(target), now))
    }

    /// `days until dec 25`, `weeks since 2026-01-01`, `time until friday`.
    fn count(text: &str, now: &ZonedDateTime) -> Option<String> {
        let (unit, rest) = text.split_once(' ')?;
        let (direction, when) = rest.split_once(' ')?;
        let since = match direction {
            "until" | "till" | "to" => false,
            "since" | "from" => true,
            _ => return None,
        };
        let target = moment(when, now)?;
        let printer = SpanPrinter::new()
            .designator(Designator::Verbose)
            .spacing(Spacing::BetweenUnitsAndDesignators);
        let span = if unit == "time" {
            let (start, end) = if since {
                (&target.0, now)
            } else {
                (now, &target.0)
            };
            start
                .until(
                    ZonedDateTimeDifference::new(end)
                        .largest(Unit::Day)
                        .smallest(Unit::Minute),
                )
                .ok()?
        } else {
            let unit = match unit {
                "days" => Unit::Day,
                "weeks" => Unit::Week,
                "months" => Unit::Month,
                "years" => Unit::Year,
                "hours" => Unit::Hour,
                "minutes" => Unit::Minute,
                _ => return None,
            };
            // Calendar units count calendar days, not 24-hour blocks.
            if unit >= Unit::Day {
                let (start, end) = if since {
                    (target.0.date(), now.date())
                } else {
                    (now.date(), target.0.date())
                };
                start.until((unit, end)).ok()?
            } else {
                let (start, end) = if since {
                    (&target.0, now)
                } else {
                    (now, &target.0)
                };
                start
                    .until(
                        ZonedDateTimeDifference::new(end)
                            .largest(unit)
                            .smallest(unit),
                    )
                    .ok()?
            }
        };
        if span.is_zero() {
            return Some(format!(
                "0 {}",
                if unit == "time" { "minutes" } else { unit }
            ));
        }
        Some(printer.span_to_string(&span.abs()))
    }

    /// `when`, `when ± span`, `span from when`, `in span`, `span ago`.
    fn arithmetic(&self, text: &str, now: &ZonedDateTime) -> Option<String> {
        let timed_now = || (now.clone(), true);
        if let Some(span) = text.strip_prefix("in ") {
            return self.shifted(timed_now(), span.parse().ok()?);
        }
        if text.ends_with(" ago") {
            return self.shifted(timed_now(), text.parse().ok()?); // jiff reads "3 weeks ago"
        }
        if let Some((span, when)) = split_once_word(text, &["from"]) {
            return self.shifted(moment(when, now)?, span.parse().ok()?);
        }
        if let Some((when, span)) = text.split_once(" + ") {
            return self.shifted(moment(when, now)?, span.trim().parse().ok()?);
        }
        if let Some((when, span)) = text.split_once(" - ") {
            let span: Span = span.trim().parse().ok()?;
            return self.shifted(moment(when, now)?, span.negate());
        }
        let (moment, timed) = moment(text, now)?;
        Some(if timed {
            self.date_time(&moment)
        } else {
            moment.strftime(&self.date_format).to_string()
        })
    }

    /// `moment` moved by `span`: a date when both are whole days, otherwise
    /// a date and time.
    fn shifted(&self, (moment, timed): (ZonedDateTime, bool), span: Span) -> Option<String> {
        if span.is_zero() {
            return None;
        }
        let result = moment.checked_add(span).ok()?;
        let has_time = span.get_hours() != 0
            || span.get_minutes() != 0
            || span.get_seconds() != 0
            || span.get_milliseconds() != 0;
        Some(if timed || has_time {
            self.date_time(&result)
        } else {
            result.strftime(&self.date_format).to_string()
        })
    }

    fn date_time(&self, at: &ZonedDateTime) -> String {
        format!(
            "{} {}",
            at.strftime(&self.date_format),
            at.strftime(&self.time_format)
        )
    }

    /// `22:25 JST, Wed 9 Dec`, with the day only when it differs from today.
    fn in_zone(&self, at: &ZonedDateTime, now: &ZonedDateTime) -> String {
        let time = at.strftime(&self.time_format).to_string();
        let zone = at.strftime("%Z").to_string();
        if at.date() == now.date() {
            format!("{time} {zone}")
        } else {
            format!("{time} {zone}, {}", at.strftime("%a %-d %b"))
        }
    }

    /// A zone by configured name, IANA city ("new york") or IANA name.
    ///
    /// Only names known to exist reach jiff: its lookup of an unknown name
    /// may re-read the zone directory (once its name cache is 5 minutes
    /// old), which must never happen on a keystroke.
    fn zone(&self, name: &str) -> Option<TimeZone> {
        let name = name.trim();
        let iana = self
            .zones
            .get(name)
            .or_else(|| cities()?.get(&name.replace('_', " ")))?;
        TimeZone::get(iana).ok()
    }
}

/// A point in time and whether it has a time of day (`now`), or the start
/// of a day.
fn moment(text: &str, now: &ZonedDateTime) -> Option<(ZonedDateTime, bool)> {
    let text = text.trim();
    if text == "now" {
        return Some((now.clone(), true));
    }
    let day = date_phrase(text, now.date())?;
    Some((day.to_zoned_datetime(now.time_zone().clone()).ok()?, false))
}

/// Splits `text` at the last ` word ` from `words`.
fn split_once_word<'a>(text: &'a str, words: &[&str]) -> Option<(&'a str, &'a str)> {
    words
        .iter()
        .filter_map(|word| text.rfind(&format!(" {word} ")).map(|at| (at, word.len())))
        .max()
        .map(|(at, len)| (text[..at].trim(), text[at + len + 2..].trim()))
}

/// `3pm`, `3:30pm`, `3 pm`, `15:00`, `noon`, `midnight`.
fn clock_time(text: &str) -> Option<Time> {
    let text = text.trim();
    match text {
        "noon" => return Time::new(12, 0, 0, 0).ok(),
        "midnight" => return Time::new(0, 0, 0, 0).ok(),
        _ => {}
    }
    let (digits, meridiem) = if let Some(d) = text.strip_suffix("am") {
        (d.trim(), Some(false))
    } else if let Some(d) = text.strip_suffix("pm") {
        (d.trim(), Some(true))
    } else {
        (text, None)
    };
    let (hour, minute) = match digits.split_once(':') {
        Some((h, m)) if m.len() == 2 => (h.parse::<i8>().ok()?, m.parse::<i8>().ok()?),
        None if meridiem.is_some() => (digits.parse::<i8>().ok()?, 0),
        _ => return None, // a bare "15" is a number, not a time
    };
    let hour = match meridiem {
        Some(_) if !(1..=12).contains(&hour) => return None,
        Some(false) => hour % 12,
        Some(true) => hour % 12 + 12,
        None => hour,
    };
    Time::new(hour, minute, 0, 0).ok()
}

/// A clock followed by its zone: a bare hour counts too (`3 pst`, `15
/// utc`), since the zone says it is a time.
fn zoned_clock_time(text: &str) -> Option<Time> {
    clock_time(text).or_else(|| {
        let hour: i8 = text.trim().parse().ok()?;
        Time::new(hour, 0, 0, 0).ok()
    })
}

/// `today`, `tomorrow`, `yesterday`, `[next|last] friday`, `dec 25 [2027]`,
/// `25 december [2027]`, `2027-03-01`. A month and day without a year is
/// the next one from `today`.
fn date_phrase(text: &str, today: Date) -> Option<Date> {
    match text {
        "today" => return Some(today),
        "tomorrow" => return today.tomorrow().ok(),
        "yesterday" => return today.yesterday().ok(),
        _ => {}
    }
    if let Ok(date) = text.parse::<Date>() {
        return Some(date);
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    match words.as_slice() {
        [day] => weekday(day).and_then(|w| today.nth_weekday(1, w).ok()),
        ["next", day] => today.nth_weekday(1, weekday(day)?).ok(),
        ["last", day] => today.nth_weekday(-1, weekday(day)?).ok(),
        [a, b] => month_day(a, b, None, today),
        [a, b, year] => month_day(a, b, Some(year.parse().ok()?), today),
        _ => None,
    }
}

/// `dec 25` or `25 dec`, in `year` or the next one from `today`.
fn month_day(a: &str, b: &str, year: Option<i16>, today: Date) -> Option<Date> {
    let (month, day) = match (month(a), month(b)) {
        (Some(m), None) => (m, b.parse::<i8>().ok()?),
        (None, Some(m)) => (m, a.parse::<i8>().ok()?),
        _ => return None,
    };
    if let Some(year) = year {
        return Date::new(year, month, day).ok();
    }
    let this_year = Date::new(today.year(), month, day).ok()?;
    if this_year >= today {
        Some(this_year)
    } else {
        Date::new(today.year().checked_add(1)?, month, day).ok()
    }
}

fn month(word: &str) -> Option<i8> {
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
    let word = word.trim_end_matches('.');
    if word.len() < 3 {
        return None;
    }
    (1i8..)
        .zip(MONTHS)
        .find(|(_, name)| name.starts_with(word) || (word == "sept" && *name == "september"))
        .map(|(number, _)| number)
}

fn weekday(word: &str) -> Option<Weekday> {
    const DAYS: [(&str, Weekday); 7] = [
        ("monday", Weekday::Monday),
        ("tuesday", Weekday::Tuesday),
        ("wednesday", Weekday::Wednesday),
        ("thursday", Weekday::Thursday),
        ("friday", Weekday::Friday),
        ("saturday", Weekday::Saturday),
        ("sunday", Weekday::Sunday),
    ];
    if word.len() < 3 {
        return None;
    }
    DAYS.iter()
        .find(|(name, _)| name.starts_with(word))
        .map(|&(_, day)| day)
}

/// IANA zones by lowercase name with spaces: full names (`america/new york`)
/// and cities (`new york`), both → `America/New_York`.
static CITIES: OnceLock<HashMap<String, String>> = OnceLock::new();

/// Listing the zone database reads a directory tree (~90 ms cold): done
/// once per process on its own thread, never on a keystroke. Until it is
/// ready, configured names and IANA names still work.
fn cities_in_background() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let spawned = std::thread::Builder::new()
            .name("blazer-zones".into())
            .spawn(|| {
                let _ = CITIES.set(city_index());
            });
        if let Err(e) = spawned {
            log::warn!("time zone cities not indexed: {e}");
        }
    });
}

fn cities() -> Option<&'static HashMap<String, String>> {
    CITIES.get()
}

fn city_index() -> HashMap<String, String> {
    /// The geographic regions; others (`US/`, `Brazil/`, `Etc/`) are legacy
    /// aliases whose last part ("east", "general") isn't a city.
    const REGIONS: [&str; 10] = [
        "Africa",
        "America",
        "Antarctica",
        "Arctic",
        "Asia",
        "Atlantic",
        "Australia",
        "Europe",
        "Indian",
        "Pacific",
    ];
    let mut index = HashMap::new();
    for name in jiff::tz::db().available() {
        let name = name.to_string();
        let key = |text: &str| text.replace('_', " ").to_lowercase();
        index.insert(key(&name), name.clone());
        if let Some((region, city)) = name.rsplit_once('/')
            && REGIONS.iter().any(|r| region.split('/').next() == Some(*r))
        {
            index.entry(key(city)).or_insert(name);
        }
    }
    index
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    fn dates() -> Dates {
        let _ = CITIES.set(city_index());
        Dates::new(
            &Config::from_overlay(None, "test")
                .unwrap()
                .providers
                .calculator
                .dates,
        )
    }

    /// Wednesday 9 December 2026, 14:05 in Athens (UTC+2).
    fn now() -> ZonedDateTime {
        "2026-12-09T14:05:00+02:00[Europe/Athens]".parse().unwrap()
    }

    fn answer(text: &str) -> Option<String> {
        dates().evaluate(text, now)
    }

    #[test]
    fn named_days() {
        assert_eq!(answer("today").as_deref(), Some("Wed, 9 Dec 2026"));
        assert_eq!(answer("tomorrow").as_deref(), Some("Thu, 10 Dec 2026"));
        assert_eq!(answer("now").as_deref(), Some("Wed, 9 Dec 2026 2:05 PM"));
        assert_eq!(answer("next friday").as_deref(), Some("Fri, 11 Dec 2026"));
        assert_eq!(answer("last friday").as_deref(), Some("Fri, 4 Dec 2026"));
        assert_eq!(answer("dec 25").as_deref(), Some("Fri, 25 Dec 2026"));
        assert_eq!(
            answer("1 march").as_deref(),
            Some("Mon, 1 Mar 2027"),
            "past dates mean next year"
        );
        assert_eq!(answer("2027-03-01").as_deref(), Some("Mon, 1 Mar 2027"));
    }

    #[test]
    fn arithmetic() {
        assert_eq!(
            answer("now + 3 weeks").as_deref(),
            Some("Wed, 30 Dec 2026 2:05 PM")
        );
        assert_eq!(
            answer("today + 1 month").as_deref(),
            Some("Sat, 9 Jan 2027")
        );
        assert_eq!(
            answer("dec 25 - 10 days").as_deref(),
            Some("Tue, 15 Dec 2026")
        );
        assert_eq!(
            answer("in 2 hours").as_deref(),
            Some("Wed, 9 Dec 2026 4:05 PM")
        );
        assert_eq!(
            answer("3 weeks ago").as_deref(),
            Some("Wed, 18 Nov 2026 2:05 PM")
        );
        assert_eq!(
            answer("3 days from tomorrow").as_deref(),
            Some("Sun, 13 Dec 2026")
        );
        assert_eq!(
            answer("jan 31 + 1 month").as_deref(),
            Some("Sun, 28 Feb 2027"),
            "month lengths"
        );
    }

    #[test]
    fn counts() {
        assert_eq!(answer("days until dec 25").as_deref(), Some("16 days"));
        assert_eq!(answer("days until today").as_deref(), Some("0 days"));
        assert_eq!(
            answer("weeks until dec 25").as_deref(),
            Some("2 weeks 2 days")
        );
        assert_eq!(answer("days since 2026-12-01").as_deref(), Some("8 days"));
        assert_eq!(
            answer("time until tomorrow").as_deref(),
            Some("9 hours 55 minutes")
        );
    }

    #[test]
    fn calendar_days_ignore_daylight_saving() {
        // Athens moves its clocks on 28 March 2027: still 1 day apart.
        let before: ZonedDateTime = "2027-03-27T12:00:00+02:00[Europe/Athens]".parse().unwrap();
        assert_eq!(
            dates()
                .evaluate("days until 2027-03-28", || before)
                .as_deref(),
            Some("1 day")
        );
    }

    #[test]
    fn time_zones() {
        assert_eq!(answer("time in tokyo").as_deref(), Some("9:05 PM JST"));
        assert_eq!(answer("new york time").as_deref(), Some("7:05 AM EST"));
        assert_eq!(answer("now in utc").as_deref(), Some("12:05 PM UTC"));
        assert_eq!(
            answer("3pm london in tokyo").as_deref(),
            Some("12:00 AM JST, Thu 10 Dec")
        );
        assert_eq!(
            answer("15:30 pst to cet").as_deref(),
            Some("12:30 AM CET, Thu 10 Dec")
        );
        assert_eq!(
            answer("9am in asia/kolkata").as_deref(),
            Some("12:30 PM IST")
        );
    }

    #[test]
    fn a_clock_with_its_zone_converts_to_local_time() {
        // Local is Athens (EET, UTC+2).
        assert_eq!(answer("3pm london").as_deref(), Some("5:00 PM EET"));
        assert_eq!(answer("3 pm london").as_deref(), Some("5:00 PM EET"));
        assert_eq!(answer("3 pst").as_deref(), Some("1:00 PM EET"));
        assert_eq!(answer("3pm moscow").as_deref(), Some("2:00 PM EET"));
        assert_eq!(answer("15:30 new york").as_deref(), Some("10:30 PM EET"));
        assert_eq!(answer("3pm london moscow").as_deref(), Some("6:00 PM MSK"));
        assert_eq!(
            answer("3 pm new york tokyo").as_deref(),
            Some("5:00 AM JST, Thu 10 Dec")
        );
    }

    #[test]
    fn only_whole_phrases_answer() {
        for text in [
            "time in",
            "time in tok",
            "now in",
            "notion",
            "days",
            "days until",
            "dec",
            "next",
            "todo list",
            "monitor",
            "in",
            "in the",
            "time machine",
            "15 in",
            "3 weeks",
            "sign in to x",
            "1+2",
            "5 km to miles",
            "100 usd to eur",
            "may",
            "15",
            "3 m",
            "5 km",
            "100 usd",
            "3 days",
            "24 utc",
            "3pm",
            "3pm nowhere",
            "12 pt",
            "5 east",
            "2 general",
            "5 km/h to mph",
            "10 m/s in x/y",
        ] {
            assert_eq!(answer(text), None, "{text}");
        }
    }
}
