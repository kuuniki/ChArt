//! Contracts that follow stocks, indices, metals, oil and currencies, on Hyperliquid.
//! Their prices are the contract's own, so every one of them is called a contract.

use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    sync::{Arc, Mutex as Lock},
    time::Duration,
};

use async_trait::async_trait;
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::{
    sync::{Mutex, mpsc, watch},
    time::Instant,
};
use wickit_core::{Bar, Timeframe};

use super::{
    Backoff, LiveEvent, NATIVE, Provider, ProviderError, ProviderInfo, Result, State, Sub,
    SymbolInfo, amount,
    http::{Http, Verdict},
    limiter::Limiter,
    positive,
    socket::{End, Socket, keep_connected},
};
use crate::clock;

pub const REST: &str = "https://api.hyperliquid.xyz/info";
pub const WS: &str = "wss://api.hyperliquid.xyz/ws";

/// The group of markets that follow stocks and the like. Hyperliquid writes it before every name.
const GROUP: &str = "xyz";
/// Said at every chart, so that nobody takes the price for the exchange's.
const NOTICE: &str = "Contract price, not the market’s own";
/// A request returns at most this many candles, the newest of what was asked for.
const MOST_ROWS: i64 = 5000;
/// A page of bars. A request can hold more, but weighs more too.
const PAGE: usize = 1000;
/// Empty stretches in a row before a market counts as never traded.
const MOST_EMPTY: u32 = 6;
/// Requests with candles that one question for history may cost.
const MOST_WINDOWS: u32 = 16;
/// The newest bars of a chart are kept, so that asking for them again costs one small request.
/// A quiet market would cost several large ones every time. This many bars and charts are kept.
const KEEP: usize = 1500;
const MOST_TAILS: usize = 64;
const NAMES_TTL: Duration = Duration::from_secs(3600);
const NAMES_RETRY: Duration = Duration::from_secs(5);
/// Hyperliquid closes a connection that it has sent nothing to for a minute, and a quiet market
/// sends nothing. Every ping is answered, well within the silence that `Socket` allows.
const PING: Duration = Duration::from_secs(15);
/// Hyperliquid allows 2000 messages a minute.
const GAP: Duration = Duration::from_millis(40);
/// Hyperliquid allows 1000 subscriptions.
const MOST_STREAMS: usize = 900;
/// A connection that ends this soon was most likely closed for a name Hyperliquid does not know.
const SOON: Duration = Duration::from_secs(5);
/// The limit is a weight of 1200 a minute per address, and the preview at home counts against it
/// too. One turn stands for a weight of ten: 600 at once, then 540 a minute.
const TURN: Duration = Duration::from_micros(1_111_111);
const BURST: u32 = 60;

type Names = Arc<BTreeSet<String>>;

pub struct Hyperliquid {
    info: ProviderInfo,
    rest: String,
    ws: String,
    http: Http,
    backoff: Backoff,
    /// Every name Hyperliquid knows, trading or not, and when it was asked for.
    listed: Mutex<Option<(Instant, Names)>>,
    tails: Lock<HashMap<(String, Timeframe), Tail>>,
}

/// The newest bars of one chart, as they were when last asked for.
#[derive(Clone)]
struct Tail {
    /// Oldest first.
    bars: Vec<Bar>,
    /// Every candle that opens from `from` to `upto` was read.
    from: i64,
    upto: i64,
    /// Hyperliquid has nothing older.
    whole: bool,
    asked: Instant,
}

/// What a walk back through the candles found.
struct Walk {
    /// Oldest first.
    bars: Vec<Bar>,
    /// Every candle that opens from here on was read.
    from: i64,
    /// Hyperliquid has nothing older.
    whole: bool,
}

/// A candle. The time is its open time in milliseconds, `n` the number of trades.
#[derive(Deserialize)]
struct Row {
    t: i64,
    o: String,
    h: String,
    l: String,
    c: String,
    v: String,
    n: u64,
}

/// Hyperliquid fills the time between two trades with flat candles of no trades. The other sources
/// do not, and indicators must not depend on the source of a bar.
fn bar(row: &Row) -> Option<Bar> {
    let bar = Bar::new(
        row.t / 1000,
        row.o.parse().ok()?,
        row.h.parse().ok()?,
        row.l.parse().ok()?,
        row.c.parse().ok()?,
        row.v.parse().ok()?,
    );
    (row.n > 0 && bar.is_sane()).then_some(bar)
}

fn coin(native: &str) -> String {
    format!("{GROUP}:{native}")
}

/// What Hyperliquid calls its markets, after the group.
fn named(native: &str) -> bool {
    (1..=24).contains(&native.len())
        && native
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// The name without its group, or nothing for a market of another group.
fn native_of(name: &str) -> Option<&str> {
    let native = name.strip_prefix(GROUP)?.strip_prefix(':')?;
    named(native).then_some(native)
}

fn interval(tf: Timeframe) -> String {
    tf.as_str().to_ascii_lowercase()
}

/// A number, sent as one or as a string.
fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.parse().ok())
}

