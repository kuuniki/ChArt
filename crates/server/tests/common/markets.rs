//! Stand-ins for Alpaca and OANDA with made-up prices that follow from the time alone.
//! Also used by `examples/markets.rs`.
#![allow(dead_code)]

use std::{
    collections::{BTreeSet, HashMap},
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::{
        Path, Query, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::{Value, json};
use tokio::{net::TcpListener, sync::broadcast};
use wickit_core::{
    Bar, Calendar, Timeframe,
    date::{self, DAY, ny, ny_time, weekday},
};
use wickit_server::clock;

pub const KEY: &str = "PKDEMO";
pub const SECRET: &str = "demo-secret";
pub const TOKEN: &str = "demo-token";

pub const STOCKS: [(&str, &str, f64); 8] = [
    ("AAPL", "Apple Inc. Common Stock", 230.0),
    ("AMZN", "Amazon.com, Inc. Common Stock", 210.0),
    ("MSFT", "Microsoft Corporation Common Stock", 480.0),
    ("NVDA", "NVIDIA Corporation Common Stock", 170.0),
    ("TSLA", "Tesla, Inc. Common Stock", 320.0),
    ("SPY", "SPDR S&P 500 ETF Trust", 640.0),
    ("QQQ", "Invesco QQQ Trust, Series 1 ETF", 560.0),
    ("BRK.B", "Berkshire Hathaway Inc. Class B", 490.0),
];
pub const FOREX: [(&str, f64, usize); 7] = [
    ("EUR_USD", 1.16, 5),
    ("GBP_USD", 1.34, 5),
    ("USD_JPY", 148.0, 3),
    ("XAU_USD", 3400.0, 3),
    ("WTICO_USD", 64.0, 3),
    ("BCO_USD", 67.0, 3),
    // Not offered by us.
    ("DE30_EUR", 24000.0, 1),
];

#[derive(Default)]
pub struct Seen {
    pub requests: Vec<String>,
    pub received: Vec<Value>,
    pub sockets: usize,
    pub connections: usize,
    /// `(symbol, date)`
    pub splits: Vec<(String, String)>,
    pub subscribed: BTreeSet<String>,
    pub room: usize,
}

#[derive(Clone)]
enum Push {
    Text(String),
    Kick,
}

#[derive(Clone)]
struct Ctx {
    seen: Arc<Mutex<Seen>>,
    push: broadcast::Sender<Push>,
}

pub struct Market {
    pub addr: SocketAddr,
    ctx: Ctx,
}

fn iso_ms(ms: i64) -> String {
    let fraction = format!(".{:03}Z", ms.rem_euclid(1000));
    date::iso(ms.div_euclid(1000)).replace('Z', &fraction)
}

fn base(symbol: &str) -> f64 {
    let stock = STOCKS.iter().find(|s| s.0 == symbol).map(|s| s.2);
    let forex = FOREX.iter().find(|s| s.0 == symbol).map(|s| s.1);
    stock.or(forex).unwrap_or(100.0)
}

/// The price at the start of a minute.
pub fn price(symbol: &str, t: i64) -> f64 {
    let m = t as f64 / 60.0;
    let s = symbol.bytes().map(f64::from).sum::<f64>();
    let wave = 0.05 * (m / 21_000.0 + s).sin()
        + 0.02 * (m / 2_900.0 + 2.0 * s).sin()
        + 0.006 * (m / 310.0 + 3.0 * s).sin()
        + 0.002 * (m / 37.0 + 5.0 * s).sin()
        + 0.0008 * (m / 5.0 + 7.0 * s).sin();
    base(symbol) * (1.0 + wave)
}

/// What a whole market trades in a minute.
pub fn volume(t: i64) -> f64 {
    let busy = (ny(t).1 as f64 / 86_400.0 * std::f64::consts::TAU * 2.0).cos();
    (4000.0 + 2500.0 * busy).round() + (t / 60 * 37 % 1500) as f64
}

fn minute(symbol: &str, t: i64, share: f64) -> Bar {
    let (o, c) = (price(symbol, t), price(symbol, t + 60));
    let wick = o * 0.0004;
    let v = (volume(t) * share).round();
    Bar::new(t, o, o.max(c) + wick, o.min(c) - wick, c, v)
}

/// Bars that start in `from..to` and end by `now`, or are still forming.
fn bars(
    cal: &Calendar,
    tf: Timeframe,
    symbol: &str,
    share: f64,
    labels: impl Iterator<Item = i64>,
) -> Vec<Bar> {
    let now = clock::now();
    labels
        .filter_map(|label| {
            let (open, close) = cal.span(tf, label);
            let minutes = (open..close.min(now))
                .step_by(60)
                .filter(|t| cal.is_open(*t))
                .map(|t| minute(symbol, t, share));
            minutes.reduce(|mut sum, bar| {
                sum.absorb(&bar);
                sum
            })
        })
        .collect()
}

impl Market {
    async fn start(router: Router<Ctx>) -> Self {
        let ctx = Ctx {
            seen: Arc::new(Mutex::new(Seen {
                room: 30,
                ..Seen::default()
            })),
            push: broadcast::Sender::new(1024),
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = router.with_state(ctx.clone());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self { addr, ctx }
    }

    pub async fn alpaca() -> Self {
        let router = Router::new()
            .route("/v2/assets", get(assets))
            .route("/v2/calendar", get(calendar))
            .route("/v2/stocks/bars", get(stock_bars))
            .route("/v1/corporate-actions", get(corporate_actions))
            .route(
                "/stream",
                get(|State(ctx): State<Ctx>, up: WebSocketUpgrade| async move {
                    up.on_upgrade(|ws| alpaca_socket(ctx, ws))
                }),
            );
        Self::start(router).await
    }

    pub async fn oanda() -> Self {
        let router = Router::new()
            .route("/v3/accounts", get(accounts))
            .route("/v3/accounts/{id}/instruments", get(instruments))
            .route("/v3/accounts/{id}/instruments/{name}/candles", get(candles))
            .route("/v3/accounts/{id}/pricing/stream", get(pricing));
        Self::start(router).await
    }

    pub fn alpaca_urls(&self) -> [String; 3] {
        let http = format!("http://{}", self.addr);
        [http.clone(), http, format!("ws://{}/stream", self.addr)]
    }

    pub fn oanda_urls(&self) -> [String; 2] {
        let http = format!("http://{}", self.addr);
        [http.clone(), http]
    }

    pub fn with<T>(&self, f: impl FnOnce(&mut Seen) -> T) -> T {
        f(&mut self.ctx.seen.lock().unwrap())
    }

    pub async fn until(&self, what: &str, f: impl Fn(&Seen) -> bool) {
        for _ in 0..200 {
            if self.with(|s| f(s)) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the service never saw: {what}");
    }

    pub fn send(&self, message: &Value) {
        self.ctx.push.send(Push::Text(message.to_string())).ok();
    }

    pub fn kick(&self) {
        self.ctx.push.send(Push::Kick).ok();
    }

    pub fn stock_trade(&self, symbol: &str, ms: i64, price: f64, size: f64) {
        self.send(
            &json!([{"T": "t", "S": symbol, "i": 1, "x": "V", "p": price, "s": size,
            "c": ["@"], "z": "C", "t": iso_ms(ms)}]),
        );
    }

    /// The sum of a minute as Alpaca sends it when the minute is over.
    pub fn stock_minute(&self, symbol: &str, t: i64) {
        let b = minute(symbol, t, IEX);
        self.send(
            &json!([{"T": "b", "S": symbol, "o": b.o, "h": b.h, "l": b.l, "c": b.c,
            "v": b.v, "t": date::iso(t), "n": 9, "vw": b.c}]),
        );
    }

    pub fn forex_price(&self, name: &str, ms: i64, price: f64) {
        self.send(&quote(name, ms, price));
    }

    /// Live prices for everything that is subscribed, for looking at the page.
    pub async fn play(&self) {
        let mut last = clock::now() / 60;
        loop {
            tokio::time::sleep(Duration::from_millis(400)).await;
            let ms = clock::now_ms();
            let minute = ms / 60_000;
            for symbol in self.with(|s| s.subscribed.clone()) {
                let from = price(&symbol, minute * 60);
                let to = price(&symbol, minute * 60 + 60);
                let part = (ms % 60_000) as f64 / 60_000.0;
                let noise = ((ms % 977) as f64 / 977.0 - 0.5) * from * 0.0003;
                let now = from + (to - from) * part + noise;
                if symbol.contains('_') {
                    self.forex_price(&symbol, ms, now);
                } else {
                    self.stock_trade(&symbol, ms, now, 1.0);
                    if last != minute {
                        self.stock_minute(&symbol, minute * 60 - 60);
                    }
                }
            }
            last = minute;
        }
    }
}

// ---------- Alpaca ----------

pub const IEX: f64 = 0.025;

fn extended() -> Calendar {
    Calendar::UsStocks {
        extended: true,
        days: Arc::default(),
    }
}

fn refuse(status: StatusCode, message: &str) -> Response {
    (status, Json(json!({"message": message}))).into_response()
}

fn stranger(headers: &HeaderMap) -> Option<Response> {
    let is = |name, value| headers.get(name).is_some_and(|v| v == value);
    let known = is("apca-api-key-id", KEY) && is("apca-api-secret-key", SECRET);
    (!known).then(|| refuse(StatusCode::FORBIDDEN, "forbidden."))
}

type Params = Query<HashMap<String, String>>;

async fn assets(headers: HeaderMap) -> Response {
    if let Some(no) = stranger(&headers) {
        return no;
    }
    let mut list: Vec<Value> = STOCKS
        .iter()
        .map(|(symbol, name, _)| json!({"symbol": symbol, "name": name, "exchange": "NASDAQ"}))
        .collect();
    list.push(json!({"symbol": "NSRGY", "name": "Nestle ADR", "exchange": "OTC"}));
    Json(list).into_response()
}

async fn calendar(headers: HeaderMap, Query(q): Params) -> Response {
    if let Some(no) = stranger(&headers) {
        return no;
    }
    let day = |key: &str| date::parse_day(&q[key]).unwrap();
    let days: Vec<Value> = (day("start")..=day("end"))
        .filter(|d| extended().is_open(ny_time(*d, 12 * 3600)))
        .map(|d| {
            let half = !extended().is_open(ny_time(d, 18 * 3600));
            json!({"date": date::iso_day(d), "open": "09:30",
                "close": if half { "13:00" } else { "16:00" },
                "session_open": "0400", "session_close": if half { "1700" } else { "2000" }})
        })
        .collect();
    Json(days).into_response()
}

async fn stock_bars(State(ctx): State<Ctx>, headers: HeaderMap, Query(q): Params) -> Response {
    if let Some(no) = stranger(&headers) {
        return no;
    }
    let get = |key: &str| q.get(key).map_or("", String::as_str);
    ctx.seen.lock().unwrap().requests.push(format!(
        "{} {} {} {} {}",
        get("symbols"),
        get("timeframe"),
        get("feed"),
        get("start"),
        get("end")
    ));
    let time = |key: &str| date::parse_ms(get(key)).unwrap() / 1000;
    let (start, end, now) = (time("start"), time("end"), clock::now());
    if get("feed") == "sip" && end > now - 15 * 60 {
        let why = "subscription does not permit querying recent SIP data";
        return refuse(StatusCode::FORBIDDEN, why);
    }
    assert_eq!(get("adjustment"), "split");
    let limit: usize = get("limit").parse().unwrap();
    let share = if get("feed") == "sip" { 1.0 } else { IEX };
    let (tf, step) = match get("timeframe") {
        "1Min" => (Timeframe::M1, 60),
        "5Min" => (Timeframe::M5, 300),
        "15Min" => (Timeframe::M15, 900),
        "30Min" => (Timeframe::M30, 1800),
        "1Day" => (Timeframe::D1, DAY),
        other => panic!("timeframe {other}"),
    };
    let cal = extended();
    let newest_first = get("sort") == "desc";
    let mut out = serde_json::Map::new();
    let mut next = Value::Null;
    let mut left = limit;
    let (from, skip) = match get("page_token").split_once('|') {
        Some((symbol, t)) => (symbol.to_owned(), Some(t.parse::<i64>().unwrap())),
        None => (String::new(), None),
    };
    let mut reached = from.is_empty();
    for symbol in get("symbols").split(',') {
        let resumed = symbol == from;
        reached |= resumed;
        if !reached || !STOCKS.iter().any(|s| s.0 == symbol) {
            continue;
        }
        let (first, last) = match skip.filter(|_| resumed) {
            Some(t) if newest_first => (start, t),
            Some(t) => (t, end),
            None => (start, end),
        };
        // Daily bars carry New York's midnight, like the real ones.
        let stamp = |label: i64| {
            if tf == Timeframe::D1 {
                ny_time(label / DAY, 0)
            } else {
                label
            }
        };
        let (low, high) = if tf == Timeframe::D1 {
            (ny(first).0 * DAY, ny(last).0 * DAY)
        } else {
            (first.div_euclid(step) * step, last.div_euclid(step) * step)
        };
        let labels = (low..=high).step_by(step as usize).filter(|l| {
            let t = stamp(*l);
            first <= t
                && t <= last
                && if tf == Timeframe::D1 {
                    weekday(l / DAY) < 5
                } else {
                    cal.is_open(*l)
                }
        });
        let mut rows: Vec<Bar>;
        let more;
        if newest_first {
            let all: Vec<i64> = labels.collect();
            more = all.len() > left;
            rows = bars(&cal, tf, symbol, share, all.into_iter().rev().take(left));
        } else {
            let all: Vec<i64> = labels.take(left + 1).collect();
            more = all.len() > left;
            rows = bars(&cal, tf, symbol, share, all.into_iter().take(left));
        }
        if tf == Timeframe::D1 {
            // Prices of regular hours, volume of the whole day.
            let regular = Calendar::UsStocks {
                extended: false,
                days: Arc::default(),
            };
            for row in &mut rows {
                let day = bars(
                    &regular,
                    tf,
                    symbol,
                    share,
                    std::iter::once(ny(row.t).0 * DAY),
                );
                if let Some(day) = day.first() {
                    *row = Bar {
                        t: ny_time(ny(row.t).0, 0),
                        v: row.v,
                        ..*day
                    };
                }
            }
        }
        left -= rows.len();
        if more && let Some(last) = rows.last() {
            let t = if newest_first { last.t - 1 } else { last.t + 1 };
            next = json!(format!("{symbol}|{t}"));
        }
        let rows: Vec<Value> = rows
            .iter()
            .map(|b| json!({"t": date::iso(b.t), "o": b.o, "h": b.h, "l": b.l, "c": b.c, "v": b.v, "n": 1, "vw": b.c}))
            .collect();
        out.insert(symbol.to_owned(), Value::Array(rows));
        if !next.is_null() || left == 0 {
            break;
        }
    }
    let bars = if out.is_empty() {
        Value::Null
    } else {
        Value::Object(out)
    };
    Json(json!({"bars": bars, "next_page_token": next})).into_response()
}

async fn corporate_actions(
    State(ctx): State<Ctx>,
    headers: HeaderMap,
    Query(q): Params,
) -> Response {
    if let Some(no) = stranger(&headers) {
        return no;
    }
    let splits: Vec<Value> = ctx
        .seen
        .lock()
        .unwrap()
        .splits
        .iter()
        .filter(|(s, d)| *s == q["symbols"] && *d >= q["start"] && *d <= q["end"])
        .map(|(s, d)| json!({"symbol": s, "ex_date": d, "new_rate": 2, "old_rate": 1}))
        .collect();
    Json(json!({"corporate_actions": {"forward_splits": splits}})).into_response()
}

async fn alpaca_socket(ctx: Ctx, mut ws: WebSocket) {
    let say = |v: Value| Message::Text(json!([v]).to_string().into());
    let taken = {
        let mut seen = ctx.seen.lock().unwrap();
        seen.connections += 1;
        seen.sockets += 1;
        seen.sockets > 1
    };
    let mut push = ctx.push.subscribe();
    let mut list: BTreeSet<String> = BTreeSet::new();
    let _ = ws
        .send(say(json!({"T": "success", "msg": "connected"})))
        .await;
    loop {
        tokio::select! {
            message = ws.recv() => {
                let Some(Ok(message)) = message else { break };
                let Message::Text(text) = message else { continue };
                let m: Value = serde_json::from_str(&text).unwrap();
                ctx.seen.lock().unwrap().received.push(m.clone());
                let names = || m["trades"].as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_owned());
                let answer = match m["action"].as_str().unwrap() {
                    "auth" if m["key"] != KEY || m["secret"] != SECRET => json!({"T": "error", "code": 402, "msg": "auth failed"}),
                    "auth" if taken => json!({"T": "error", "code": 406, "msg": "connection limit exceeded"}),
                    "auth" => json!({"T": "success", "msg": "authenticated"}),
                    action => {
                        if action == "unsubscribe" {
                            for name in names() { list.remove(&name); }
                        } else if list.len() + names().count() > ctx.seen.lock().unwrap().room {
                            let full = json!({"T": "error", "code": 405, "msg": "symbol limit exceeded"});
                            let _ = ws.send(say(full)).await;
                            continue;
                        } else {
                            list.extend(names());
                        }
                        ctx.seen.lock().unwrap().subscribed = list.clone();
                        json!({"T": "subscription", "trades": list, "quotes": [], "bars": list, "updatedBars": list})
                    }
                };
                let over = answer["code"] == 402 || answer["code"] == 406;
                if ws.send(say(answer)).await.is_err() || over { break; }
            }
            message = push.recv() => match message {
                Ok(Push::Text(text)) => {
                    if ws.send(Message::Text(text.into())).await.is_err() { break; }
                }
                _ => break,
            }
        }
    }
    ctx.seen.lock().unwrap().sockets -= 1;
}

// ---------- OANDA ----------

const FX: Calendar = Calendar::Forex;

fn unknown(headers: &HeaderMap) -> Option<Response> {
    let known = headers
        .get("authorization")
        .is_some_and(|v| v == &format!("Bearer {TOKEN}"));
    (!known).then(|| {
        let why = json!({"errorMessage": "Insufficient authorization to perform request."});
        (StatusCode::UNAUTHORIZED, Json(why)).into_response()
    })
}

async fn accounts(headers: HeaderMap) -> Response {
    unknown(&headers).unwrap_or_else(|| {
        Json(json!({"accounts": [{"id": "101-004-0000001-001", "tags": []}]})).into_response()
    })
}

async fn instruments(headers: HeaderMap) -> Response {
    unknown(&headers).unwrap_or_else(|| {
        let list: Vec<Value> = FOREX
            .iter()
            .map(|(name, _, digits)| json!({"name": name, "type": "CURRENCY", "displayName": name, "displayPrecision": digits}))
            .collect();
        Json(json!({"instruments": list})).into_response()
    })
}

async fn candles(
    State(ctx): State<Ctx>,
    Path((_, name)): Path<(String, String)>,
    headers: HeaderMap,
    Query(q): Params,
) -> Response {
    if let Some(no) = unknown(&headers) {
        return no;
    }
    let request = format!(
        "{name} {} {} {}",
        q["granularity"],
        q["count"],
        q.get("to").map_or("", String::as_str)
    );
    ctx.seen.lock().unwrap().requests.push(request);
    let tf = match q["granularity"].as_str() {
        "M1" => Timeframe::M1,
        "M5" => Timeframe::M5,
        "M15" => Timeframe::M15,
        "M30" => Timeframe::M30,
        "H1" => Timeframe::H1,
        "H2" => Timeframe::H2,
        "H4" => Timeframe::H4,
        "D" => Timeframe::D1,
        other => panic!("granularity {other}"),
    };
    let now = clock::now();
    let to = q
        .get("to")
        .map_or(now, |t| date::parse_ms(t).unwrap() / 1000)
        .min(now);
    let count: usize = q["count"].parse().unwrap();
    let mut labels = Vec::new();
    let mut label = FX.bucket(tf, to);
    let mut tries = 0;
    while labels.len() < count && tries < 20 * count + 5000 {
        tries += 1;
        let (open, _) = FX.span(tf, label);
        if open <= to && FX.is_open(open) {
            labels.push(label);
        }
        label = FX.bucket(tf, open - 1);
    }
    labels.reverse();
    let digits = FOREX.iter().find(|f| f.0 == name).map_or(5, |f| f.2);
    let text = |x: f64| format!("{x:.digits$}");
    let list: Vec<Value> = labels
        .into_iter()
        .flat_map(|label| bars(&FX, tf, &name, 0.01, std::iter::once(label)).into_iter().map(move |b| (label, b)))
        .map(|(label, b)| {
            json!({"time": date::iso(b.t).replace('Z', ".000000000Z"), "complete": FX.span(tf, label).1 <= now,
                "volume": b.v, "mid": {"o": text(b.o), "h": text(b.h), "l": text(b.l), "c": text(b.c)}})
        })
        .collect();
    Json(json!({"instrument": name, "granularity": q["granularity"], "candles": list}))
        .into_response()
}

fn quote(name: &str, ms: i64, price: f64) -> Value {
    let digits = FOREX.iter().find(|f| f.0 == name).map_or(5, |f| f.2) + 1;
    let half = price * 0.00004;
    let level = |p: f64| json!([{"price": format!("{p:.digits$}"), "liquidity": 1_000_000}]);
    json!({"type": "PRICE", "time": iso_ms(ms), "instrument": name, "tradeable": FX.is_open(ms / 1000),
        "bids": level(price - half), "asks": level(price + half)})
}

async fn pricing(State(ctx): State<Ctx>, headers: HeaderMap, Query(q): Params) -> Response {
    if let Some(no) = unknown(&headers) {
        return no;
    }
    let names: BTreeSet<String> = q["instruments"].split(',').map(str::to_owned).collect();
    let mut push = {
        let mut seen = ctx.seen.lock().unwrap();
        seen.connections += 1;
        seen.subscribed = names.clone();
        ctx.push.subscribe()
    };
    let (mut writer, reader) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        use tokio::io::AsyncWriteExt;
        let now = clock::now_ms();
        for name in &names {
            let line = quote(name, now, price(name, now / 1000)).to_string() + "\n";
            if writer.write_all(line.as_bytes()).await.is_err() {
                return;
            }
        }
        loop {
            let line = tokio::select! {
                message = push.recv() => match message {
                    Ok(Push::Text(text)) => {
                        let m: Value = serde_json::from_str(&text).unwrap();
                        if !names.contains(m["instrument"].as_str().unwrap()) { continue; }
                        text + "\n"
                    }
                    _ => return,
                },
                () = tokio::time::sleep(Duration::from_secs(2)) => {
                    json!({"type": "HEARTBEAT", "time": iso_ms(clock::now_ms())}).to_string() + "\n"
                }
            };
            if writer.write_all(line.as_bytes()).await.is_err() {
                return;
            }
        }
    });
    let lines = futures_util::stream::unfold(reader, |mut reader| async move {
        use tokio::io::AsyncReadExt;
        let mut buffer = vec![0; 4096];
        let n = reader.read(&mut buffer).await.ok().filter(|n| *n > 0)?;
        buffer.truncate(n);
        Some((Ok::<_, std::io::Error>(buffer), reader))
    });
    Body::from_stream(lines).into_response()
}
