//! Currency exchange rates for the calculator.
//!
//! Two sources, as in fend's own CLI: the European Central Bank's daily
//! reference rates (~30 currencies, euro-based) and the UN Treasury's
//! monthly operational rates (~160, dollar-based). The bank's rate wins
//! where both have a currency; the UN's fills the rest, crossed into euros
//! through its own euro rate.
//!
//! The engine never touches the network: when a conversion finds the rates
//! missing or old, `Rates` asks the shell to download a source (from a
//! background thread, at most once per `retry_after`) and keeps answering
//! from what it has. The shell hands the body back to [`Rates::fetched`],
//! which checks it before replacing anything (a captive portal answers 200
//! with HTML) and keeps it on disk for the next launch.

use std::collections::HashMap;
use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use arc_swap::ArcSwap;

use crate::config::CurrencyConfig;

/// The base the table is kept in: the bank's rates are per euro.
const BASE: &str = "EUR";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    CentralBank,
    UnitedNations,
}

impl Source {
    pub const ALL: [Self; 2] = [Self::CentralBank, Self::UnitedNations];

    pub fn url(self) -> &'static str {
        match self {
            Self::CentralBank => "https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml",
            Self::UnitedNations => "https://treasury.un.org/operationalrates/xsql2XML.php",
        }
    }

    fn file(self) -> &'static str {
        match self {
            Self::CentralBank => "ecb.xml",
            Self::UnitedNations => "un.xml",
        }
    }

    /// Units of each currency per one unit of the source's base (the bank:
    /// per euro; the UN: per dollar), or `None` if `body` isn't a rate list.
    fn parse(self, body: &str) -> Option<HashMap<String, f64>> {
        let (rates, base, minimum) = match self {
            Self::CentralBank => (attributes(body), BASE, 10),
            Self::UnitedNations => (elements(body), "USD", 50),
        };
        let mut table: HashMap<String, f64> = HashMap::with_capacity(rates.len() + 1);
        for (code, rate) in rates {
            let valid = code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase());
            if !valid || !rate.is_normal() || rate <= 0.0 {
                return None;
            }
            // The UN lists a currency once per country using it; same rate.
            table.entry(code.to_owned()).or_insert(rate);
        }
        table.insert(base.to_owned(), 1.0);
        let complete =
            table.len() >= minimum && table.contains_key("USD") && table.contains_key(BASE);
        complete.then_some(table)
    }
}

/// `<Cube currency='USD' rate='1.0846'/>` pairs (the bank's daily file).
fn attributes(body: &str) -> Vec<(&str, f64)> {
    let mut rates = Vec::new();
    for part in body.split("currency='").skip(1) {
        let Some((code, rest)) = part.split_once('\'') else {
            continue;
        };
        let rate = rest
            .trim_start()
            .strip_prefix("rate='")
            .and_then(|r| r.split_once('\''))
            .and_then(|(r, _)| r.parse().ok())
            .unwrap_or(f64::NAN);
        rates.push((code, rate));
    }
    rates
}

/// `<f_curr_code>AFN</f_curr_code> … <rate>70.5</rate>` pairs (the UN's).
fn elements(body: &str) -> Vec<(&str, f64)> {
    let between = |text: &'_ str, open: &str, close: &str| -> Option<(usize, usize)> {
        let start = text.find(open)? + open.len();
        Some((start, start + text[start..].find(close)?))
    };
    let mut rates = Vec::new();
    let mut rest = body;
    while let Some((start, end)) = between(rest, "<f_curr_code>", "</f_curr_code>") {
        let code = rest[start..end].trim();
        rest = &rest[end..];
        let Some((start, end)) = between(rest, "<rate>", "</rate>") else {
            rates.push((code, f64::NAN));
            break;
        };
        rates.push((code, rest[start..end].trim().parse().unwrap_or(f64::NAN)));
        rest = &rest[end..];
    }
    rates
}

/// One source's rates and when they were downloaded (Unix ms).
#[derive(Debug, Clone)]
struct Loaded {
    rates: HashMap<String, f64>,
    at: u64,
}

/// Units of each currency per euro.
#[derive(Debug, Default)]
struct Table(HashMap<String, f64>);

impl Table {
    fn merge(bank: Option<&Loaded>, un: Option<&Loaded>) -> Self {
        let mut table = bank.map_or_else(HashMap::new, |b| b.rates.clone());
        if let Some(un) = un
            && let Some(&euros_per_dollar) = un.rates.get(BASE)
        {
            for (code, &per_dollar) in &un.rates {
                table
                    .entry(code.clone())
                    .or_insert(per_dollar / euros_per_dollar);
            }
        }
        Self(table)
    }
}