/// Prices have five figures that count, and no more decimals than six less those of the size.
/// A whole number always goes.
fn tick_of(price: Option<f64>, size_decimals: Option<i64>) -> f64 {
    let finest = size_decimals.map_or(0, |d| d.clamp(0, 6)) - 6;
    let figures = price
        .filter(|p| *p > 0.0)
        .map_or(finest, |p| p.log10().floor() as i64 - 4);
    let exponent = figures.max(finest).min(0);
    // Read from text, so that 0.001 is exactly the number that 0.001 is.
    format!("1e{exponent}").parse().unwrap_or(1.0)
}

struct Markets {
    names: BTreeSet<String>,
    /// What trades, the busiest first.
    symbols: Vec<SymbolInfo>,
}

/// `markets` is `[{universe: [{name, szDecimals, isDelisted?}]}, [{markPx, dayBaseVlm,
/// dayNtlVlm}]]`, in the same order. `notes` is `[[name, {category, displayName?, keywords?}]]`
/// and says what a market follows: the names alone do not tell gold from a share.
fn read_markets(markets: &Value, notes: &Value) -> Result<Markets> {
    let unreadable = || ProviderError::Unexpected("a list of markets that cannot be read".into());
    let universe = markets[0]["universe"].as_array().ok_or_else(unreadable)?;
    let days = markets[1].as_array().ok_or_else(unreadable)?;
    let about: HashMap<&str, &Value> = notes
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|n| Some((n[0].as_str()?, &n[1])))
        .collect();
    let mut names = BTreeSet::new();
    let mut found = Vec::new();
    for (i, market) in universe.iter().enumerate() {
        let Some(native) = market["name"].as_str().and_then(native_of) else {
            continue;
        };
        names.insert(native.to_owned());
        if market["isDelisted"] == true {
            continue;
        }
        let day = days.get(i).unwrap_or(&Value::Null);
        let note = about.get(&*coin(native)).copied().unwrap_or(&Value::Null);
        let (kind, label) = match note["category"].as_str() {
            Some("stocks") => ("stock", "Stock contract"),
            Some("preipo") => ("stock", "Pre-IPO contract"),
            Some("indices") => ("index", "Index contract"),
            Some("commodities") => ("commodity", "Commodity contract"),
            Some("fx") => ("forex", "Currency contract"),
            _ => ("stock", "Contract"),
        };
        // Hyperliquid shows some markets under a clearer name than the one it trades them by.
        let mut shown: String = note["displayName"]
            .as_str()
            .unwrap_or_default()
            .to_uppercase()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        if shown.is_empty() {
            shown = native.to_owned();
        }
        let pair =
            kind == "forex" && shown.len() == 6 && shown.bytes().all(|b| b.is_ascii_uppercase());
        let (base, quote) = if pair {
            shown.split_at(3)
        } else {
            (&*shown, "USD")
        };
        let lower = label.to_lowercase();
        // Hyperliquid's own words for the market, and what a search for "tesla" finds.
        let hints: Vec<String> = note["keywords"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| Some(k.as_str()?.to_lowercase()))
            .filter(|k| {
                (1..=16).contains(&k.len())
                    && k.bytes().all(|b| b.is_ascii_alphanumeric())
                    && !lower.contains(k.as_str())
            })
            .take(3)
            .collect();
        let symbol = SymbolInfo {
            id: format!("hyperliquid:{native}"),
            provider: "hyperliquid".into(),
            base: base.into(),
            quote: quote.into(),
            name: if hints.is_empty() {
                label.into()
            } else {
                format!("{label} · {}", hints.join(", "))
            },
            tick: tick_of(number(&day["markPx"]), market["szDecimals"].as_i64()),
            kind: kind.into(),
            volume: day["dayBaseVlm"].as_str().and_then(amount),
            busier: None,
        };
        let turnover = number(&day["dayNtlVlm"]).filter(|t| t.is_finite());
        found.push((turnover.unwrap_or(0.0), symbol));
    }
    // An empty search shows the list as it comes.
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(Markets {
        names,
        symbols: found.into_iter().map(|f| f.1).collect(),
    })
}

/// How many intervals to ask for next: what is missing, allowing for those without trades,
/// of which `bars` in `rows` had some so far.
fn window(missing: usize, bars: usize, rows: usize) -> i64 {
    let share = if rows == 0 {
        1.0
    } else {
        bars as f64 / rows as f64
    };
    // Without a single bar in them, the share is nothing and the window as wide as it goes.
    let wanted = (missing as f64 / share).ceil() + 8.0;
    (wanted as i64).clamp(1, MOST_ROWS)
}

impl Hyperliquid {
    pub fn new(rest: String, ws: String, backoff: Backoff) -> Self {
        Self {
            info: ProviderInfo {
                hours: super::Hours::Always,
                volume: super::Volume::Exchange,
                id: "hyperliquid",
                name: "Hyperliquid",
                notes: "Contracts that follow stocks, indices, gold, oil and currencies, traded \
                        day and night. Prices are the contract’s own and can differ from the real \
                        market’s, most of all while it is closed. Hyperliquid only hands out \
                        about the newest 5,000 bars per timeframe. Older bars appear only if this \
                        app saved them earlier.",
                native: &NATIVE,
                page: PAGE,
                // With `false` the engine would ask for a whole page on every refresh. With
                // `true` it takes a short page for the start of the series, so `history` gives
                // one only when Hyperliquid has nothing older.
                deep: true,
            },
            rest,
            ws,
            http: Http::new(Limiter::ready(TURN, BURST)),
            backoff,
            listed: Mutex::default(),
            tails: Lock::default(),
        }
    }

