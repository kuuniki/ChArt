use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use async_trait::async_trait;
use serde::{Deserialize, de::IgnoredAny};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};
use wickit_core::{Bar, Timeframe, date};

use super::{
    Backoff, LiveEvent, Provider, ProviderError, ProviderInfo, Result, State, Sub, SymbolInfo,
    amount,
    http::{Http, Verdict},
    kind_of,
    limiter::Limiter,
    names::name_of,
    positive,
    socket::{End, Socket, keep_connected},
    soon,
};
use crate::clock;

pub const REST: &str = "https://api.kraken.com";
pub const WS: &str = "wss://ws.kraken.com/v2";

const NATIVE: &[Timeframe] = &[
    Timeframe::M1,
    Timeframe::M5,
    Timeframe::M15,
    Timeframe::M30,
    Timeframe::H1,
    Timeframe::H4,
    Timeframe::D1,
];
/// A snapshot can hold hundreds of bars. REST covers the rest.
const SNAPSHOT_BARS: usize = 3;

pub struct Kraken {
    info: ProviderInfo,
    rest: String,
    ws: String,
    http: Http,
    backoff: Backoff,
}

#[derive(Deserialize)]
struct Answer<T> {
    #[serde(default)]
    error: Vec<String>,
    result: Option<T>,
}

#[derive(Deserialize)]
struct Pair {
    wsname: Option<String>,
    tick_size: Option<String>,
    #[serde(default)]
    pair_decimals: i32,
    #[serde(default)]
    status: String,
}

#[derive(Deserialize)]
struct Summary {
    /// Volume: today, and the last 24 hours.
    #[serde(default)]
    v: Vec<String>,
}

/// `[time, open, high, low, close, vwap, volume, trades]`
#[derive(Deserialize)]
struct Row(i64, String, String, String, String, IgnoredAny, String, u64);

#[derive(Deserialize)]
#[serde(untagged)]
enum Entry {
    Rows(Vec<Row>),
    /// The `last` cursor.
    Cursor(IgnoredAny),
}

fn judge<T>(answer: Answer<T>) -> Verdict<T> {
    if let Some(error) = answer.error.first() {
        return if error.contains("Rate limit") || error.contains("Too many requests") {
            Verdict::Slow
        } else if error.contains("Unknown asset pair") {
            Verdict::Fail(ProviderError::UnknownSymbol)
        } else if error.contains("Unavailable") || error.contains("Busy") {
            Verdict::Fail(ProviderError::Unreachable(error.clone()))
        } else {
            Verdict::Fail(ProviderError::Unexpected(error.clone()))
        };
    }
    match answer.result {
        Some(result) => Verdict::Done(result),
        None => Verdict::Fail(ProviderError::Unexpected("no result".into())),
    }
}

fn bars(answer: Answer<BTreeMap<String, Entry>>) -> Verdict<Vec<Bar>> {
    let entries = match judge(answer) {
        Verdict::Done(entries) => entries,
        Verdict::Slow => return Verdict::Slow,
        Verdict::Fail(e) => return Verdict::Fail(e),
    };
    let rows = entries.into_values().find_map(|e| match e {
        Entry::Rows(rows) => Some(rows),
        Entry::Cursor(_) => None,
    });
    let bars = rows
        .unwrap_or_default()
        .into_iter()
        // Kraken fills silent intervals with flat bars. Coinbase and the live feed do not, and
        // indicators must not depend on the source of a bar.
        .filter(|row| row.7 > 0)
        .filter_map(|Row(t, o, h, l, c, _, v, _)| {
            Some(Bar::new(
                t,
                o.parse().ok()?,
                h.parse().ok()?,
                l.parse().ok()?,
                c.parse().ok()?,
                v.parse().ok()?,
            ))
        })
        .filter(Bar::is_sane)
        .collect();
    Verdict::Done(bars)
}

