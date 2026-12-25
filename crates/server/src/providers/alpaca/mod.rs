//! Alpaca's free market data: US stocks and ETFs.
//!
//! Docs: <https://docs.alpaca.markets/docs/about-market-data-api> (plans and limits),
//! `/docs/streaming-market-data`, `/docs/real-time-stock-pricing-data`, `/docs/market-data-faq`
//! (delay, how bars are summed), `/reference/stockbars`, `/reference/corporateactions-1`,
//! `/us/reference/legacycalendar`, `/us/reference/get-v2-assets-1`.

mod book;
mod live;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use reqwest::{StatusCode, header::HeaderName};
use serde::Deserialize;
use tokio::sync::{mpsc, watch};

use wickit_core::{
    Bar, Calendar, Timeframe, UsDays,
    date::{self, DAY, day_of, ny, ny_time},
};

use super::{
    Backoff, Coverage, Hours, LiveEvent, NATIVE, Provider, ProviderError, ProviderInfo, Result,
    Sub, SymbolInfo, TestReport, Volume,
    drive::drive,
    http::{Answer, Http, hidden},
    limiter::Limiter,
    plain,
};
use crate::{
    clock,
    vault::{Credentials, Field, KeyForm, Secrets},
};
use book::{Book, MINUTE, coverage, day_start, fold};

pub const DATA: &str = "https://data.alpaca.markets";
pub const PAPER: &str = "https://paper-api.alpaca.markets";
pub const WS: &str = "wss://stream.data.alpaca.markets/v2/iex";

/// Full-market data must be 15 minutes old. One more allows for a clock that runs fast.
const DELAY: i64 = 16 * MINUTE;
/// The most bars one page holds.
const MOST: usize = 10_000;
/// "Since 2016".
const DAWN: i64 = 1_451_606_400;
/// Symbols end in this to include pre-market and after-hours trading.
pub const EXTENDED: &str = "_EXT";

const NOTES: &str = "US stocks and ETFs, split-adjusted. The free plan streams 30 symbols from the \
    IEX exchange only, about 2.5 % of the market's volume. Full-market prices and volume replace \
    those bars after 15 minutes. Use keys of a paper account. For your personal use: showing this \
    data to other people needs an agreement with Alpaca and the exchanges.";

const FIELDS: &[Field] = &[
    Field {
        id: "key",
        label: "API key ID",
        help: "Starts with PK for a paper account.",
        secret: false,
        required: true,
    },
    Field {
        id: "secret",
        label: "Secret key",
        help: "Shown only once, when the key is created.",
        secret: true,
        required: true,
    },
];

pub struct Alpaca {
    info: ProviderInfo,
    data: String,
    paper: String,
    ws: String,
    vault: Arc<dyn Credentials>,
    http: Http,
    backoff: Backoff,
    days: Arc<UsDays>,
    /// Today's minutes of the symbols on the live feed.
    books: Mutex<HashMap<String, Book>>,
    /// The free plan allows one websocket. Whoever holds this may open it.
    socket: tokio::sync::Mutex<()>,
}