    /// Asks one question. A request weighs 20, and one more for every 60 candles.
    async fn ask<T: DeserializeOwned>(&self, question: Value, rows: i64) -> Result<T> {
        let turns = 2 + (rows.max(0) as u32 / 60).div_ceil(10);
        self.http
            .post(&self.rest, &question, turns, Verdict::Done)
            .await
    }

    async fn load(&self, held: &mut Option<(Instant, Names)>) -> Result<Markets> {
        let (markets, notes) = tokio::try_join!(
            self.ask::<Value>(json!({"type": "metaAndAssetCtxs", "dex": GROUP}), 0),
            self.ask::<Value>(json!({"type": "perpConciseAnnotations"}), 0),
        )?;
        let markets = read_markets(&markets, &notes)?;
        *held = Some((Instant::now(), Arc::new(markets.names.clone())));
        Ok(markets)
    }

    /// Every name Hyperliquid knows. It answers a question about an unknown one like a server
    /// that broke, and closes the connection that subscribes to it.
    async fn names(&self) -> Result<Names> {
        let mut held = self.listed.lock().await;
        if let Some((at, names)) = &*held
            && at.elapsed() < NAMES_TTL
        {
            return Ok(names.clone());
        }
        let markets = self.load(&mut held).await?;
        Ok(Arc::new(markets.names))
    }

    async fn names_at_last(&self) -> Names {
        loop {
            match self.names().await {
                Ok(names) => return names,
                Err(e) => {
                    tracing::warn!(provider = "hyperliquid", error = %e, "list of markets failed");
                    tokio::time::sleep(NAMES_RETRY).await;
                }
            }
        }
    }

    /// The candles that open from `start` to `end`, both included and on a boundary.
    async fn candles(&self, native: &str, tf: Timeframe, start: i64, end: i64) -> Result<Vec<Row>> {
        let question = json!({"type": "candleSnapshot", "req": {
            "coin": coin(native), "interval": interval(tf),
            "startTime": start * 1000, "endTime": end * 1000,
        }});
        let mut rows: Vec<Row> = self.ask(question, (end - start) / tf.secs() + 1).await?;
        rows.retain(|r| (start..=end).contains(&(r.t / 1000)));
        rows.sort_by_key(|r| r.t);
        rows.dedup_by_key(|r| r.t);
        Ok(rows)
    }

    /// Reads candles from `end` back, until `missing` bars are found or Hyperliquid has no more.
    /// `had` counts the bars and the candles of what was read before, all newer than `end`.
    async fn walk(
        &self,
        native: &str,
        tf: Timeframe,
        before: Option<i64>,
        mut end: i64,
        missing: usize,
        had: (usize, usize),
    ) -> Result<Walk> {
        let step = tf.secs();
        let mut chunks: Vec<Vec<Bar>> = Vec::new();
        let (mut count, mut seen) = (0, had.1);
        let (mut empty, mut windows) = (0, 0);
        let (mut from, mut whole) = (end + step, false);
        while count < missing && end >= 0 && !whole {
            // A short page would be taken for the start of the series.
            if windows == MOST_WINDOWS {
                return Err(ProviderError::Busy);
            }
            let size = if seen == 0 && empty > 0 {
                MOST_ROWS
            } else {
                window(missing - count, had.0 + count, seen)
            };
            let start = (end - (size - 1) * step).max(0);
            let rows = self.candles(native, tf, start, end).await?;
            from = start;
            end = start - step;
            let Some(first) = rows.first().map(|r| r.t / 1000) else {
                // Hyperliquid has a candle for every interval from its first trade to its last.
                // So after some rows, none is the end of what it has. Before any, the last
                // trade may lie further back.
                empty += 1;
                whole = seen > 0 || empty == MOST_EMPTY;
                continue;
            };
            windows += 1;
            seen += rows.len();
            let bars: Vec<Bar> = rows
                .iter()
                .filter_map(bar)
                .filter(|b| before.is_none_or(|before| b.t < before))
                .collect();
            count += bars.len();
            chunks.push(bars);
            // It begins later than asked: there is nothing before.
            whole = first > start;
        }
        Ok(Walk {
            bars: chunks.into_iter().rev().flatten().collect(),
            from,
            whole: whole || end < 0,
        })
    }