/// REST still calls bitcoin XBT and dogecoin XDG; the v2 feed uses the common names.
fn common(code: &str) -> &str {
    match code {
        "XBT" => "BTC",
        "XDG" => "DOGE",
        other => other,
    }
}

/// Base units traded in the last 24 hours, by the same keys as the pairs.
fn volumes(rows: BTreeMap<String, Summary>) -> BTreeMap<String, f64> {
    rows.into_iter()
        .filter_map(|(key, s)| Some((key, amount(s.v.get(1)?)?)))
        .collect()
}

fn pairs(rows: BTreeMap<String, Pair>, volumes: &BTreeMap<String, f64>) -> Vec<SymbolInfo> {
    rows.into_iter()
        .filter(|(_, p)| p.status != "cancel_only")
        .filter_map(|(key, p)| {
            let (base, quote) = p.wsname.as_deref()?.split_once('/')?;
            let (base, quote) = (common(base), common(quote));
            Some(SymbolInfo {
                id: format!("kraken:{base}/{quote}"),
                provider: "kraken".into(),
                base: base.into(),
                quote: quote.into(),
                name: name_of(base),
                tick: p
                    .tick_size
                    .as_deref()
                    .and_then(positive)
                    .unwrap_or_else(|| 10f64.powi(-p.pair_decimals)),
                kind: kind_of(base, quote).into(),
                volume: volumes.get(&key).copied(),
                busier: None,
            })
        })
        .collect()
}

impl Kraken {
    pub fn new(rest: String, ws: String, backoff: Backoff) -> Self {
        Self {
            info: ProviderInfo {
                hours: super::Hours::Always,
                volume: super::Volume::Exchange,
                id: "kraken",
                name: "Kraken",
                notes: "Live bars. Kraken only hands out the newest 720 bars of each timeframe \
                        (about a week of 15m, four months of 4h, two years of 1D). Older bars \
                        appear only if this app saved them earlier.",
                native: NATIVE,
                // 720 closed bars and the forming one.
                page: 721,
                deep: false,
            },
            rest,
            ws,
            // Public calls are limited to about one per second, with some slack for bursts.
            http: Http::new(Limiter::new(Duration::from_millis(1000), 6)),
            backoff,
        }
    }
}

#[async_trait]
impl Provider for Kraken {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn tells_volume(&self) -> bool {
        true
    }

    async fn symbols(&self) -> Result<Vec<SymbolInfo>> {
        let list = format!("{}/0/public/AssetPairs", self.rest);
        let ticker = format!("{}/0/public/Ticker", self.rest);
        let (rows, ticker) = tokio::join!(
            self.http.get(&list, &[], judge),
            soon(self.http.get(&ticker, &[], judge)),
        );
        // The list is worth having without volumes.
        let volumes = ticker.map(volumes).unwrap_or_else(|e| {
            tracing::warn!(provider = "kraken", error = %e, "24-hour volumes failed");
            BTreeMap::new()
        });
        Ok(pairs(rows?, &volumes))
    }

    async fn history(
        &self,
        native: &str,
        tf: Timeframe,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Bar>> {
        if before
            .is_some_and(|b| b <= tf.bucket(clock::now()) - (self.info.page as i64 - 1) * tf.secs())
        {
            return Ok(Vec::new());
        }
        let url = format!("{}/0/public/OHLC", self.rest);
        let interval = (tf.secs() / 60).to_string();
        let mut bars = self
            .http
            .get(&url, &[("pair", native), ("interval", &interval)], bars)
            .await?;
        if let Some(before) = before {
            bars.truncate(bars.partition_point(|b| b.t < before));
        }
        let cut = bars.len().saturating_sub(limit);
        bars.drain(..cut);
        Ok(bars)
    }

    async fn run(&self, wanted: watch::Receiver<BTreeSet<Sub>>, out: mpsc::Sender<LiveEvent>) {
        keep_connected(
            "kraken",
            &self.ws,
            self.backoff.clone(),
            wanted,
            out,
            session,
        )
        .await;
    }
}

/// One upstream channel. `Trade` serves every timeframe of a symbol after the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Channel {
    Ticker,
    Ohlc(Timeframe),
    Trade,
}