#[derive(Deserialize)]
struct Failure {
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
struct Asset {
    symbol: String,
    #[serde(default)]
    name: String,
    exchange: String,
}

#[derive(Deserialize)]
struct CalendarDay {
    date: String,
    open: String,
    close: String,
    #[serde(default)]
    session_open: String,
    #[serde(default)]
    session_close: String,
}

#[derive(Deserialize)]
struct Page {
    /// `null` when there is nothing at all.
    #[serde(default)]
    bars: Option<HashMap<String, Vec<Row>>>,
    #[serde(default)]
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct Row {
    t: String,
    o: f64,
    h: f64,
    l: f64,
    c: f64,
    v: f64,
}

#[derive(Deserialize)]
struct Actions {
    #[serde(default)]
    corporate_actions: Splits,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Splits {
    forward_splits: Vec<Split>,
    reverse_splits: Vec<Split>,
    unit_splits: Vec<UnitSplit>,
}

#[derive(Deserialize)]
struct Split {
    ex_date: String,
}

#[derive(Deserialize)]
struct UnitSplit {
    effective_date: String,
}

/// One request for bars.
struct Ask<'a> {
    /// Comma-separated.
    symbols: &'a str,
    timeframe: &'a str,
    feed: &'a str,
    /// `from <= t < to`
    from: i64,
    to: i64,
}

fn judge(answer: Answer) -> Result<Answer> {
    if answer.status.is_success() {
        return Ok(answer);
    }
    let said = answer
        .json::<Failure>()
        .map_or_else(|_| String::new(), |f| f.message);
    Err(match answer.status {
        _ if said.contains("recent SIP data") => ProviderError::Denied(
            "Alpaca refused full-market data as too recent. Check that this computer's clock is right.".into(),
        ),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => ProviderError::Denied(
            "Alpaca did not accept the keys. Create new ones in your paper account and enter both the key ID and the secret.".into(),
        ),
        StatusCode::NOT_FOUND => ProviderError::UnknownSymbol,
        StatusCode::BAD_REQUEST if said.contains("symbol") => ProviderError::UnknownSymbol,
        status => ProviderError::Unexpected(format!("status {} {said}", status.as_u16())),
    })
}

/// Splits `AAPL_EXT` into the exchange's symbol and whether extended hours are wanted.
fn parse(native: &str) -> Result<(&str, bool)> {
    let (symbol, extended) = match native.strip_suffix(EXTENDED) {
        Some(symbol) => (symbol, true),
        None => (native, false),
    };
    plain(symbol)?;
    Ok((symbol, extended))
}

/// What to ask Alpaca for. Its own hours start on the full hour, not at the 09:30 open.
fn source(tf: Timeframe) -> Option<(Timeframe, &'static str)> {
    Some(match tf {
        Timeframe::M1 => (tf, "1Min"),
        Timeframe::M5 => (tf, "5Min"),
        Timeframe::M15 => (tf, "15Min"),
        Timeframe::M30 | Timeframe::H1 | Timeframe::H2 | Timeframe::H4 => (Timeframe::M30, "30Min"),
        Timeframe::D1 => (tf, "1Day"),
        Timeframe::W1 => return None,
    })
}

/// `09:30` or `0930`, in seconds.
fn time_of_day(s: &str) -> Option<i64> {
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    let n: i64 = digits.parse().ok().filter(|_| digits.len() == 4)?;
    Some(n / 100 * 3600 + n % 100 * 60)
}

impl Alpaca {
    /// Addresses: prices, paper trading, live prices.
    pub fn new(
        [data, paper, ws]: [String; 3],
        vault: Arc<dyn Credentials>,
        backoff: Backoff,
    ) -> Self {
        Self {
            info: ProviderInfo {
                id: "alpaca",
                name: "Alpaca",
                notes: NOTES,
                native: &NATIVE,
                page: 1000,
                deep: true,
                hours: Hours::UsStocks,
                volume: Volume::Delayed,
            },
            data,
            paper,
            ws,
            vault,
            // Documented: 200 per minute.
            http: Http::new(Limiter::new(Duration::from_millis(340), 15)),
            backoff,
            days: Arc::default(),
            books: Mutex::default(),
            socket: tokio::sync::Mutex::default(),
        }
    }

    fn keys(&self) -> Result<Secrets> {
        match self.vault.get("alpaca") {
            Ok(Some(keys)) => Ok(keys),
            Ok(None) => Err(ProviderError::Denied(
                "Add your Alpaca keys in Settings to use this source.".into(),
            )),
            Err(e) => Err(ProviderError::Denied(e.to_string())),
        }
    }

    /// Full-market data is available before this whole minute.
    fn cut() -> i64 {
        (clock::now() - DELAY).div_euclid(MINUTE) * MINUTE
    }

    async fn get(&self, keys: &Secrets, url: &str, query: &[(&str, &str)]) -> Result<Answer> {
        let headers = [
            ("apca-api-key-id", "key"),
            ("apca-api-secret-key", "secret"),
        ];
        let headers = headers.map(|(name, field)| {
            let value = hidden(keys.get(field).unwrap_or_default());
            value.map(|v| (HeaderName::from_static(name), v))
        });
        let [key, secret] = headers;
        judge(self.http.send(url, query, &[key?, secret?]).await?)
    }