    /// The newest `limit` bars. What was read before is kept, and only the candles since are
    /// asked for again: the last of them could still change.
    async fn newest(&self, native: &str, tf: Timeframe, limit: usize) -> Result<Vec<Bar>> {
        let step = tf.secs();
        let current = tf.bucket(clock::now());
        let key = (native.to_owned(), tf);
        let held = self.tails.lock().unwrap().get(&key).cloned();
        let mut tail = match held {
            Some(mut tail) if (0..=PAGE as i64 * step).contains(&(current - tail.upto)) => {
                let start = (tail.upto - step).max(tail.from);
                let rows = self.candles(native, tf, start, current).await?;
                if let Some(first) = rows.first().map(|r| r.t / 1000) {
                    tail.bars.retain(|b| b.t < first);
                    tail.bars.extend(rows.iter().filter_map(bar));
                }
                tail.upto = current;
                tail
            }
            _ => Tail {
                bars: Vec::new(),
                from: current + step,
                upto: current,
                whole: false,
                asked: Instant::now(),
            },
        };
        if tail.bars.len() < limit && !tail.whole {
            let had = (
                tail.bars.len(),
                ((tail.upto - tail.from) / step + 1) as usize,
            );
            let missing = limit - tail.bars.len();
            let mut walk = self
                .walk(native, tf, None, tail.from - step, missing, had)
                .await?;
            walk.bars.append(&mut tail.bars);
            (tail.bars, tail.from, tail.whole) = (walk.bars, walk.from, walk.whole);
        }
        let cut = tail.bars.len().saturating_sub(limit);
        let bars = tail.bars[cut..].to_vec();
        self.keep(key, tail);
        Ok(bars)
    }

    fn keep(&self, key: (String, Timeframe), mut tail: Tail) {
        if let Some(cut) = tail.bars.len().checked_sub(KEEP + 1) {
            tail.bars.drain(..=cut);
            (tail.from, tail.whole) = (tail.bars[0].t, false);
        }
        tail.asked = Instant::now();
        let mut tails = self.tails.lock().unwrap();
        if tails.len() >= MOST_TAILS && !tails.contains_key(&key) {
            // The one not asked for the longest makes room.
            let oldest = tails.iter().min_by_key(|(_, t)| t.asked);
            if let Some(oldest) = oldest.map(|(k, _)| k.clone()) {
                tails.remove(&oldest);
            }
        }
        tails.insert(key, tail);
    }

    async fn session(
        &self,
        socket: Socket,
        wanted: watch::Receiver<BTreeSet<Sub>>,
        out: mpsc::Sender<LiveEvent>,
    ) -> End {
        let opened = Instant::now();
        let end = self.talk(socket, wanted, out).await;
        if matches!(end, End::Lost(_)) && opened.elapsed() < SOON {
            *self.listed.lock().await = None;
        }
        end
    }

    async fn talk(
        &self,
        mut socket: Socket,
        mut wanted: watch::Receiver<BTreeSet<Sub>>,
        out: mpsc::Sender<LiveEvent>,
    ) -> End {
        if out
            .send(LiveEvent::Status { state: State::Live })
            .await
            .is_err()
        {
            return End::Stop;
        }
        let mut session = Session::default();
        // Nothing is subscribed before the names are known.
        let mut looking = None;
        let mut due = Instant::now();
        let mut ping = Instant::now() + PING;
        let mut update = true;
        loop {
            if update {
                update = false;
                if wanted.borrow_and_update().is_empty() {
                    socket.close().await;
                    return End::Idle;
                }
                if looking.is_none() {
                    looking = Some(Box::pin(self.names_at_last()));
                }
            }
            if Instant::now() >= ping {
                session.outbox.push_front(json!({"method": "ping"}));
                ping = Instant::now() + PING;
            }
            if Instant::now() >= due
                && let Some(message) = session.outbox.pop_front()
            {
                if let Err(e) = socket.send(&message).await {
                    return End::Lost(e);
                }
                due = Instant::now() + GAP;
            }
            let text = tokio::select! {
                changed = wanted.changed() => {
                    if changed.is_err() {
                        socket.close().await;
                        return End::Stop;
                    }
                    // Opening a layout changes many charts at once; look at them together.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    update = true;
                    continue;
                }
                names = async { looking.as_mut().expect("guarded").await }, if looking.is_some() => {
                    looking = None;
                    let now = wanted.borrow().clone();
                    session.change(&now, &names);
                    continue;
                }
                () = tokio::time::sleep_until(due), if !session.outbox.is_empty() => continue,
                () = tokio::time::sleep_until(ping) => continue,
                text = socket.recv() => match text {
                    Ok(text) => text,
                    Err(e) => return End::Lost(e),
                },
            };
            for event in session.receive(&text) {
                if out.send(event).await.is_err() {
                    return End::Stop;
                }
            }
        }
    }
}

#[async_trait]
impl Provider for Hyperliquid {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn tells_volume(&self) -> bool {
        true
    }

    async fn symbols(&self) -> Result<Vec<SymbolInfo>> {
        let mut held = self.listed.lock().await;
        Ok(self.load(&mut held).await?.symbols)
    }

    async fn history(
        &self,
        native: &str,
        tf: Timeframe,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Bar>> {
        if !named(native) {
            return Err(ProviderError::UnknownSymbol);
        }
        // Without the list of names, the question is asked anyway.
        if self.names().await.is_ok_and(|n| !n.contains(native)) {
            return Err(ProviderError::UnknownSymbol);
        }
        let Some(before) = before else {
            return self.newest(native, tf, limit).await;
        };
        let current = tf.bucket(clock::now());
        // The candle at `before` itself only shows that candles reach that far.
        let end = tf.ceil(before).min(current);
        let walk = self
            .walk(native, tf, Some(before), end, limit, (0, 0))
            .await?;
        let cut = walk.bars.len().saturating_sub(limit);
        Ok(walk.bars[cut..].to_vec())
    }

    async fn run(&self, wanted: watch::Receiver<BTreeSet<Sub>>, out: mpsc::Sender<LiveEvent>) {
        keep_connected(
            "hyperliquid",
            &self.ws,
            self.backoff.clone(),
            wanted,
            out,
            |socket, wanted, out| self.session(socket, wanted, out),
        )
        .await;
    }
}

/// One subscription. The order is that of subscribing: charts come first.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Stream {
    Candle(String, Timeframe),
    /// The last trade is the price of a list.
    Trades(String),
    /// The figures of the day, which hold the price of a day ago.
    Day(String),
}