pub struct Rates {
    table: ArcSwap<Table>,
    loaded: Mutex<[Option<Loaded>; 2]>,
    /// Where downloaded bodies are kept; `None`: memory only.
    dir: Option<PathBuf>,
    max_age: Duration,
    retry_after: Duration,
    /// Unix ms of the last download request; 0: none.
    requested_at: AtomicU64,
    /// Asks the shell to download a URL (then call `fetched`).
    request: Arc<dyn Fn(&str) + Send + Sync>,
    /// The table changed: results may differ.
    changed: Box<dyn Fn() + Send + Sync>,
}

impl Rates {
    /// Rates kept in `dir` from earlier downloads, if any.
    pub fn new(
        config: &CurrencyConfig,
        dir: Option<PathBuf>,
        request: Arc<dyn Fn(&str) + Send + Sync>,
        changed: Box<dyn Fn() + Send + Sync>,
    ) -> Self {
        let loaded = Source::ALL.map(|source| {
            let path = dir.as_ref()?.join(source.file());
            let at = fs::metadata(&path).ok()?.modified().ok()?;
            Some(Loaded {
                rates: source.parse(&fs::read_to_string(&path).ok()?)?,
                at: unix_ms(at),
            })
        });
        let table = Table::merge(loaded[0].as_ref(), loaded[1].as_ref());
        Self {
            table: ArcSwap::from_pointee(table),
            loaded: Mutex::new(loaded),
            dir,
            max_age: Duration::from_secs(config.max_age_hours.saturating_mul(3600)),
            retry_after: Duration::from_secs(config.retry_after_minutes.saturating_mul(60)),
            requested_at: AtomicU64::new(0),
            request,
            changed,
        }
    }

    /// Units of `currency` per euro. Asks for fresh rates when they are
    /// missing or old, without waiting: the answer comes from what is here.
    pub fn per_euro(&self, currency: &str, now: u64) -> Option<f64> {
        self.refresh_if_stale(now);
        self.table.load().0.get(currency).copied()
    }

    fn refresh_if_stale(&self, now: u64) {
        let max_age = millis(self.max_age);
        let stale: Vec<Source> = {
            let loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
            Source::ALL
                .into_iter()
                .zip(loaded.iter())
                .filter(|(_, l)| {
                    l.as_ref()
                        .is_none_or(|l| now.saturating_sub(l.at) > max_age)
                })
                .map(|(source, _)| source)
                .collect()
        };
        if stale.is_empty() {
            return;
        }
        let last = self.requested_at.load(Ordering::Acquire);
        let due = last == 0 || now.saturating_sub(last) > millis(self.retry_after);
        if !due
            || self
                .requested_at
                .compare_exchange(last, now.max(1), Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return;
        }
        // Off the query thread: the shell's callback may do real work.
        let request = Arc::clone(&self.request);
        let spawned = std::thread::Builder::new()
            .name("blazer-rates".into())
            .spawn(move || {
                for source in stale {
                    request(source.url());
                }
            });
        if let Err(e) = spawned {
            log::warn!("exchange rates not requested: {e}");
        }
    }

    /// The shell downloaded `url`. Returns whether the rates were taken: a
    /// body that isn't a rate list leaves everything as it was.
    pub fn fetched(&self, url: &str, body: &[u8], now: u64) -> bool {
        let Some(source) = Source::ALL.into_iter().find(|s| s.url() == url) else {
            return false;
        };
        let Some(rates) = std::str::from_utf8(body).ok().and_then(|b| source.parse(b)) else {
            log::warn!("exchange rates from {url} not understood; keeping the old ones");
            return false;
        };
        if let Some(dir) = &self.dir
            && let Err(e) = write_atomically(dir, source.file(), body)
        {
            log::warn!("exchange rates not kept on disk: {e}");
        }
        let table = {
            let mut loaded = self.loaded.lock().unwrap_or_else(PoisonError::into_inner);
            let index = Source::ALL.iter().position(|&s| s == source).unwrap_or(0);
            loaded[index] = Some(Loaded { rates, at: now });
            Table::merge(loaded[0].as_ref(), loaded[1].as_ref())
        };
        self.table.store(Arc::new(table));
        (self.changed)();
        true
    }
}

fn write_atomically(dir: &PathBuf, name: &str, body: &[u8]) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{name}.tmp"));
    let mut file = fs::File::create(&tmp)?;
    file.write_all(body)?;
    file.sync_all()?;
    fs::rename(&tmp, dir.join(name))
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn unix_ms(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, millis)
}