    /// Loads the official trading days once. Without them the built-in holiday rules apply.
    async fn load_days(&self, keys: &Secrets) {
        if self.days.is_loaded() {
            return;
        }
        let from = DAWN / DAY;
        let to = day_of(date::civil(ny(clock::now()).0).0 + 1, 12, 31);
        if let Err(e) = self.fetch_days(keys, from, to).await {
            tracing::warn!(provider = "alpaca", error = %e, "trading days not loaded");
        }
    }

    async fn fetch_days(&self, keys: &Secrets, from: i64, to: i64) -> Result<()> {
        let url = format!("{}/v2/calendar", self.paper);
        let (start, end) = (date::iso_day(from), date::iso_day(to));
        let query = [("start", start.as_str()), ("end", end.as_str())];
        let list: Vec<CalendarDay> = self.get(keys, &url, &query).await?.json()?;
        let days: HashMap<i64, wickit_core::Hours> = list
            .iter()
            .filter_map(|d| {
                let hours = wickit_core::Hours {
                    open: time_of_day(&d.open)?,
                    close: time_of_day(&d.close)?,
                    early: time_of_day(&d.session_open).unwrap_or(4 * 3600),
                    late: time_of_day(&d.session_close).unwrap_or(20 * 3600),
                };
                Some((date::parse_day(&d.date)?, hours))
            })
            .collect();
        // Dates beyond what was sent stay with the built-in rules.
        let (Some(first), Some(last)) = (days.keys().min(), days.keys().max()) else {
            return Err(ProviderError::Unexpected("no trading days".into()));
        };
        self.days.load(*first, *last, days.clone());
        Ok(())
    }

    /// All bars of several symbols, ascending.
    async fn bars(&self, keys: &Secrets, ask: Ask<'_>) -> Result<BTreeMap<String, Vec<Bar>>> {
        let mut out: BTreeMap<String, Vec<Bar>> = BTreeMap::new();
        if ask.from >= ask.to {
            return Ok(out);
        }
        let mut token = None;
        loop {
            let (page, next) = self.page(keys, &ask, false, MOST, token).await?;
            for (symbol, bars) in page {
                out.entry(symbol).or_default().extend(bars);
            }
            if next.is_none() {
                return Ok(out);
            }
            token = next;
        }
    }

    async fn page(
        &self,
        keys: &Secrets,
        ask: &Ask<'_>,
        newest_first: bool,
        limit: usize,
        token: Option<String>,
    ) -> Result<(HashMap<String, Vec<Bar>>, Option<String>)> {
        let url = format!("{}/v2/stocks/bars", self.data);
        // Both ends are inclusive.
        let (start, end) = (date::iso(ask.from), date::iso(ask.to - 1));
        let limit = limit.to_string();
        let mut query = vec![
            ("symbols", ask.symbols),
            ("timeframe", ask.timeframe),
            ("feed", ask.feed),
            ("start", &start),
            ("end", &end),
            ("adjustment", "split"),
            ("limit", &limit),
            ("sort", if newest_first { "desc" } else { "asc" }),
        ];
        if let Some(token) = &token {
            query.push(("page_token", token));
        }
        let page: Page = self.get(keys, &url, &query).await?.json()?;
        let mut out = HashMap::new();
        for (symbol, rows) in page.bars.unwrap_or_default() {
            let mut bars = Vec::with_capacity(rows.len());
            for r in rows {
                let t = date::parse_ms(&r.t)
                    .ok_or_else(|| ProviderError::Unexpected("bad bar time".into()))?;
                let bar = Bar::new(t / 1000, r.o, r.h, r.l, r.c, r.v);
                if bar.is_sane() {
                    bars.push(bar);
                }
            }
            out.insert(symbol, bars);
        }
        Ok((out, page.next_page_token.filter(|t| !t.is_empty())))
    }

    fn calendar_for(&self, extended: bool) -> Calendar {
        Calendar::UsStocks {
            extended,
            days: self.days.clone(),
        }
    }