impl Stream {
    fn request(&self, method: &str) -> Value {
        let subscription = match self {
            Self::Candle(native, tf) => {
                json!({"type": "candle", "coin": coin(native), "interval": interval(*tf)})
            }
            Self::Trades(native) => json!({"type": "trades", "coin": coin(native)}),
            Self::Day(native) => json!({"type": "activeAssetCtx", "coin": coin(native)}),
        };
        json!({"method": method, "subscription": subscription})
    }
}

/// What to subscribe to, in order, and the wanted names that Hyperliquid does not know.
/// One such name would cost the connection, so it is never sent.
fn plan<'a>(
    wanted: &'a BTreeSet<Sub>,
    names: &BTreeSet<String>,
) -> (Vec<Stream>, BTreeSet<&'a str>) {
    let mut unknown = BTreeSet::new();
    let mut charts = Vec::new();
    let mut quotes = Vec::new();
    for sub in wanted {
        let native = sub.native.as_str();
        if !names.contains(native) {
            unknown.insert(native);
            continue;
        }
        match sub.tf {
            Some(tf) => charts.push(Stream::Candle(native.into(), tf)),
            None => quotes.push(native),
        }
    }
    charts.truncate(MOST_STREAMS);
    for native in quotes {
        if charts.len() + 2 > MOST_STREAMS {
            break;
        }
        charts.push(Stream::Trades(native.into()));
        charts.push(Stream::Day(native.into()));
    }
    (charts, unknown)
}

#[derive(Deserialize)]
struct Incoming {
    channel: String,
    #[serde(default)]
    data: Value,
}

/// What one connection has asked for and heard.
#[derive(Default)]
struct Session {
    asked: BTreeSet<Stream>,
    /// Messages still to be sent.
    outbox: VecDeque<Value>,
    refused: BTreeSet<String>,
    /// The last trade and the price a day ago, and what was last made of them.
    lasts: HashMap<String, f64>,
    opens: HashMap<String, f64>,
    quoted: HashMap<String, (f64, f64)>,
    /// Streams were left out for want of room, and that was said.
    full: bool,
}

impl Session {
    fn change(&mut self, wanted: &BTreeSet<Sub>, names: &BTreeSet<String>) {
        let (streams, unknown) = plan(wanted, names);
        for native in unknown {
            if self.refused.insert(native.to_owned()) {
                tracing::warn!(provider = "hyperliquid", native, "not listed");
            }
        }
        let next: BTreeSet<Stream> = streams.iter().cloned().collect();
        let known = wanted.iter().filter(|s| names.contains(&s.native));
        let all: usize = known.map(|s| if s.tf.is_some() { 1 } else { 2 }).sum();
        let full = all > next.len();
        if full && !self.full {
            let left = all - next.len();
            tracing::warn!(provider = "hyperliquid", left, "too many streams, left out");
        }
        self.full = full;
        // First what goes, so that the limit is never passed on the way.
        for stream in self.asked.difference(&next) {
            self.outbox.push_back(stream.request("unsubscribe"));
            // The price of a day ago moves on while nobody listens.
            match stream {
                Stream::Candle(..) => {}
                Stream::Trades(native) => {
                    self.lasts.remove(native);
                    self.quoted.remove(native);
                }
                Stream::Day(native) => {
                    self.opens.remove(native);
                    self.quoted.remove(native);
                }
            }
        }
        for stream in streams {
            if !self.asked.contains(&stream) {
                self.outbox.push_back(stream.request("subscribe"));
            }
        }
        self.asked = next;
    }