impl Channel {
    fn params(self, symbols: &[&str]) -> Value {
        match self {
            Self::Ticker => json!({"channel": "ticker", "symbol": symbols}),
            Self::Ohlc(tf) => {
                json!({"channel": "ohlc", "symbol": symbols, "interval": tf.secs() / 60})
            }
            Self::Trade => json!({"channel": "trade", "symbol": symbols, "snapshot": false}),
        }
    }
}

type Feeds = BTreeSet<(Channel, String)>;

/// Kraken gives one `ohlc` interval per symbol and refuses a second one without naming the symbol.
/// So it is decided here who gets it, and the other timeframes are built from trades.
#[derive(Default)]
struct Plan {
    /// The interval of each symbol's `ohlc` channel.
    by_bars: BTreeMap<String, Timeframe>,
    by_trades: BTreeSet<Sub>,
    unknown: BTreeSet<String>,
    /// Confirmed by the exchange.
    active: Feeds,
}

impl Plan {
    /// Finds a channel for every new stream. A stream keeps its channel for as long as it is wanted.
    /// Gives the ones that need no request because their trades are already coming in.
    fn assign(&mut self, wanted: &BTreeSet<Sub>) -> Vec<LiveEvent> {
        self.by_bars.retain(|native, tf| {
            wanted.contains(&Sub {
                native: native.clone(),
                tf: Some(*tf),
            })
        });
        self.by_trades.retain(|s| wanted.contains(s));
        let mut started = Vec::new();
        for sub in wanted {
            let Some(tf) = sub.tf else { continue };
            if self.by_trades.contains(sub)
                || *self.by_bars.entry(sub.native.clone()).or_insert(tf) == tf
            {
                continue;
            }
            self.by_trades.insert(sub.clone());
            if self.active.contains(&(Channel::Trade, sub.native.clone())) {
                started.push(LiveEvent::Subscribed {
                    native: sub.native.clone(),
                    tf: sub.tf,
                });
            }
        }
        started
    }

    fn feeds(&self, wanted: &BTreeSet<Sub>) -> Feeds {
        wanted
            .iter()
            .filter(|s| !self.unknown.contains(&s.native))
            .map(|s| {
                let channel = match s.tf {
                    None => Channel::Ticker,
                    Some(_) if self.by_trades.contains(s) => Channel::Trade,
                    Some(tf) => Channel::Ohlc(tf),
                };
                (channel, s.native.clone())
            })
            .collect()
    }
}

fn requests(method: &str, feeds: &Feeds) -> Vec<Value> {
    let mut groups: BTreeMap<Channel, Vec<&str>> = BTreeMap::new();
    for (channel, native) in feeds {
        groups.entry(*channel).or_default().push(native);
    }
    groups
        .into_iter()
        .map(|(channel, symbols)| json!({"method": method, "params": channel.params(&symbols)}))
        .collect()
}

#[derive(Deserialize)]
struct Incoming {
    channel: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    data: Option<Value>,
    method: Option<String>,
    success: Option<bool>,
    error: Option<String>,
    symbol: Option<String>,
    result: Option<Ack>,
}

#[derive(Deserialize)]
struct Ack {
    channel: Option<String>,
    symbol: Option<String>,
    interval: Option<i64>,
}

#[derive(Deserialize)]
struct Ohlc {
    symbol: String,
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    volume: f64,
    interval_begin: String,
    interval: i64,
}

#[derive(Deserialize)]
struct Tick {
    symbol: String,
    last: f64,
    change: f64,
}

#[derive(Deserialize)]
struct Fill {
    symbol: String,
    price: f64,
    qty: f64,
    trade_id: u64,
    timestamp: String,
}

