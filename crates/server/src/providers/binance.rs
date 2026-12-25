use std::{
    collections::{BTreeSet, HashMap, VecDeque},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use reqwest::StatusCode;
use serde::{Deserialize, de::IgnoredAny};
use serde_json::{Value, json};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};
use wickit_core::{Bar, Timeframe};

use super::{
    Backoff, LiveEvent, NATIVE, Provider, ProviderError, ProviderInfo, Result, State, Sub,
    SymbolInfo, amount,
    http::{Answer, Http, pause},
    kind_of,
    limiter::Limiter,
    names::name_of,
    positive,
    socket::{End, Socket, keep_connected},
    soon,
};
use crate::clock;

/// Binance keeps addresses that hand out prices and nothing else. They come first: the main ones
/// refuse some countries, the United States among them.
pub const REST: &str = "https://data-api.binance.vision,https://api.binance.com";
pub const WS: &str = "wss://data-stream.binance.vision/ws,wss://stream.binance.com:9443/ws";

/// The most candles one request returns.
const PAGE: usize = 1000;
const DAY: i64 = 86_400;
const TRIES: u32 = 3;
/// A request waits this long when told to slow down. A longer wait is reported instead.
const PATIENCE: Duration = Duration::from_secs(5);
/// How long to stay away after a ban that does not say.
const BAN: Duration = Duration::from_secs(120);
/// Binance closes a connection that sends more than five messages a second.
const GAP: Duration = Duration::from_millis(300);
/// Streams per message, far below what one message may hold.
const BATCH: usize = 100;
/// Binance refuses more than 1024 streams on one connection, and closes it.
const MOST: usize = 1000;

pub struct Binance {
    info: ProviderInfo,
    rest: Vec<String>,
    /// The REST address that is in use.
    at: AtomicUsize,
    /// Binance asked to be left alone until then.
    held: Mutex<Option<Instant>>,
    ws: String,
    http: Http,
    backoff: Backoff,
}