    fn receive(&mut self, text: &str) -> Vec<LiveEvent> {
        let Ok(Incoming { channel, data }) = serde_json::from_str(text) else {
            tracing::debug!(provider = "hyperliquid", "message skipped");
            return Vec::new();
        };
        match channel.as_str() {
            "subscriptionResponse" => self.confirmed(&data),
            "candle" => self.candle(&data).into_iter().collect(),
            "trades" => self.trades(&data).into_iter().collect(),
            "activeAssetCtx" => self.day(&data).into_iter().collect(),
            // Among them "Already subscribed", which does no harm.
            "error" => {
                tracing::debug!(provider = "hyperliquid", error = %data, "refused");
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn charted(&self, coin: &Value, tf: &Value) -> Option<(String, Timeframe)> {
        let native = native_of(coin.as_str()?)?.to_owned();
        let tf = NATIVE.into_iter().find(|n| *tf == interval(*n))?;
        let stream = Stream::Candle(native.clone(), tf);
        self.asked.contains(&stream).then_some((native, tf))
    }

    /// Hyperliquid sends no candle until the next trade, so the hub fetches the bars up to now.
    fn confirmed(&self, data: &Value) -> Vec<LiveEvent> {
        let asked = &data["subscription"];
        if data["method"] != "subscribe" || asked["type"] != "candle" {
            return Vec::new();
        }
        let Some((native, tf)) = self.charted(&asked["coin"], &asked["interval"]) else {
            return Vec::new();
        };
        // The hub drops a symbol's notice with every new subscription.
        vec![
            LiveEvent::Subscribed {
                native: native.clone(),
                tf: Some(tf),
            },
            LiveEvent::Notice {
                native: Some(native),
                message: Some(NOTICE.into()),
            },
        ]
    }

    /// Every message is the whole bar as it stands.
    fn candle(&self, data: &Value) -> Option<LiveEvent> {
        let (native, tf) = self.charted(&data["s"], &data["i"])?;
        let bar = bar(&Row::deserialize(data).ok()?)?;
        Some(LiveEvent::Bar { native, tf, bar })
    }

    /// The first message holds the trades made before, the later ones new trades.
    fn trades(&mut self, data: &Value) -> Option<LiveEvent> {
        let newest = data.as_array()?.iter().max_by_key(|t| t["time"].as_i64())?;
        let native = native_of(newest["coin"].as_str()?)?.to_owned();
        let price = positive(newest["px"].as_str()?)?;
        if !self.asked.contains(&Stream::Trades(native.clone())) {
            return None;
        }
        self.lasts.insert(native.clone(), price);
        self.quote(native)
    }

    /// Once a second, whether or not anything changed.
    fn day(&mut self, data: &Value) -> Option<LiveEvent> {
        let native = native_of(data["coin"].as_str()?)?.to_owned();
        let open = positive(data["ctx"]["prevDayPx"].as_str()?)?;
        if !self.asked.contains(&Stream::Day(native.clone())) {
            return None;
        }
        self.opens.insert(native.clone(), open);
        self.quote(native)
    }

    /// A quote once both halves are known, and again when one of them changes.
    fn quote(&mut self, native: String) -> Option<LiveEvent> {
        let now = (*self.lasts.get(&native)?, *self.opens.get(&native)?);
        if self.quoted.insert(native.clone(), now) == Some(now) {
            return None;
        }
        Some(LiveEvent::Quote {
            native,
            last: now.0,
            open24h: now.1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Timeframe::*;

    fn row(json: Value) -> Row {
        Row::deserialize(json).unwrap()
    }

    fn sub(native: &str, tf: Option<Timeframe>) -> Sub {
        Sub {
            native: native.into(),
            tf,
        }
    }

    fn names(all: &[&str]) -> BTreeSet<String> {
        all.iter().map(|n| (*n).to_owned()).collect()
    }

    fn sent(session: &mut Session) -> Vec<(String, String, String)> {
        session
            .outbox
            .drain(..)
            .map(|m| {
                let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
                let s = &m["subscription"];
                (text(&m["method"]), text(&s["type"]), text(&s["coin"]))
            })
            .collect()
    }

    fn message(method: &str, kind: &str, coin: &str) -> (String, String, String) {
        (method.into(), kind.into(), coin.into())
    }

    #[test]
    fn a_candle_without_trades_is_no_bar() {
        let traded = json!({"t":60000,"T":119999,"s":"xyz:X","i":"1m",
            "o":"2","c":"3","h":"4","l":"1","v":"5.5","n":7});
        assert_eq!(
            bar(&row(traded)),
            Some(Bar::new(60, 2.0, 4.0, 1.0, 3.0, 5.5))
        );
        let flat = json!({"t":120000,"o":"3","c":"3","h":"3","l":"3","v":"0.0","n":0});
        assert_eq!(bar(&row(flat)), None);
        let senseless = json!({"t":180000,"o":"3","c":"3","h":"2","l":"3","v":"1","n":1});
        assert_eq!(bar(&row(senseless)), None);
    }

    fn markets() -> Value {
        let market = |name: &str, decimals: i64| json!({"name": name, "szDecimals": decimals});
        let day = |price: &str, base: &str, turnover: &str| json!({"markPx": price, "dayBaseVlm": base, "dayNtlVlm": turnover});
        let mut old = market("xyz:OLD", 2);
        old["isDelisted"] = json!(true);
        json!([
            {"universe": [
                market("xyz:X", 3), market("xyz:GOLD", 4), market("xyz:CL", 3),
                market("xyz:JPY", 2), market("xyz:SP500", 3), old,
                market("xyz:OPENAI", 3), market("xyz:NEW", 1), market("flx:TSLA", 2),
                market("xyz:odd name", 2),
            ]},
            [
                day("392.59", "13842.6", "5400000"),
                day("3641.1", "4297.1", "15600000"),
                day("80.632", "192912.9", "15500000"),
                day("161.76", "10324.17", "1670000"),
                day("7417.5", "24492.2", "181000000"),
                day("20.0", "0.0", "0.0"),
                day("1614.1", "", "2900000"),
                day("0.99719", "5", "5"),
                day("400", "1", "400"),
                day("1", "1", "1"),
            ]
        ])
    }

    fn notes() -> Value {
        json!([
            ["xyz:X", {"category": "stocks", "keywords": ["tesla", "ev"]}],
            ["xyz:GOLD", {"category": "commodities", "keywords": ["xau", "bullion"]}],
            ["xyz:CL", {"category": "commodities", "displayName": "WTIOIL",
                "keywords": ["crude", "cl"]}],
            ["xyz:JPY", {"category": "fx", "displayName": "USDJPY",
                "keywords": ["yen", "currency"]}],
            ["xyz:SP500", {"category": "indices", "displayName": "S&P500",
                "keywords": ["spx", "es"]}],
            ["xyz:OPENAI", {"category": "preipo",
                "keywords": ["oai", "chatgpt", "not a word", "sam", "four"]}],
            ["flx:TSLA", {"category": "stocks"}],
            "nonsense",
        ])
    }

    #[test]
    fn markets_are_contracts_each_said_to_be_one_the_busiest_first() {
        let got = read_markets(&markets(), &notes()).unwrap();
        let list: Vec<_> = got
            .symbols
            .iter()
            .map(|s| {
                (
                    s.native(),
                    (s.base.as_str(), s.quote.as_str()),
                    s.name.as_str(),
                    (s.kind.as_str(), s.tick, s.volume),
                )
            })
            .collect();
        assert_eq!(
            list,
            [
                (
                    "SP500",
                    ("SP500", "USD"),
                    "Index contract · spx, es",
                    ("index", 0.1, Some(24492.2))
                ),
                (
                    "GOLD",
                    ("GOLD", "USD"),
                    "Commodity contract · xau, bullion",
                    ("commodity", 0.1, Some(4297.1))
                ),
                (
                    "CL",
                    ("WTIOIL", "USD"),
                    "Commodity contract · crude, cl",
                    ("commodity", 0.001, Some(192912.9))
                ),
                (
                    "X",
                    ("X", "USD"),
                    "Stock contract · tesla, ev",
                    ("stock", 0.01, Some(13842.6))
                ),
                (
                    "OPENAI",
                    ("OPENAI", "USD"),
                    "Pre-IPO contract · oai, chatgpt, sam",
                    ("stock", 0.1, None)
                ),
                // The pair as it is quoted: yen for a dollar.
                (
                    "JPY",
                    ("USD", "JPY"),
                    "Currency contract · yen",
                    ("forex", 0.01, Some(10324.17))
                ),
                // Nothing says what it follows.
                (
                    "NEW",
                    ("NEW", "USD"),
                    "Contract",
                    ("stock", 0.00001, Some(5.0))
                ),
            ]
        );
        // A market that no longer trades is still a name Hyperliquid knows.
        let all = ["CL", "GOLD", "JPY", "NEW", "OLD", "OPENAI", "SP500", "X"];
        assert_eq!(got.names, names(&all));
        assert_eq!(got.symbols[0].id, "hyperliquid:SP500");
        assert!(read_markets(&json!({}), &notes()).is_err());
        let bare = read_markets(&markets(), &Value::Null).unwrap();
        assert!(bare.symbols.iter().all(|s| s.name == "Contract"));
    }

    #[test]
    fn charts_are_asked_for_first_then_the_price_and_the_day_of_every_symbol() {
        let known = names(&["X", "GOLD", "OLD"]);
        let mut session = Session::default();
        let wanted = [
            sub("GOLD", None),
            sub("X", None),
            sub("X", Some(M1)),
            sub("NOPE", Some(H1)),
            sub("NOPE", None),
            sub("flx:TSLA", None),
        ];
        session.change(&wanted.into(), &known);
        assert_eq!(
            sent(&mut session),
            [
                message("subscribe", "candle", "xyz:X"),
                message("subscribe", "trades", "xyz:GOLD"),
                message("subscribe", "activeAssetCtx", "xyz:GOLD"),
                message("subscribe", "trades", "xyz:X"),
                message("subscribe", "activeAssetCtx", "xyz:X"),
            ]
        );
        assert_eq!(session.refused, names(&["NOPE", "flx:TSLA"]));
        session.change(&[sub("X", None), sub("OLD", Some(H4))].into(), &known);
        assert_eq!(
            sent(&mut session),
            [
                message("unsubscribe", "candle", "xyz:X"),
                message("unsubscribe", "trades", "xyz:GOLD"),
                message("unsubscribe", "activeAssetCtx", "xyz:GOLD"),
                message("subscribe", "candle", "xyz:OLD"),
            ]
        );
        assert_eq!(
            Stream::Candle("X".into(), D1).request("subscribe"),
            json!({"method": "subscribe",
                "subscription": {"type": "candle", "coin": "xyz:X", "interval": "1d"}})
        );
    }

    #[test]
    fn a_long_list_never_costs_a_chart_its_stream() {
        let all: Vec<String> = (0..600).map(|n| format!("A{n}")).collect();
        let known: BTreeSet<String> = all.iter().cloned().chain(["ZZZ".into()]).collect();
        let mut wanted: BTreeSet<Sub> = all.iter().map(|n| sub(n, None)).collect();
        wanted.insert(sub("ZZZ", Some(M1)));
        let (streams, _) = plan(&wanted, &known);
        assert_eq!(streams.len(), MOST_STREAMS - 1, "quotes go in pairs");
        assert_eq!(streams[0], Stream::Candle("ZZZ".into(), M1));
    }

    fn charting() -> Session {
        let mut session = Session::default();
        session.change(&[sub("X", Some(M1)), sub("X", None)].into(), &names(&["X"]));
        session
    }

    #[test]
    fn each_new_subscription_of_a_chart_is_followed_by_the_notice() {
        let mut session = charting();
        let answer = |method: &str, subscription: Value| {
            json!({"channel": "subscriptionResponse",
                "data": {"method": method, "subscription": subscription}})
            .to_string()
        };
        let candle = json!({"type": "candle", "coin": "xyz:X", "interval": "1m"});
        assert_eq!(
            session.receive(&answer("subscribe", candle.clone())),
            [
                LiveEvent::Subscribed {
                    native: "X".into(),
                    tf: Some(M1)
                },
                LiveEvent::Notice {
                    native: Some("X".into()),
                    message: Some(NOTICE.into())
                },
            ]
        );
        for quiet in [
            answer("unsubscribe", candle),
            answer("subscribe", json!({"type": "trades", "coin": "xyz:X"})),
            answer(
                "subscribe",
                json!({"type": "activeAssetCtx", "coin": "xyz:X"}),
            ),
            json!({"channel": "pong"}).to_string(),
            json!({"channel": "error", "data": "Already subscribed: {}"}).to_string(),
            "nonsense".into(),
        ] {
            assert!(session.receive(&quiet).is_empty(), "{quiet}");
        }
    }

    #[test]
    fn every_candle_is_the_bar_it_is() {
        let mut session = charting();
        let candle = |coin: &str, interval: &str, n: u64| {
            json!({"channel": "candle", "data": {"t": 60000, "T": 119999, "s": coin,
                "i": interval, "o": "10", "c": "11", "h": "12", "l": "9", "v": "0.5", "n": n}})
            .to_string()
        };
        assert_eq!(
            session.receive(&candle("xyz:X", "1m", 2)),
            [LiveEvent::Bar {
                native: "X".into(),
                tf: M1,
                bar: Bar::new(60, 10.0, 12.0, 9.0, 11.0, 0.5),
            }]
        );
        // Not wanted, or without trades.
        for other in [
            candle("xyz:GOLD", "1m", 2),
            candle("xyz:X", "5m", 2),
            candle("xyz:X", "1m", 0),
        ] {
            assert!(session.receive(&other).is_empty(), "{other}");
        }
    }

    #[test]
    fn the_last_trade_is_the_price_and_the_days_figures_hold_that_of_a_day_ago() {
        let mut session = charting();
        let trades = |list: &[(&str, i64)]| {
            let data: Vec<Value> = list
                .iter()
                .map(|(px, time)| json!({"coin": "xyz:X", "px": px, "sz": "0.5", "time": time}))
                .collect();
            json!({"channel": "trades", "data": data}).to_string()
        };
        let day = |open: &str| {
            json!({"channel": "activeAssetCtx",
                "data": {"coin": "xyz:X", "ctx": {"prevDayPx": open, "markPx": "1"}}})
            .to_string()
        };
        let quote = |last, open24h| LiveEvent::Quote {
            native: "X".into(),
            last,
            open24h,
        };
        let snapshot = trades(&[("390.1", 1000), ("392.5", 3000), ("391", 2000)]);
        assert!(session.receive(&snapshot).is_empty(), "no day yet");
        assert_eq!(session.receive(&day("395.91")), [quote(392.5, 395.91)]);
        assert!(
            session.receive(&day("395.91")).is_empty(),
            "nothing changed"
        );
        assert_eq!(
            session.receive(&trades(&[("392.6", 4000)])),
            [quote(392.6, 395.91)]
        );
        assert!(session.receive(&trades(&[])).is_empty());
        assert_eq!(session.receive(&day("396")), [quote(392.6, 396.0)]);

        // Asked for again later, both halves are waited for again.
        let known = names(&["X"]);
        session.change(&[sub("X", Some(M1))].into(), &known);
        assert!(session.receive(&trades(&[("400", 5000)])).is_empty());
        session.change(&[sub("X", None)].into(), &known);
        assert!(
            session.receive(&day("396")).is_empty(),
            "the old price is gone"
        );
        assert_eq!(
            session.receive(&trades(&[("392.6", 6000)])),
            [quote(392.6, 396.0)]
        );
    }

    #[test]
    fn a_window_allows_for_the_quiet_intervals() {
        assert_eq!(window(500, 0, 0), 508);
        assert_eq!(window(250, 250, 1000), 1008);
        assert_eq!(window(10, 0, 100), MOST_ROWS);
        assert_eq!(window(9000, 0, 0), MOST_ROWS);
    }

    #[test]
    fn ticks_follow_the_price_and_the_size() {
        assert_eq!(tick_of(Some(392.59), Some(3)), 0.01);
        assert_eq!(tick_of(Some(0.012), Some(1)), 0.00001);
        assert_eq!(tick_of(Some(250_000.0), Some(2)), 1.0);
        assert_eq!(tick_of(None, None), 0.000001);
    }
}