    /// First instant whose bar cannot be complete yet with full-market data.
    fn split_point(&self, cal: &Calendar, tf: Timeframe, cut: i64) -> i64 {
        if tf >= Timeframe::D1 {
            // A daily bar counts trades until 20:00.
            let day = ny(cut).0;
            let done = cut >= ny_time(day, 20 * 3600);
            return ny_time(day + i64::from(done), 0);
        }
        cal.bucket(tf, cut)
    }

    /// Bars from `split` on, built from minutes: full-market up to `cut`, IEX after it.
    async fn recent(
        &self,
        keys: &Secrets,
        symbol: &str,
        cal: &Calendar,
        tf: Timeframe,
        split: i64,
        cut: i64,
    ) -> Result<Vec<(Bar, Coverage)>> {
        let now = clock::now();
        if let Some(book) = self.books.lock().unwrap().get(symbol)
            && book.is_ready()
            && day_start(now) <= split
        {
            let minutes = book.minutes().filter(|b| b.t >= split);
            return Ok(fold(cal, tf, minutes, book.full_through()));
        }
        // After-hours trades count in every bar kind only if the market was open at all.
        let wide = self.calendar_for(true);
        let ask = |feed, from, to| Ask {
            symbols: symbol,
            timeframe: "1Min",
            feed,
            from,
            to,
        };
        let fetch = async |feed, from: i64, to: i64| -> Result<Vec<Bar>> {
            if from >= to || !wide.overlaps(from, to) {
                return Ok(Vec::new());
            }
            let mut all = self.bars(keys, ask(feed, from, to)).await?;
            Ok(all.remove(symbol).unwrap_or_default())
        };
        let (mut minutes, iex) =
            tokio::try_join!(fetch("sip", split, cut), fetch("iex", cut.max(split), now))?;
        minutes.extend(iex);
        Ok(fold(cal, tf, minutes, cut))
    }

    /// Full-market bars of `tf` that end before `stop`, ascending, newest `limit`.
    async fn deep(
        &self,
        keys: &Secrets,
        symbol: &str,
        cal: &Calendar,
        tf: Timeframe,
        stop: i64,
        limit: usize,
    ) -> Result<Vec<Bar>> {
        let (base, timeframe) = source(tf)
            .ok_or_else(|| ProviderError::Unexpected("weekly bars come from daily ones".into()))?;
        let ask = Ask {
            symbols: symbol,
            timeframe,
            feed: "sip",
            from: DAWN,
            to: stop,
        };
        // The oldest bar may be cut off when it is built from smaller ones.
        let need = limit + usize::from(base != tf);
        let mut raw: Vec<Bar> = Vec::new();
        let mut token = None;
        let mut exhausted = stop <= DAWN;
        let mut kept = 0;
        while kept < need && !exhausted {
            // Bars outside regular hours come along and are dropped: up to 38 half hours a day
            // since exchanges trade overnight, where 13 are wanted.
            let factor =
                (tf.secs() / base.secs()) as usize * if tf < Timeframe::D1 { 3 } else { 1 };
            let count = ((need - kept) * factor + 10).min(MOST);
            let (mut page, next) = self.page(keys, &ask, true, count, token).await?;
            raw.extend(page.remove(symbol).unwrap_or_default());
            exhausted = next.is_none();
            token = next;
            let mut sorted = raw.clone();
            sorted.reverse();
            kept = self.shape(cal, base, tf, &sorted).len();
        }
        raw.reverse();
        let mut bars = self.shape(cal, base, tf, &raw);
        if base != tf && !exhausted && !bars.is_empty() {
            bars.remove(0);
        }
        Ok(bars.split_off(bars.len().saturating_sub(limit)))
    }