#[derive(Deserialize)]
struct Exchange {
    symbols: Vec<Market>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Market {
    symbol: String,
    status: String,
    base_asset: String,
    quote_asset: String,
    #[serde(default)]
    filters: Vec<Filter>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Filter {
    filter_type: String,
    tick_size: Option<String>,
}

/// One market's entry in the 24-hour tickers.
#[derive(Deserialize)]
struct Day {
    symbol: String,
    volume: String,
}

/// `[open time, open, high, low, close, volume, close time, quote volume, trades, …]`,
/// times in milliseconds.
#[derive(Deserialize)]
struct Row(
    i64,
    String,
    String,
    String,
    String,
    String,
    IgnoredAny,
    IgnoredAny,
    u64,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
);

/// What one request for candles gave.
struct Candles {
    /// Rows sent, with or without trades.
    rows: usize,
    /// Open time of the oldest row.
    first: Option<i64>,
    bars: Vec<Bar>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Incoming {
    Event(Event),
    /// The answer to a request of ours.
    Answer {
        id: u64,
        #[serde(default)]
        error: Option<Value>,
    },
}

#[derive(Deserialize)]
#[serde(tag = "e")]
enum Event {
    #[serde(rename = "aggTrade")]
    Trade {
        s: String,
        a: u64,
        p: String,
        q: String,
        #[serde(rename = "T")]
        time: i64,
    },
    #[serde(rename = "24hrMiniTicker")]
    Ticker { s: String, c: String, o: String },
}

/// What Binance calls its markets.
fn known(native: &str) -> bool {
    (2..=32).contains(&native.len())
        && native
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

fn candles(rows: Vec<Row>) -> Candles {
    let (count, first) = (rows.len(), rows.iter().map(|r| r.0 / 1000).min());
    let mut bars: Vec<Bar> = rows
        .into_iter()
        // Binance fills an interval without trades with a flat candle. The other sources do not,
        // and indicators must not depend on the source of a bar.
        .filter(|row| row.8 > 0)
        .filter_map(|Row(t, o, h, l, c, v, ..)| {
            Some(Bar::new(
                t / 1000,
                o.parse().ok()?,
                h.parse().ok()?,
                l.parse().ok()?,
                c.parse().ok()?,
                v.parse().ok()?,
            ))
        })
        .filter(Bar::is_sane)
        .collect();
    bars.sort_unstable_by_key(|b| b.t);
    bars.dedup_by_key(|b| b.t);
    Candles {
        rows: count,
        first,
        bars,
    }
}

/// Base units traded in the last 24 hours, by symbol.
fn volumes(days: Vec<Day>) -> HashMap<String, f64> {
    days.into_iter()
        .filter_map(|d| Some((d.symbol, amount(&d.volume)?)))
        .collect()
}

fn markets(rows: Vec<Market>, volumes: &HashMap<String, f64>) -> Vec<SymbolInfo> {
    rows.into_iter()
        // A few markets have names in Chinese characters.
        .filter(|m| m.status == "TRADING" && known(&m.symbol))
        .map(|m| SymbolInfo {
            id: format!("binance:{}", m.symbol),
            provider: "binance".into(),
            name: name_of(&m.base_asset),
            kind: kind_of(&m.base_asset, &m.quote_asset).into(),
            tick: m
                .filters
                .iter()
                .find(|f| f.filter_type == "PRICE_FILTER")
                .and_then(|f| positive(f.tick_size.as_deref()?))
                .unwrap_or(0.01),
            volume: volumes.get(&m.symbol).copied(),
            busier: None,
            base: m.base_asset,
            quote: m.quote_asset,
        })
        .collect()
}

/// Reads an answer, or the refusal in it.
fn read<T: serde::de::DeserializeOwned>(answer: Answer) -> Result<T> {
    if answer.status.is_success() {
        return answer.json();
    }
    #[derive(Deserialize)]
    struct Refusal {
        code: i64,
    }
    Err(match answer.json::<Refusal>() {
        Ok(Refusal { code: -1121 }) => ProviderError::UnknownSymbol,
        _ => ProviderError::Unexpected(format!("status {}", answer.status.as_u16())),
    })
}

impl Binance {
    pub fn new(rest: &str, ws: String, backoff: Backoff) -> Self {
        Self {
            info: ProviderInfo {
                hours: super::Hours::Always,
                volume: super::Volume::Exchange,
                id: "binance",
                name: "Binance",
                notes: "Live trades and full history from Binance, the busiest crypto exchange. \
                        Prices are from this exchange only. It does not serve some countries.",
                native: &NATIVE,
                page: PAGE,
                deep: true,
            },
            rest: rest
                .split(',')
                .map(|a| a.trim().trim_end_matches('/').to_owned())
                .collect(),
            at: AtomicUsize::new(0),
            held: Mutex::new(None),
            ws,
            // 6000 weight a minute are allowed, and a page of candles weighs 2.
            http: Http::new(Limiter::new(Duration::from_millis(100), 10)),
            backoff,
        }
    }

    /// Waits for the next request's turn, unless Binance wants to be left alone for a while.
    async fn turn(&self) -> Result<()> {
        loop {
            self.http.turn().await;
            let held = *self.held.lock().unwrap();
            let left = held.map_or(Duration::ZERO, |until| {
                until.saturating_duration_since(Instant::now())
            });
            if left.is_zero() {
                return Ok(());
            }
            if left > PATIENCE {
                return Err(ProviderError::Busy);
            }
            tokio::time::sleep(left).await;
        }
    }

    fn hold(&self, by: Duration) {
        let until = Instant::now() + by;
        let mut held = self.held.lock().unwrap();
        *held = Some(held.map_or(until, |h| h.max(until)));
    }

    /// Asks the address in use, and moves to the other when it cannot be reached from here.
    async fn get<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<T> {
        let mut error = ProviderError::Busy;
        for attempt in 0..TRIES {
            pause(attempt).await;
            self.turn().await?;
            let at = self.at.load(Ordering::Relaxed);
            let url = format!("{}{path}", self.rest[at]);
            let elsewhere = || {
                let next = (at + 1) % self.rest.len();
                // Requests that failed together move on only once.
                let _ = self
                    .at
                    .compare_exchange(at, next, Ordering::Relaxed, Ordering::Relaxed);
            };
            let answer = match self.http.once(&url, query, &[]).await {
                Ok(answer) => answer,
                Err(e) => {
                    elsewhere();
                    error = e;
                    continue;
                }
            };
            match answer.status {
                StatusCode::TOO_MANY_REQUESTS => {
                    self.hold(answer.retry_after.unwrap_or(Duration::from_secs(2)));
                    error = ProviderError::Busy;
                }
                // Banned for a while, and every further request makes it longer.
                StatusCode::IM_A_TEAPOT => {
                    self.hold(answer.retry_after.unwrap_or(BAN));
                    return Err(ProviderError::Busy);
                }
                StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS => {
                    elsewhere();
                    error = ProviderError::Unreachable("status 451".into());
                }
                status if status.is_server_error() => {
                    let why = format!("status {}", status.as_u16());
                    error = ProviderError::Unreachable(why);
                }
                _ => return read(answer),
            }
        }
        Err(error)
    }

    /// The newest `limit` rows that open before `end`.
    async fn candles(
        &self,
        native: &str,
        tf: Timeframe,
        end: i64,
        limit: usize,
    ) -> Result<Candles> {
        let interval = tf.to_string().to_lowercase();
        let query = [
            ("symbol", native),
            ("interval", &interval),
            // Inclusive, in milliseconds.
            ("endTime", &(end * 1000 - 1).to_string()),
            ("limit", &limit.to_string()),
        ];
        let mut got = candles(self.get("/api/v3/klines", &query).await?);
        got.bars.retain(|b| b.t < end);
        Ok(got)
    }

    /// The end of the newest day with trades before `end`, to jump over long silences.
    async fn last_active(&self, native: &str, mut end: i64) -> Result<Option<i64>> {
        end = Timeframe::D1.ceil(end);
        loop {
            let days = self.candles(native, Timeframe::D1, end, PAGE).await?;
            if let Some(last) = days.bars.last() {
                return Ok(Some(last.t + DAY));
            }
            match days.first {
                Some(first) if days.rows == PAGE => end = first,
                _ => return Ok(None),
            }
        }
    }
}

#[async_trait]
impl Provider for Binance {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn tells_volume(&self) -> bool {
        true
    }

    async fn symbols(&self) -> Result<Vec<SymbolInfo>> {
        let list = [("symbolStatus", "TRADING"), ("showPermissionSets", "false")];
        let (rows, days) = tokio::join!(
            self.get::<Exchange>("/api/v3/exchangeInfo", &list),
            soon(self.get::<Vec<Day>>("/api/v3/ticker/24hr", &[("type", "MINI")])),
        );
        // The list is worth having without volumes.
        let volumes = days.map(volumes).unwrap_or_else(|e| {
            tracing::warn!(provider = "binance", error = %e, "24-hour volumes failed");
            HashMap::new()
        });
        Ok(markets(rows?.symbols, &volumes))
    }

    async fn history(
        &self,
        native: &str,
        tf: Timeframe,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Bar>> {
        if !known(native) {
            return Err(ProviderError::UnknownSymbol);
        }
        let newest = tf.next_bucket(clock::now());
        let mut end = before.map_or(newest, |b| tf.ceil(b).min(newest));
        let mut chunks: Vec<Vec<Bar>> = Vec::new();
        let mut count = 0;
        // Set once a candle was left out: then only full requests get on.
        let mut quiet = false;
        while count < limit {
            let ask = if quiet {
                PAGE
            } else {
                (limit - count).min(PAGE)
            };
            let got = self.candles(native, tf, end, ask).await?;
            quiet |= got.bars.len() < got.rows;
            let silent = got.bars.is_empty();
            count += got.bars.len();
            chunks.push(got.bars);
            // Fewer rows than asked for, flat ones included: this is the listing.
            match got.first {
                Some(first) if got.rows >= ask => end = first,
                _ => break,
            }
            if silent {
                match self.last_active(native, end).await? {
                    Some(active) => end = end.min(tf.ceil(active)),
                    None => break,
                }
            }
        }
        let bars: Vec<Bar> = chunks.into_iter().rev().flatten().collect();
        let cut = bars.len().saturating_sub(limit);
        Ok(bars[cut..].to_vec())
    }

    async fn run(&self, wanted: watch::Receiver<BTreeSet<Sub>>, out: mpsc::Sender<LiveEvent>) {
        keep_connected(
            "binance",
            &self.ws,
            self.backoff.clone(),
            wanted,
            out,
            session,
        )
        .await;
    }
}

/// Stream names, and the symbol of each.
type Streams = BTreeSet<(&'static str, String)>;

const TRADES: &str = "aggTrade";
const TICKER: &str = "miniTicker";

/// Charts are built from trades. The ticker speaks once a second, for the lists.
/// `@kline` only speaks every two seconds.
fn streams(wanted: &BTreeSet<Sub>) -> Streams {
    let all: Streams = wanted
        .iter()
        // One name that Binance cannot read would cost the whole message.
        .filter(|s| known(&s.native))
        .map(|s| {
            let stream = if s.tf.is_some() { TRADES } else { TICKER };
            (stream, s.native.clone())
        })
        .collect();
    // Trades sort first, so it is the lists that go without, never a chart.
    all.into_iter().take(MOST).collect()
}

fn request(method: &str, streams: &[&(&str, String)], id: u64) -> Value {
    let params: Vec<String> = streams
        .iter()
        .map(|(stream, native)| format!("{}@{stream}", native.to_ascii_lowercase()))
        .collect();
    json!({"method": method, "params": params, "id": id})
}

async fn session(
    mut socket: Socket,
    mut wanted: watch::Receiver<BTreeSet<Sub>>,
    out: mpsc::Sender<LiveEvent>,
) -> End {
    let mut asked = Streams::new();
    // Symbols whose trades a request asked for, until Binance confirms it.
    let mut waiting: HashMap<u64, Vec<String>> = HashMap::new();
    let mut outbox: VecDeque<Value> = VecDeque::new();
    let mut due = Instant::now();
    let mut id = 0;
    // The price 24 hours ago, by symbol.
    let mut opens = HashMap::new();
    let mut live = false;
    let mut update = true;
    loop {
        if update {
            update = false;
            let now = wanted.borrow_and_update().clone();
            if now.is_empty() {
                socket.close().await;
                return End::Idle;
            }
            let next = streams(&now);
            let remove: Vec<_> = asked.difference(&next).collect();
            let add: Vec<_> = next.difference(&asked).collect();
            for (method, change) in [("UNSUBSCRIBE", &remove), ("SUBSCRIBE", &add)] {
                for batch in change.chunks(BATCH) {
                    id += 1;
                    if method == "SUBSCRIBE" {
                        let trades = batch.iter().filter(|(stream, _)| *stream == TRADES);
                        waiting.insert(id, trades.map(|(_, native)| native.clone()).collect());
                    }
                    outbox.push_back(request(method, batch, id));
                }
            }
            // The opening price moves on while nobody listens.
            for (_, native) in remove.iter().filter(|(stream, _)| *stream == TICKER) {
                opens.remove(native);
            }
            asked = next;
        }
        if Instant::now() >= due
            && let Some(message) = outbox.pop_front()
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
                // Opening a layout changes many charts at once; one message is enough.
                tokio::time::sleep(Duration::from_millis(50)).await;
                update = true;
                continue;
            }
            () = tokio::time::sleep_until(due), if !outbox.is_empty() => continue,
            text = socket.recv() => match text {
                Ok(text) => text,
                Err(e) => return End::Lost(e),
            },
        };
        let incoming: Incoming = match serde_json::from_str(&text) {
            Ok(m) => m,
            Err(e) => {
                tracing::debug!(provider = "binance", error = %e, "message skipped");
                continue;
            }
        };
        let mut events = Vec::new();
        match incoming {
            Incoming::Answer {
                error: Some(error), ..
            } => return End::Lost(format!("request refused: {error}")),
            Incoming::Answer { id, .. } => {
                if !live {
                    live = true;
                    events.push(LiveEvent::Status { state: State::Live });
                }
                let natives = waiting.remove(&id).unwrap_or_default();
                events.extend(
                    natives
                        .into_iter()
                        .map(|native| LiveEvent::Subscribed { native, tf: None }),
                );
            }
            Incoming::Event(event) => events = translate(event, &mut opens),
        }
        for event in events {
            if out.send(event).await.is_err() {
                return End::Stop;
            }
        }
    }
}

fn translate(event: Event, opens: &mut HashMap<String, f64>) -> Vec<LiveEvent> {
    match event {
        Event::Trade { s, a, p, q, time } => {
            let (Some(price), Some(size)) = (positive(&p), amount(&q)) else {
                return Vec::new();
            };
            // The ticker only speaks once a second. A symbol with a chart moves its row in the
            // list with every trade.
            let quote = opens.get(&s).map(|&open24h| LiveEvent::Quote {
                native: s.clone(),
                last: price,
                open24h,
            });
            let trade = LiveEvent::Trade {
                native: s,
                time,
                price,
                size,
                id: a,
            };
            [Some(trade), quote].into_iter().flatten().collect()
        }
        Event::Ticker { s, c, o } => {
            let (Some(last), Some(open24h)) = (positive(&c), positive(&o)) else {
                opens.remove(&s);
                return Vec::new();
            };
            opens.insert(s.clone(), open24h);
            vec![LiveEvent::Quote {
                native: s,
                last,
                open24h,
            }]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(json: &str, opens: &mut HashMap<String, f64>) -> Vec<LiveEvent> {
        match serde_json::from_str(json).unwrap() {
            Incoming::Event(event) => translate(event, opens),
            Incoming::Answer { .. } => panic!("not an event"),
        }
    }

    #[test]
    fn klines_drop_intervals_without_trades() {
        let rows = serde_json::from_str(
            r#"[[1704067200000,"2","4","1","3","5.5",1704067259999,"16",7,"1","3","0"],
                [1704067260000,"3","3","3","3","0",1704067319999,"0",0,"0","0","0"]]"#,
        )
        .unwrap();
        let got = candles(rows);
        assert_eq!((got.rows, got.first), (2, Some(1_704_067_200)));
        assert_eq!(got.bars, [Bar::new(1_704_067_200, 2.0, 4.0, 1.0, 3.0, 5.5)]);
    }

    #[test]
    fn markets_skip_what_cannot_trade() {
        let rows: Exchange = serde_json::from_str(
            r#"{"timezone":"UTC","symbols":[
                {"symbol":"ETHUSDT","status":"TRADING","baseAsset":"ETH","quoteAsset":"USDT",
                 "filters":[{"filterType":"LOT_SIZE","stepSize":"1"},
                    {"filterType":"PRICE_FILTER","minPrice":"0.01","tickSize":"0.00100000"}]},
                {"symbol":"EURUSD","status":"TRADING","baseAsset":"EUR","quoteAsset":"USD"},
                {"symbol":"OLDUSDT","status":"BREAK","baseAsset":"OLD","quoteAsset":"USDT"},
                {"symbol":"币安USDT","status":"TRADING","baseAsset":"币安","quoteAsset":"USDT"}]}"#,
        )
        .unwrap();
        let days = serde_json::from_str(
            r#"[{"symbol":"ETHUSDT","volume":"429135.98450000","count":2},
                {"symbol":"EURUSD","volume":"-1"}]"#,
        )
        .unwrap();
        let list = markets(rows.symbols, &volumes(days));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "binance:ETHUSDT");
        assert_eq!((list[0].name.as_str(), list[0].tick), ("Ethereum", 0.001));
        assert_eq!(list[0].volume, Some(429135.9845));
        assert_eq!((list[1].tick, list[1].volume), (0.01, None));
        assert_eq!(list[1].kind, "forex");
    }

    #[test]
    fn trade_and_ticker_messages() {
        let mut opens = HashMap::new();
        let trade = r#"{"e":"aggTrade","E":1798158960123,"s":"ETHUSDT","a":123456,"p":"1560.34",
            "q":"0.5","f":1,"l":2,"T":1798158960100,"m":false}"#;
        let traded = LiveEvent::Trade {
            native: "ETHUSDT".into(),
            time: 1_798_158_960_100,
            price: 1560.34,
            size: 0.5,
            id: 123_456,
        };
        assert_eq!(parse(trade, &mut opens), std::slice::from_ref(&traded));
        let ticker = r#"{"e":"24hrMiniTicker","E":1,"s":"ETHUSDT","c":"1561","o":"1530.00",
            "h":"1","l":"1","v":"1","q":"1"}"#;
        let quote = |last| LiveEvent::Quote {
            native: "ETHUSDT".into(),
            last,
            open24h: 1530.0,
        };
        assert_eq!(parse(ticker, &mut opens), [quote(1561.0)]);
        // Once the open is known, every trade quotes too.
        assert_eq!(parse(trade, &mut opens), [traded, quote(1560.34)]);
    }

    #[test]
    fn streams_are_named_in_lower_case() {
        let sub = |native: &str, tf| Sub {
            native: native.into(),
            tf,
        };
        let wanted = [
            sub("ETHUSDT", Some(Timeframe::H1)),
            sub("ETHUSDT", Some(Timeframe::M1)),
            sub("BTCUSDT", None),
            sub("no/such", None),
        ];
        let set = streams(&wanted.into());
        let all: Vec<_> = set.iter().collect();
        assert_eq!(
            request("SUBSCRIBE", &all, 1),
            json!({"method": "SUBSCRIBE", "params": ["ethusdt@aggTrade", "btcusdt@miniTicker"], "id": 1})
        );
    }

    #[test]
    fn a_long_list_never_costs_a_chart_its_stream() {
        let mut wanted: BTreeSet<Sub> = (0..MOST + 50)
            .map(|n| Sub {
                native: format!("A{n}USDT"),
                tf: None,
            })
            .collect();
        wanted.insert(Sub {
            native: "ZZZUSDT".into(),
            tf: Some(Timeframe::M1),
        });
        let set = streams(&wanted);
        assert_eq!(set.len(), MOST);
        assert!(set.contains(&(TRADES, "ZZZUSDT".to_owned())));
    }

    #[test]
    fn refusals_are_told_apart() {
        let answer = |status, body: &str| Answer {
            status,
            location: None,
            retry_after: None,
            body: body.into(),
        };
        let unknown = answer(
            StatusCode::BAD_REQUEST,
            r#"{"code":-1121,"msg":"Invalid symbol."}"#,
        );
        assert_eq!(read::<Value>(unknown), Err(ProviderError::UnknownSymbol));
        let other = answer(StatusCode::BAD_REQUEST, r#"{"code":-1100,"msg":"x"}"#);
        assert!(matches!(
            read::<Value>(other),
            Err(ProviderError::Unexpected(_))
        ));
    }
}