fn by_minutes(minutes: i64) -> Option<Timeframe> {
    NATIVE.iter().copied().find(|tf| tf.secs() == minutes * 60)
}

/// Data messages; everything else gives nothing.
fn translate(channel: &str, snapshot: bool, data: Value) -> serde_json::Result<Vec<LiveEvent>> {
    Ok(match channel {
        "ohlc" => {
            let mut rows: Vec<Ohlc> = serde_json::from_value(data)?;
            if snapshot {
                let mut kept: BTreeMap<String, usize> = BTreeMap::new();
                rows.reverse();
                rows.retain(|r| {
                    let n = kept.entry(r.symbol.clone()).or_default();
                    *n += 1;
                    *n <= SNAPSHOT_BARS
                });
                rows.reverse();
            }
            rows.into_iter()
                .filter_map(|r| {
                    let t = date::parse_ms(&r.interval_begin)? / 1000;
                    let bar = Bar::new(t, r.open, r.high, r.low, r.close, r.volume);
                    // Silent intervals are left out, as in `bars`.
                    (bar.is_sane() && bar.v > 0.0).then_some(LiveEvent::Bar {
                        native: r.symbol,
                        tf: by_minutes(r.interval)?,
                        bar,
                    })
                })
                .collect()
        }
        "ticker" => serde_json::from_value::<Vec<Tick>>(data)?
            .into_iter()
            .filter(|t| t.last > 0.0)
            .map(|t| LiveEvent::Quote {
                native: t.symbol,
                last: t.last,
                // Subtracting leaves float noise that no price has.
                open24h: ((t.last - t.change) * 1e10).round() / 1e10,
            })
            .collect(),
        "trade" => serde_json::from_value::<Vec<Fill>>(data)?
            .into_iter()
            .filter(|f| f.price > 0.0 && f.qty > 0.0)
            .filter_map(|f| {
                Some(LiveEvent::Trade {
                    time: date::parse_ms(&f.timestamp)?,
                    native: f.symbol,
                    price: f.price,
                    size: f.qty,
                    id: f.trade_id,
                })
            })
            .collect(),
        _ => Vec::new(),
    })
}

async fn session(
    mut socket: Socket,
    mut wanted: watch::Receiver<BTreeSet<Sub>>,
    out: mpsc::Sender<LiveEvent>,
) -> End {
    let mut plan = Plan::default();
    let mut asked = Feeds::new();
    let mut update = true;
    if out
        .send(LiveEvent::Status { state: State::Live })
        .await
        .is_err()
    {
        return End::Stop;
    }
    loop {
        if update {
            update = false;
            let now = wanted.borrow_and_update().clone();
            if now.is_empty() {
                socket.close().await;
                return End::Idle;
            }
            let started = plan.assign(&now);
            let next = plan.feeds(&now);
            let removed = requests("unsubscribe", &asked.difference(&next).cloned().collect());
            let added = requests("subscribe", &next.difference(&asked).cloned().collect());
            for request in removed.iter().chain(&added) {
                if let Err(e) = socket.send(request).await {
                    return End::Lost(e);
                }
            }
            plan.active.retain(|feed| next.contains(feed));
            asked = next;
            for event in started {
                if out.send(event).await.is_err() {
                    return End::Stop;
                }
            }
        }
        let text = tokio::select! {
            changed = wanted.changed() => {
                if changed.is_err() {
                    socket.close().await;
                    return End::Stop;
                }
                // Opening a layout changes many charts at once; one round of messages is enough.
                tokio::time::sleep(Duration::from_millis(50)).await;
                update = true;
                continue;
            }
            text = socket.recv() => match text {
                Ok(text) => text,
                Err(e) => return End::Lost(e),
            },
        };
        let Ok(message) = serde_json::from_str::<Incoming>(&text) else {
            continue;
        };
        let events = if message.method.as_deref() == Some("subscribe") {
            on_answer(message, &mut plan, &mut update)
        } else if let (Some(channel), Some(data)) = (message.channel, message.data) {
            let snapshot = message.kind.as_deref() == Some("snapshot");
            translate(&channel, snapshot, data).unwrap_or_else(|e| {
                tracing::debug!(provider = "kraken", error = %e, "message skipped");
                Vec::new()
            })
        } else {
            Vec::new()
        };
        for event in events {
            if out.send(event).await.is_err() {
                return End::Stop;
            }
        }
    }
}