    fn shape(&self, cal: &Calendar, base: Timeframe, tf: Timeframe, raw: &[Bar]) -> Vec<Bar> {
        if tf == Timeframe::D1 {
            // Alpaca stamps days with New York's midnight.
            return raw
                .iter()
                .map(|b| Bar {
                    t: ny(b.t).0 * DAY,
                    ..*b
                })
                .collect();
        }
        let open: Vec<Bar> = raw.iter().filter(|b| cal.is_open(b.t)).copied().collect();
        cal.aggregate(base, tf, &open)
    }
}

#[async_trait]
impl Provider for Alpaca {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    async fn symbols(&self) -> Result<Vec<SymbolInfo>> {
        let keys = self.keys()?;
        self.load_days(&keys).await;
        let url = format!("{}/v2/assets", self.paper);
        let query = [("status", "active"), ("asset_class", "us_equity")];
        let list: Vec<Asset> = self.get(&keys, &url, &query).await?.json()?;
        Ok(list
            .into_iter()
            // Over-the-counter prices are only sold to brokers.
            .filter(|a| a.exchange != "OTC" && plain(&a.symbol).is_ok())
            .map(|a| {
                let etf = a
                    .name
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|w| w == "ETF");
                SymbolInfo {
                    id: format!("alpaca:{}", a.symbol),
                    provider: "alpaca".into(),
                    quote: "USD".into(),
                    name: if a.name.is_empty() {
                        a.symbol.clone()
                    } else {
                        a.name
                    },
                    base: a.symbol,
                    tick: 0.01,
                    kind: if etf { "etf" } else { "stock" }.into(),
                    volume: None,
                    busier: None,
                }
            })
            .collect())
    }

    async fn history(
        &self,
        native: &str,
        tf: Timeframe,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Bar>> {
        let (symbol, extended) = parse(native)?;
        let keys = self.keys()?;
        self.load_days(&keys).await;
        let cal = self.calendar_for(extended);
        let cut = Self::cut();
        let split = self.split_point(&cal, tf, cut);
        // Where bars labelled `before` start.
        let end = before.map_or(i64::MAX, |label| {
            if tf >= Timeframe::D1 {
                ny_time(label.div_euclid(DAY), 0)
            } else {
                label
            }
        });
        let mut recent = Vec::new();
        if end > split {
            recent = self.recent(&keys, symbol, &cal, tf, split, cut).await?;
            recent.retain(|(b, _)| before.is_none_or(|label| b.t < label));
        }
        let skip = recent.len().saturating_sub(limit);
        recent.drain(..skip);
        let mut bars = Vec::new();
        if recent.len() < limit {
            let missing = limit - recent.len();
            bars = self
                .deep(&keys, symbol, &cal, tf, split.min(end), missing)
                .await?;
        }
        bars.extend(recent.into_iter().map(|(b, _)| b));
        Ok(bars)
    }

    async fn run(&self, wanted: watch::Receiver<BTreeSet<Sub>>, out: mpsc::Sender<LiveEvent>) {
        drive(self, &*self.vault, self.backoff.clone(), wanted, out).await;
    }

    fn calendar(&self, native: &str) -> Calendar {
        self.calendar_for(native.ends_with(EXTENDED))
    }

    fn settled_before(&self, native: &str, tf: Timeframe) -> i64 {
        let split = self.split_point(&self.calendar(native), tf, Self::cut());
        if tf >= Timeframe::D1 {
            tf.bucket(ny(split).0 * DAY)
        } else {
            split
        }
    }

    fn coverage(&self, native: &str, tf: Timeframe, label: i64) -> Coverage {
        self.covered(native, tf, label)
    }

    fn listed<'a>(&self, native: &'a str) -> &'a str {
        native.strip_suffix(EXTENDED).unwrap_or(native)
    }

    fn key_changes(&self) -> Option<watch::Receiver<u64>> {
        Some(self.vault.changes())
    }

    async fn split_since(&self, native: &str, since: i64) -> Result<Option<i64>> {
        let (symbol, _) = parse(native)?;
        let keys = self.keys()?;
        let url = format!("{}/v1/corporate-actions", self.data);
        let (start, end) = (
            date::iso_day(since.div_euclid(DAY)),
            date::iso_day(ny(clock::now()).0),
        );
        let query = [
            ("symbols", symbol),
            ("types", "forward_split,reverse_split,unit_split"),
            ("start", start.as_str()),
            ("end", end.as_str()),
            ("limit", "1000"),
        ];
        let found: Actions = self.get(&keys, &url, &query).await?.json()?;
        let found = found.corporate_actions;
        let dates = found
            .forward_splits
            .iter()
            .chain(&found.reverse_splits)
            .map(|s| &s.ex_date)
            .chain(found.unit_splits.iter().map(|s| &s.effective_date));
        Ok(dates
            .filter_map(|d| date::parse_day(d))
            .map(|d| d * DAY)
            .filter(|d| *d > since)
            .max())
    }