/// Unix milliseconds now.
pub fn now_ms() -> u64 {
    unix_ms(SystemTime::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::fmt::Write as _;
    use std::sync::mpsc;

    const ECB: &str = "<gesmes:Envelope><Cube><Cube time='2026-12-08'>
        <Cube currency='USD' rate='1.05'/><Cube currency='JPY' rate='162.0'/>
        <Cube currency='GBP' rate='0.83'/><Cube currency='CHF' rate='0.93'/>
        <Cube currency='SEK' rate='11.2'/><Cube currency='NOK' rate='10.7'/>
        <Cube currency='DKK' rate='7.47'/><Cube currency='PLN' rate='4.45'/>
        <Cube currency='CZK' rate='24.5'/><Cube currency='HUF' rate='368.8'/>
        </Cube></Cube></gesmes:Envelope>";

    fn un() -> String {
        let mut body = String::from("<UN_OPERATIONAL_RATES_DATASET>");
        // 2 euros per dollar here, so crossed rates are easy to check.
        let mut add = |code: &str, rate: f64| {
            let _ = write!(
                body,
                "<UN_OPERATIONAL_RATES><f_curr_code>{code}</f_curr_code>\
                 <eff_date>2026-12-01</eff_date><rate>{rate}</rate></UN_OPERATIONAL_RATES>"
            );
        };
        add("EUR", 2.0);
        add("UAH", 40.0);
        add("JPY", 999.0); // the bank's rate wins
        for i in 0..60u8 {
            add(
                &format!("X{}{}", (b'A' + i / 26) as char, (b'A' + i % 26) as char),
                1.0,
            );
        }
        body
    }

    fn config() -> CurrencyConfig {
        Config::from_overlay(None, "test")
            .unwrap()
            .providers
            .calculator
            .currency
    }

    fn rates(dir: Option<PathBuf>) -> (Rates, mpsc::Receiver<String>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let request = Arc::new(move |url: &str| {
            let _ = tx.lock().unwrap().send(url.to_owned());
        });
        (Rates::new(&config(), dir, request, Box::new(|| {})), rx)
    }

    const HOUR: u64 = 3_600_000;

    #[test]
    fn no_rates_means_no_answer_and_one_request_per_source() {
        let (rates, rx) = rates(None);
        for _ in 0..100 {
            assert_eq!(rates.per_euro("USD", 10 * HOUR), None);
        }
        let mut asked: Vec<String> = rx.iter().take(2).collect();
        asked.sort();
        let mut expected = [Source::CentralBank.url(), Source::UnitedNations.url()];
        expected.sort_unstable();
        assert_eq!(asked, expected);
        assert!(
            rx.recv_timeout(Duration::from_millis(100)).is_err(),
            "asked again"
        );
    }

    #[test]
    fn the_bank_wins_and_the_un_fills_in_through_its_euro_rate() {
        let (rates, _rx) = rates(None);
        assert!(rates.fetched(Source::CentralBank.url(), ECB.as_bytes(), HOUR));
        assert!(rates.fetched(Source::UnitedNations.url(), un().as_bytes(), HOUR));
        assert_eq!(rates.per_euro("USD", HOUR), Some(1.05));
        assert_eq!(rates.per_euro("JPY", HOUR), Some(162.0));
        assert_eq!(rates.per_euro("UAH", HOUR), Some(20.0));
        assert_eq!(rates.per_euro("EUR", HOUR), Some(1.0));
    }

    #[test]
    fn stale_rates_still_answer_while_new_ones_are_asked_for() {
        let (rates, rx) = rates(None);
        assert!(rates.fetched(Source::CentralBank.url(), ECB.as_bytes(), HOUR));
        assert!(rates.fetched(Source::UnitedNations.url(), un().as_bytes(), HOUR));
        assert_eq!(rates.per_euro("USD", 2 * HOUR), Some(1.05));
        assert!(
            rx.recv_timeout(Duration::from_millis(100)).is_err(),
            "fresh rates were asked for"
        );
        assert_eq!(rates.per_euro("USD", 100 * HOUR), Some(1.05));
        assert!(
            rx.recv_timeout(Duration::from_secs(2)).is_ok(),
            "stale rates weren't asked for"
        );
    }

    #[test]
    fn a_body_that_is_not_a_rate_list_changes_nothing() {
        let (rates, _rx) = rates(None);
        assert!(rates.fetched(Source::CentralBank.url(), ECB.as_bytes(), HOUR));
        for body in [
            "<html>Sign in to Wi-Fi</html>",
            "",
            "currency='USD' rate='-1'",
        ] {
            assert!(
                !rates.fetched(Source::CentralBank.url(), body.as_bytes(), HOUR),
                "{body}"
            );
        }
        assert!(!rates.fetched("https://example.com", ECB.as_bytes(), HOUR));
        assert_eq!(rates.per_euro("USD", HOUR), Some(1.05));
    }

    #[test]
    fn downloaded_rates_are_there_on_the_next_launch() {
        let dir = tempfile::tempdir().unwrap();
        let (rates, _rx) = self::rates(Some(dir.path().to_owned()));
        assert!(rates.fetched(Source::CentralBank.url(), ECB.as_bytes(), now_ms()));
        let (again, _rx) = self::rates(Some(dir.path().to_owned()));
        assert_eq!(again.per_euro("GBP", now_ms()), Some(0.83));
    }
}