fn on_answer(message: Incoming, plan: &mut Plan, update: &mut bool) -> Vec<LiveEvent> {
    if message.success == Some(true) {
        let Some(Ack {
            channel: Some(channel),
            symbol: Some(native),
            interval,
        }) = message.result
        else {
            return Vec::new();
        };
        return match channel.as_str() {
            "ohlc" => {
                let tf = interval.and_then(by_minutes);
                let feed = tf.map(|tf| (Channel::Ohlc(tf), native.clone()));
                plan.active.extend(feed);
                vec![LiveEvent::Subscribed { native, tf }]
            }
            "trade" => {
                plan.active.insert((Channel::Trade, native.clone()));
                plan.by_trades
                    .iter()
                    .filter(|s| s.native == native)
                    .map(|s| LiveEvent::Subscribed {
                        native: native.clone(),
                        tf: s.tf,
                    })
                    .collect()
            }
            _ => Vec::new(),
        };
    }
    let error = message.error.unwrap_or_default();
    tracing::warn!(provider = "kraken", error, "request refused");
    if error.contains("not supported")
        && let Some(native) = message.symbol
    {
        plan.unknown.insert(native);
        *update = true;
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use Timeframe::*;

    fn sub(native: &str, tf: Option<Timeframe>) -> Sub {
        Sub {
            native: native.into(),
            tf,
        }
    }

    fn incoming(json: &str) -> Incoming {
        serde_json::from_str(json).unwrap()
    }

    fn events(json: &str) -> Vec<LiveEvent> {
        let m = incoming(json);
        translate(
            &m.channel.unwrap(),
            m.kind.as_deref() == Some("snapshot"),
            m.data.unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn ohlc_answer() {
        let answer = serde_json::from_str(
            r#"{"error":[],"result":{"XXBTZUSD":[
                [1735689600,"93370.8","94888.0","92588.1","94380.8","93775.3","576.16221881",25886],
                [1735776000,"94380.8","94380.8","94380.8","94380.8","0","0.00000000",0],
                [1735862400,"94380.8","97800.0","94250.0","96900.1","96100.0","1100.5",40000]],
                "last":1735776000}}"#,
        )
        .unwrap();
        let Verdict::Done(got) = bars(answer) else {
            panic!("refused")
        };
        assert_eq!(got.len(), 2, "the silent day is skipped");
        assert_eq!(
            got[0],
            Bar::new(1735689600, 93370.8, 94888.0, 92588.1, 94380.8, 576.16221881)
        );
    }

    #[test]
    fn errors_in_the_body() {
        let parse = |s: &str| bars(serde_json::from_str(s).unwrap());
        assert!(matches!(
            parse(r#"{"error":["EQuery:Unknown asset pair"]}"#),
            Verdict::Fail(ProviderError::UnknownSymbol)
        ));
        assert!(matches!(
            parse(r#"{"error":["EGeneral:Too many requests"]}"#),
            Verdict::Slow
        ));
        assert!(matches!(
            parse(r#"{"error":["EService:Unavailable"]}"#),
            Verdict::Fail(ProviderError::Unreachable(_))
        ));
    }

    #[test]
    fn pair_names_become_common() {
        let answer: Answer<BTreeMap<String, Pair>> = serde_json::from_str(
            r#"{"error":[],"result":{
              "XXBTZUSD":{"altname":"XBTUSD","wsname":"XBT/USD","base":"XXBT","quote":"ZUSD","pair_decimals":1,"tick_size":"0.1","status":"online"},
              "XDGEUR":{"altname":"XDGEUR","wsname":"XDG/EUR","pair_decimals":7,"status":"online"},
              "ZEURZUSD":{"altname":"EURUSD","wsname":"EUR/USD","pair_decimals":5,"tick_size":"0.00001","status":"online"},
              "OLDUSD":{"altname":"OLDUSD","wsname":"OLD/USD","pair_decimals":5,"status":"cancel_only"}}}"#,
        )
        .unwrap();
        let Verdict::Done(rows) = judge(answer) else {
            panic!("refused")
        };
        let ticker = serde_json::from_str(
            r#"{"error":[],"result":{
              "XXBTZUSD":{"c":["1556.9","0.03"],"v":["63877.32126021","64762.62788914"],"t":[53182,54012]},
              "XDGEUR":{"v":["1","nonsense"]}}}"#,
        )
        .unwrap();
        let Verdict::Done(ticker) = judge(ticker) else {
            panic!("refused")
        };
        let list = pairs(rows, &volumes(ticker));
        let of = |id: &str| list.iter().find(|s| s.id == id).unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(of("kraken:BTC/USD").tick, 0.1);
        assert_eq!(of("kraken:BTC/USD").volume, Some(64762.62788914));
        assert_eq!(of("kraken:DOGE/EUR").volume, None);
        assert_eq!(of("kraken:DOGE/EUR").name, "Dogecoin");
        assert!((of("kraken:DOGE/EUR").tick - 1e-7).abs() < 1e-15);
        assert_eq!(of("kraken:EUR/USD").kind, "forex");
    }

    #[test]
    fn data_messages() {
        let update = r#"{"channel":"ohlc","type":"update","timestamp":"2023-10-04T16:26:30.524394914Z",
            "data":[{"symbol":"MATIC/USD","open":0.5624,"high":0.5628,"low":0.5622,"close":0.5627,
            "trades":12,"volume":30927.68066226,"vwap":0.5626,
            "interval_begin":"2023-10-04T16:25:00.000000000Z","interval":5,"timestamp":"2023-10-04T16:30:00.000000Z"}]}"#;
        assert_eq!(
            events(update),
            [LiveEvent::Bar {
                native: "MATIC/USD".into(),
                tf: M5,
                bar: Bar::new(
                    1_696_436_700,
                    0.5624,
                    0.5628,
                    0.5622,
                    0.5627,
                    30927.68066226
                ),
            }]
        );
        let ticker = r#"{"channel":"ticker","type":"snapshot","data":[{"symbol":"ALGO/USD","bid":0.10025,
            "bid_qty":740.0,"ask":0.10036,"ask_qty":1361.44813783,"last":0.10035,"volume":997038.98383185,
            "vwap":0.10148,"low":0.09979,"high":0.10285,"change":-0.00017,"change_pct":-0.17}]}"#;
        assert_eq!(
            events(ticker),
            [LiveEvent::Quote {
                native: "ALGO/USD".into(),
                last: 0.10035,
                open24h: 0.10052,
            }]
        );
        let trade = r#"{"channel":"trade","type":"update","data":[{"symbol":"BTC/USD","side":"sell",
            "price":64000.5,"qty":0.25,"ord_type":"market","trade_id":4665906,
            "timestamp":"2023-09-25T07:49:37.708706Z"}]}"#;
        assert!(matches!(
            events(trade)[..],
            [LiveEvent::Trade {
                id: 4665906,
                time: 1_695_628_177_708,
                ..
            }]
        ));
        assert!(
            events(r#"{"channel":"status","type":"update","data":[{"system":"online"}]}"#)
                .is_empty()
        );
    }

    #[test]
    fn snapshots_keep_only_the_newest_bars() {
        let rows: Vec<Value> = (0..10)
            .map(|i| {
                json!({"symbol":"BTC/USD","open":1.0,"high":1.0,"low":1.0,"close":1.0,"volume":1.0,
                    "interval_begin":date::iso(i * 60),"interval":1})
            })
            .collect();
        let got = translate("ohlc", true, Value::Array(rows)).unwrap();
        let times: Vec<i64> = got
            .iter()
            .map(|e| match e {
                LiveEvent::Bar { bar, .. } => bar.t,
                _ => panic!("not a bar"),
            })
            .collect();
        assert_eq!(times, [420, 480, 540]);
    }

    #[test]
    fn one_timeframe_gets_the_bars_and_the_others_trades() {
        let channels = |plan: &Plan, wanted: &BTreeSet<Sub>| -> Vec<Channel> {
            plan.feeds(wanted).into_iter().map(|f| f.0).collect()
        };
        let started = |tf| LiveEvent::Subscribed {
            native: "BTC/USD".into(),
            tf: Some(tf),
        };
        let mut plan = Plan::default();
        let mut wanted: BTreeSet<Sub> = [sub("BTC/USD", None), sub("BTC/USD", Some(H1))].into();
        assert!(plan.assign(&wanted).is_empty());
        wanted.extend([sub("BTC/USD", Some(M15)), sub("BTC/USD", Some(D1))]);
        assert!(plan.assign(&wanted).is_empty());
        assert_eq!(
            channels(&plan, &wanted),
            [Channel::Ticker, Channel::Ohlc(H1), Channel::Trade],
            "the first one keeps its channel"
        );
        let ok = |result: Value| {
            incoming(&json!({"method":"subscribe","success":true,"result":result}).to_string())
        };
        let bars = ok(json!({"channel":"ohlc","interval":60,"snapshot":true,"symbol":"BTC/USD"}));
        assert_eq!(on_answer(bars, &mut plan, &mut false), [started(H1)]);
        let trades = ok(json!({"channel":"trade","snapshot":false,"symbol":"BTC/USD"}));
        assert_eq!(
            on_answer(trades, &mut plan, &mut false),
            [started(M15), started(D1)]
        );

        // The trades are there already, so nothing would announce this one.
        wanted.insert(sub("BTC/USD", Some(M1)));
        assert_eq!(plan.assign(&wanted), [started(M1)]);
        wanted.remove(&sub("BTC/USD", Some(H1)));
        wanted.insert(sub("BTC/USD", Some(H4)));
        assert!(plan.assign(&wanted).is_empty());
        assert_eq!(
            channels(&plan, &wanted),
            [Channel::Ticker, Channel::Ohlc(H4), Channel::Trade],
            "a free channel goes to the next new one"
        );
    }

    #[test]
    fn an_unknown_symbol_is_dropped_alone() {
        let mut plan = Plan::default();
        let wanted: BTreeSet<Sub> = [sub("BTC/USD", None), sub("NO/PE", None)].into();
        let no = r#"{"error":"Currency pair not supported NO/PE","method":"subscribe","success":false,"symbol":"NO/PE"}"#;
        on_answer(incoming(no), &mut plan, &mut false);
        assert_eq!(plan.feeds(&wanted).len(), 1);
    }

    #[test]
    fn requests_are_grouped_by_channel() {
        let feeds: Feeds = [
            (Channel::Ohlc(H4), "BTC/USD".to_owned()),
            (Channel::Ohlc(H4), "ETH/USD".to_owned()),
            (Channel::Ticker, "BTC/USD".to_owned()),
        ]
        .into();
        let got = requests("subscribe", &feeds);
        assert_eq!(got.len(), 2);
        assert_eq!(
            got[1],
            json!({"method":"subscribe","params":{"channel":"ohlc","symbol":["BTC/USD","ETH/USD"],"interval":240}})
        );
    }
}