    fn key_form(&self) -> Option<KeyForm> {
        Some(KeyForm {
            fields: FIELDS,
            url: "https://app.alpaca.markets/dashboard/overview",
            steps: &[
                "Open Alpaca and sign up with your email. A paper account is free and needs nothing else.",
                "At the top of the page, switch to Paper Trading.",
                "On the right, under API Keys, press Generate New Key.",
                "Copy both values into the form below.",
            ],
        })
    }

    async fn test(&self, keys: Option<&Secrets>) -> TestReport {
        self.check(keys)
            .await
            .unwrap_or_else(|e| TestReport::from_error("Alpaca", &e))
    }
}

impl Alpaca {
    async fn check(&self, keys: Option<&Secrets>) -> Result<TestReport> {
        let keys = match keys {
            Some(keys) => keys.clone(),
            None => self.keys()?,
        };
        keys.check(FIELDS).map_err(ProviderError::Denied)?;
        let cut = Self::cut();
        let ask = Ask {
            symbols: "SPY",
            timeframe: "1Day",
            feed: "sip",
            from: cut - 10 * DAY,
            to: cut,
        };
        self.bars(&keys, ask).await?;
        let today = ny(clock::now()).0;
        match self.fetch_days(&keys, DAWN / DAY, today + 370).await {
            Ok(()) => {}
            Err(ProviderError::Denied(_)) => {
                return Ok(TestReport::bad(
                    "These keys work for prices but not for Alpaca's symbol list. They belong to a live account; create keys in your paper account instead.",
                ));
            }
            Err(e) => return Err(e),
        }
        // Testing the stream would cut off the running one: only one connection is allowed.
        let Ok(_slot) = self.socket.try_lock() else {
            return Ok(TestReport::good(
                "Connected to Alpaca. History works, and the live feed is already running.",
            ));
        };
        Ok(match live::greet(&self.ws, &keys).await {
            Ok(socket) => {
                socket.close().await;
                TestReport::good("Connected to Alpaca. History and the live IEX feed both work.")
            }
            Err(live::Greeting::Refused(why)) => TestReport::bad(why),
            // The keys are fine, only the line is taken.
            Err(live::Greeting::Busy(why)) => {
                TestReport::good(format!("Connected to Alpaca. {why}"))
            }
            Err(live::Greeting::Lost(why)) => TestReport::bad(format!(
                "History works, but the live feed cannot be reached ({why})."
            )),
        })
    }

    /// What a bar labelled `label` covers right now.
    fn covered(&self, native: &str, tf: Timeframe, label: i64) -> Coverage {
        let (symbol, _) = parse(native).unwrap_or((native, false));
        let through = self
            .books
            .lock()
            .unwrap()
            .get(symbol)
            .filter(|b| b.is_ready())
            .map_or_else(Self::cut, Book::full_through);
        let (from, to) = if tf >= Timeframe::D1 {
            let day = label.div_euclid(DAY);
            let last = if tf == Timeframe::W1 { day + 4 } else { day };
            (ny_time(day, 4 * 3600), ny_time(last, 20 * 3600))
        } else {
            self.calendar(native).span(tf, label)
        };
        coverage(from, to, through)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_and_times() {
        assert_eq!(parse("BRK.B"), Ok(("BRK.B", false)));
        assert_eq!(parse("AAPL_EXT"), Ok(("AAPL", true)));
        assert!(parse("A/B?x").is_err() && parse("_EXT").is_err());
        assert_eq!(time_of_day("09:30"), Some(34_200));
        assert_eq!(time_of_day("2000"), Some(72_000));
        assert_eq!(time_of_day(""), None);
    }
}
