//! Fake exchanges that speak the real protocols, and a browser stand-in.
#![allow(dead_code)]

use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    extract::{
        Path, Query, State, WebSocketUpgrade,
        ws::{Message as AxumMessage, WebSocket},
    },
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{broadcast, oneshot},
    task::JoinHandle,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};
use wickit_alerts::push::{BoxFuture, Request, Response as PushAnswer, Transport};
use wickit_core::date;
use wickit_server::{
    auth::Mode,
    clock,
    config::{Config, PushVia},
    providers::Backoff,
    serve,
};

/// What a fake sends to everyone connected.
#[derive(Clone)]
enum Push {
    Text(String),
    Kick,
}

pub struct Fake {
    pub addr: SocketAddr,
    push: broadcast::Sender<Push>,
    pub state: Arc<Mutex<FakeState>>,
}

pub struct FakeState {
    /// Every JSON message received over websockets.
    pub received: Vec<Value>,
    pub connections: usize,
    /// Paths and queries of candle requests.
    pub requests: Vec<String>,
    pub listed: i64,
    /// No trades in this span.
    pub silence: (i64, i64),
    /// Hyperliquid: no trade from this time on.
    pub until: Option<i64>,
    /// Added to the volume of every bar, to tell answers apart.
    pub extra: f64,
    pub fail_rest: bool,
    /// The route with the 24-hour volumes answers 500.
    pub fail_stats: bool,
    /// That route never answers.
    pub hang_stats: bool,
    /// Kraken: the one interval that each symbol has.
    pub ohlc: Vec<(String, i64)>,
    /// Binance: candle requests are answered with this status and `Retry-After: 120`.
    pub limit: Option<u16>,
}

#[derive(Clone)]
struct Ctx {
    push: broadcast::Sender<Push>,
    state: Arc<Mutex<FakeState>>,
}

/// Every fake bar follows from its time: open is minutes since the epoch modulo 1000, plus 1000.
pub fn price(t: i64) -> f64 {
    1000.0 + (t / 60 % 1000) as f64
}

impl Fake {
    async fn start(router: Router<Ctx>) -> Self {
        let push = broadcast::Sender::new(256);
        let state = Arc::new(Mutex::new(FakeState {
            received: Vec::new(),
            connections: 0,
            requests: Vec::new(),
            listed: 0,
            silence: (0, 0),
            until: None,
            extra: 0.0,
            fail_rest: false,
            fail_stats: false,
            hang_stats: false,
            ohlc: Vec::new(),
            limit: None,
        }));
        let ctx = Ctx {
            push: push.clone(),
            state: state.clone(),
        };
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, router.with_state(ctx)).await.unwrap();
        });
        Self { addr, push, state }
    }

    pub async fn coinbase() -> Self {
        let router = Router::new()
            .route("/products", get(coinbase_products))
            .route("/products/stats", get(coinbase_stats))
            .route("/products/{id}/candles", get(coinbase_candles))
            .route(
                "/",
                get(|State(ctx): State<Ctx>, up: WebSocketUpgrade| async move {
                    up.on_upgrade(|ws| socket(ctx, ws, coinbase_answer))
                }),
            );
        Self::start(router).await
    }

    pub async fn kraken() -> Self {
        let router = Router::new()
            .route("/0/public/AssetPairs", get(kraken_pairs))
            .route("/0/public/Ticker", get(kraken_ticker))
            .route("/0/public/OHLC", get(kraken_ohlc))
            .route(
                "/v2",
                get(|State(ctx): State<Ctx>, up: WebSocketUpgrade| async move {
                    up.on_upgrade(|ws| socket(ctx, ws, kraken_answer))
                }),
            );
        Self::start(router).await
    }

    pub async fn binance() -> Self {
        let router = Router::new()
            .route("/api/v3/exchangeInfo", get(binance_info))
            .route("/api/v3/ticker/24hr", get(binance_tickers))
            .route("/api/v3/klines", get(binance_klines))
            .route(
                "/ws",
                get(|State(ctx): State<Ctx>, up: WebSocketUpgrade| async move {
                    up.on_upgrade(|ws| socket(ctx, ws, binance_answer))
                }),
            );
        Self::start(router).await
    }

    pub async fn hyperliquid() -> Self {
        let router = Router::new().route("/info", post(hyperliquid_info)).route(
            "/ws",
            get(|State(ctx): State<Ctx>, up: WebSocketUpgrade| async move {
                up.on_upgrade(|ws| socket(ctx, ws, hyperliquid_answer))
            }),
        );
        Self::start(router).await
    }

    /// An address of Binance that refuses the country it is asked from.
    pub async fn refusing() -> Self {
        let router = Router::new().fallback(|State(ctx): State<Ctx>| async move {
            ctx.state.lock().unwrap().requests.push("refused".into());
            StatusCode::UNAVAILABLE_FOR_LEGAL_REASONS
        });
        Self::start(router).await
    }

    pub fn send(&self, message: Value) {
        self.push.send(Push::Text(message.to_string())).ok();
    }

    pub fn kick(&self) {
        self.push.send(Push::Kick).ok();
    }

    pub fn with<T>(&self, f: impl FnOnce(&mut FakeState) -> T) -> T {
        f(&mut self.state.lock().unwrap())
    }

    /// Waits until `f` holds.
    pub async fn until(&self, what: &str, f: impl Fn(&FakeState) -> bool) {
        for _ in 0..200 {
            if f(&self.state.lock().unwrap()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the exchange never saw: {what}");
    }
}

async fn socket(ctx: Ctx, mut ws: WebSocket, answer: fn(&mut FakeState, &Value) -> Vec<Value>) {
    ctx.state.lock().unwrap().connections += 1;
    let mut push = ctx.push.subscribe();
    loop {
        tokio::select! {
            message = ws.recv() => {
                let Some(Ok(message)) = message else { return };
                let AxumMessage::Text(text) = message else { continue };
                let request: Value = serde_json::from_str(&text).unwrap();
                let answers = {
                    let mut state = ctx.state.lock().unwrap();
                    state.received.push(request.clone());
                    answer(&mut state, &request)
                };
                for a in answers {
                    if ws.send(AxumMessage::Text(a.to_string().into())).await.is_err() {
                        return;
                    }
                }
            }
            push = push.recv() => match push {
                Ok(Push::Text(text)) => {
                    if ws.send(AxumMessage::Text(text.into())).await.is_err() {
                        return;
                    }
                }
                // Dropped without a close frame, like a real network failure.
                _ => return,
            }
        }
    }
}

const COINBASE: [&str; 3] = ["BTC-USD", "ETH-USD", "QUIET-USD"];

async fn coinbase_products() -> Json<Value> {
    Json(
        COINBASE
            .iter()
            .map(|id| {
                let (base, quote) = id.split_once('-').unwrap();
                json!({"id": id, "base_currency": base, "quote_currency": quote,
                    "quote_increment": "0.01", "status": "online", "trading_disabled": false})
            })
            .collect(),
    )
}

async fn hang(ctx: &Ctx) {
    let hangs = ctx.state.lock().unwrap().hang_stats;
    if hangs {
        std::future::pending::<()>().await;
    }
}

/// QUIET-USD has no entry, so its volume stays unknown.
async fn coinbase_stats(State(ctx): State<Ctx>) -> Response {
    hang(&ctx).await;
    if ctx.state.lock().unwrap().fail_stats {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let day = |volume: &str| {
        json!({"stats_30day": {"volume": "5370662.99", "rfq_volume": "43901.0"},
            "stats_24hour": {"open": "1524.45", "high": "1602.44", "low": "1519.53",
                "last": "1556.5", "volume": volume, "rfq_volume": "589.29"}})
    };
    Json(json!({"BTC-USD": day("9120.5"), "ETH-USD": day("184876.95873021")})).into_response()
}

#[derive(serde::Deserialize)]
struct CandleQuery {
    granularity: i64,
    start: String,
    end: String,
}

async fn coinbase_candles(
    State(ctx): State<Ctx>,
    Path(id): Path<String>,
    Query(q): Query<CandleQuery>,
) -> Response {
    let mut state = ctx.state.lock().unwrap();
    state
        .requests
        .push(format!("{id} {} {} {}", q.granularity, q.start, q.end));
    if state.fail_rest {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let (start, end) = (
        date::parse_ms(&q.start).unwrap() / 1000,
        date::parse_ms(&q.end).unwrap() / 1000,
    );
    let step = q.granularity;
    if (end - start) / step >= 300 {
        let message = "granularity too small for the requested time range. Count of aggregations requested exceeds 300";
        return (StatusCode::BAD_REQUEST, Json(json!({"message": message}))).into_response();
    }
    let rows: Vec<Value> = (start / step..=end / step)
        .rev()
        .map(|i| i * step)
        .filter(|t| *t + step > state.listed && *t <= clock::now())
        .filter(|t| *t < state.silence.0 || *t + step > state.silence.1)
        .map(|t| {
            let p = price(t);
            json!([t, p - 1.0, p + 1.0, p, p + 0.5, 10.0 + state.extra])
        })
        .collect();
    Json(rows).into_response()
}

fn coinbase_answer(state: &mut FakeState, request: &Value) -> Vec<Value> {
    if request["type"] != "subscribe" {
        return vec![];
    }
    let channels = request["channels"].as_array().unwrap();
    for channel in channels {
        for id in channel["product_ids"].as_array().unwrap() {
            if !COINBASE.contains(&id.as_str().unwrap()) {
                let reason = format!("{} is not a valid product", id.as_str().unwrap());
                return vec![
                    json!({"type": "error", "message": "Failed to subscribe", "reason": reason}),
                ];
            }
        }
    }
    // The real answer lists everything subscribed so far on the connection.
    let _ = state;
    vec![json!({"type": "subscriptions", "channels": channels})]
}

async fn kraken_pairs() -> Json<Value> {
    Json(json!({"error": [], "result": {
        "XXBTZUSD": {"altname": "XBTUSD", "wsname": "XBT/USD", "pair_decimals": 1, "tick_size": "0.1", "status": "online"},
        "XETHZUSD": {"altname": "ETHUSD", "wsname": "ETH/USD", "pair_decimals": 2, "tick_size": "0.01", "status": "online"},
    }}))
}

async fn kraken_ticker(State(ctx): State<Ctx>) -> Response {
    hang(&ctx).await;
    if ctx.state.lock().unwrap().fail_stats {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let day = |volume: &str| {
        json!({"c": ["1556.91000", "0.03050132"], "v": ["63877.32126021", volume],
            "t": [53182, 54012], "o": "1524.55000"})
    };
    Json(json!({"error": [], "result": {
        "XXBTZUSD": day("2500.25"),
        "XETHZUSD": day("64762.62788914"),
    }}))
    .into_response()
}

#[derive(serde::Deserialize)]
struct OhlcQuery {
    pair: String,
    interval: i64,
}

async fn kraken_ohlc(State(ctx): State<Ctx>, Query(q): Query<OhlcQuery>) -> Json<Value> {
    let mut state = ctx.state.lock().unwrap();
    state.requests.push(format!("{} {}", q.pair, q.interval));
    let step = q.interval * 60;
    let now = clock::now() / step;
    let rows: Vec<Value> = (now - 720..=now)
        .map(|i| {
            let p = price(i * step);
            let v = 10.0 + state.extra;
            json!([
                i * step,
                p.to_string(),
                (p + 1.0).to_string(),
                (p - 1.0).to_string(),
                (p + 0.5).to_string(),
                p.to_string(),
                v.to_string(),
                5
            ])
        })
        .collect();
    Json(json!({"error": [], "result": {q.pair: rows, "last": (now - 1) * step}}))
}

fn kraken_answer(state: &mut FakeState, request: &Value) -> Vec<Value> {
    let params = &request["params"];
    let channel = params["channel"].as_str().unwrap();
    let interval = params["interval"].as_i64().unwrap_or(0);
    let mut out = Vec::new();
    for symbol in params["symbol"].as_array().unwrap() {
        let name = symbol.as_str().unwrap().to_owned();
        if request["method"] == "unsubscribe" {
            state
                .ohlc
                .retain(|o| channel != "ohlc" || *o != (name.clone(), interval));
            continue;
        }
        if channel == "ohlc" {
            if state.ohlc.iter().any(|(s, _)| *s == name) {
                out.push(json!({"method": "subscribe", "success": false,
                    "error": "Already subscribed to one ohlc interval on this symbol"}));
                continue;
            }
            state.ohlc.push((name, interval));
            out.push(json!({"method": "subscribe", "success": true, "result":
                {"channel": "ohlc", "interval": interval, "snapshot": true, "symbol": symbol}}));
        } else {
            out.push(json!({"method": "subscribe", "success": true,
                "result": {"channel": channel, "symbol": symbol}}));
        }
    }
    out
}

/// GONEUSDT is listed, but has no candles any more.
const BINANCE: [&str; 4] = ["BTCUSDT", "ETHUSDT", "QUIETUSDT", "GONEUSDT"];

async fn binance_info() -> Json<Value> {
    let symbols: Vec<Value> = BINANCE
        .iter()
        .map(|symbol| {
            let base = symbol.strip_suffix("USDT").unwrap();
            json!({"symbol": symbol, "status": "TRADING", "baseAsset": base, "quoteAsset": "USDT",
                "filters": [{"filterType": "PRICE_FILTER", "tickSize": "0.01000000"}]})
        })
        .collect();
    Json(json!({"symbols": symbols}))
}

/// QUIETUSDT has no entry, so its volume stays unknown.
async fn binance_tickers(State(ctx): State<Ctx>) -> Response {
    hang(&ctx).await;
    if ctx.state.lock().unwrap().fail_stats {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    Json(json!([
        {"symbol": "BTCUSDT", "volume": "9120.50000000", "count": 9},
        {"symbol": "ETHUSDT", "volume": "429135.98450000", "count": 9},
    ]))
    .into_response()
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct KlineQuery {
    symbol: String,
    interval: String,
    end_time: i64,
    limit: usize,
}

async fn binance_klines(State(ctx): State<Ctx>, Query(q): Query<KlineQuery>) -> Response {
    let mut state = ctx.state.lock().unwrap();
    state.requests.push(format!(
        "{} {} {} {}",
        q.symbol, q.interval, q.end_time, q.limit
    ));
    if state.fail_rest {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    if let Some(status) = state.limit {
        let status = StatusCode::from_u16(status).unwrap();
        return (status, [("retry-after", "120")]).into_response();
    }
    if q.symbol == "GONEUSDT" || !BINANCE.contains(&q.symbol.as_str()) {
        let refusal = json!({"code": -1121, "msg": "Invalid symbol."});
        return (StatusCode::BAD_REQUEST, Json(refusal)).into_response();
    }
    assert!(q.limit <= 1000);
    let step = match q.interval.as_str() {
        "1m" => 60,
        "5m" => 300,
        "15m" => 900,
        "30m" => 1800,
        "1h" => 3600,
        "2h" => 7200,
        "4h" => 14_400,
        "1d" => 86_400,
        other => panic!("no interval {other}"),
    };
    let newest = (q.end_time / 1000).min(clock::now()) / step;
    let oldest = state.listed / step;
    let mut rows: Vec<Value> = (oldest..=newest)
        .rev()
        .take(q.limit)
        .map(|i| {
            let t = i * step;
            let p = price(t);
            let row = |o: f64, h: f64, l: f64, c: f64, v: f64, trades: u64| {
                json!([
                    t * 1000,
                    o.to_string(),
                    h.to_string(),
                    l.to_string(),
                    c.to_string(),
                    v.to_string(),
                    (t + step) * 1000 - 1,
                    "0",
                    trades,
                    "0",
                    "0",
                    "0"
                ])
            };
            // A flat candle stands for an interval without trades.
            if t >= state.silence.0 && t + step <= state.silence.1 {
                row(p, p, p, p, 0.0, 0)
            } else {
                row(p, p + 1.0, p - 1.0, p + 0.5, 10.0 + state.extra, 3)
            }
        })
        .collect();
    rows.reverse();
    Json(rows).into_response()
}

/// Like the real one, it takes any stream name without a word.
fn binance_answer(_: &mut FakeState, request: &Value) -> Vec<Value> {
    vec![json!({"result": null, "id": request["id"]})]
}

/// OLD no longer trades, so it is a known name and not a symbol.
const HYPERLIQUID: [&str; 3] = ["xyz:TSLA", "xyz:GOLD", "xyz:OLD"];

async fn hyperliquid_info(State(ctx): State<Ctx>, Json(q): Json<Value>) -> Response {
    let mut state = ctx.state.lock().unwrap();
    match q["type"].as_str().unwrap() {
        "metaAndAssetCtxs" => {
            assert_eq!(q["dex"], "xyz");
            let universe = json!([
                {"name": "xyz:TSLA", "szDecimals": 3},
                {"name": "xyz:GOLD", "szDecimals": 4},
                {"name": "xyz:OLD", "szDecimals": 2, "isDelisted": true},
            ]);
            let day = |price: &str, volume: &str| {
                json!({"markPx": price, "dayBaseVlm": volume, "dayNtlVlm": volume,
                    "prevDayPx": price})
            };
            let days = [day("392.59", "100"), day("3641.1", "50"), day("20", "0")];
            Json(json!([{"universe": universe}, days])).into_response()
        }
        "perpConciseAnnotations" => Json(json!([
            ["xyz:TSLA", {"category": "stocks", "keywords": ["tesla", "ev"]}],
            ["xyz:GOLD", {"category": "commodities", "keywords": ["xau"]}],
        ]))
        .into_response(),
        "candleSnapshot" => hyperliquid_candles(&mut state, &q["req"]),
        other => panic!("no question {other}"),
    }
}

/// A candle for every interval from the first trade to the last, flat where nothing traded, and of
/// what was asked for the newest 5000. A name it does not know gets the answer of a broken server.
fn hyperliquid_candles(state: &mut FakeState, req: &Value) -> Response {
    let coin = req["coin"].as_str().unwrap();
    let interval = req["interval"].as_str().unwrap();
    let start = req["startTime"].as_i64().unwrap() / 1000;
    let end = req["endTime"].as_i64().unwrap() / 1000;
    state
        .requests
        .push(format!("{coin} {interval} {start} {end}"));
    if state.fail_rest || !HYPERLIQUID.contains(&coin) {
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(Value::Null)).into_response();
    }
    let step = match interval {
        "1m" => 60,
        "5m" => 300,
        "15m" => 900,
        "30m" => 1800,
        "1h" => 3600,
        "2h" => 7200,
        "4h" => 14_400,
        "1d" => 86_400,
        other => panic!("no interval {other}"),
    };
    let flat = |t: i64| t >= state.silence.0 && t + step <= state.silence.1;
    let mut first = (state.listed + step - 1) / step * step;
    let mut last = state
        .until
        .map_or(clock::now(), |u| clock::now().min(u - 1))
        / step
        * step;
    while first <= last && flat(first) {
        first += step;
    }
    while last >= first && flat(last) {
        last -= step;
    }
    let newest = last.min(end / step * step);
    let oldest = first.max((start + step - 1) / step * step);
    let mut rows: Vec<Value> = (0..5000)
        .map(|n| newest - n * step)
        .take_while(|t| *t >= oldest)
        .map(|t| {
            let p = price(t);
            let (o, h, l, c, v, n) = if flat(t) {
                (p, p, p, p, 0.0, 0)
            } else {
                (p, p + 1.0, p - 1.0, p + 0.5, 10.0 + state.extra, 3)
            };
            json!({"t": t * 1000, "T": (t + step) * 1000 - 1, "s": coin, "i": interval,
                "o": o.to_string(), "h": h.to_string(), "l": l.to_string(), "c": c.to_string(),
                "v": v.to_string(), "n": n})
        })
        .collect();
    rows.reverse();
    Json(rows).into_response()
}

/// No candle until the next trade, and the trades made before for whoever asks for trades. A name it
/// does not know costs the connection.
fn hyperliquid_answer(_: &mut FakeState, request: &Value) -> Vec<Value> {
    if request["method"] == "ping" {
        return vec![json!({"channel": "pong"})];
    }
    let asked = &request["subscription"];
    let coin = asked["coin"].as_str().unwrap();
    assert!(HYPERLIQUID.contains(&coin), "the connection closes: {coin}");
    let mut out = vec![json!({"channel": "subscriptionResponse", "data": request})];
    if request["method"] == "subscribe" && asked["type"] == "trades" {
        let trade = |px: &str, time: i64| json!({"coin": coin, "px": px, "sz": "1", "time": time});
        let data = [trade("390.5", 1000), trade("392.5", 2000)];
        out.push(json!({"channel": "trades", "data": data}));
    }
    if request["method"] == "subscribe" && asked["type"] == "activeAssetCtx" {
        let data = json!({"coin": coin, "ctx": {"prevDayPx": "380"}});
        out.push(json!({"channel": "activeAssetCtx", "data": data}));
    }
    out
}

/// A running Wickit.
/// Takes the place of Apple's and Google's notification services.
#[derive(Default)]
pub struct FakePush {
    /// Addresses that something was sent to.
    pub sent: Mutex<Vec<String>>,
    /// 0 means that it works.
    pub answer: Mutex<u16>,
}

impl Transport for FakePush {
    fn post(&self, request: Request) -> BoxFuture<'_, Result<PushAnswer, String>> {
        self.sent.lock().unwrap().push(request.url);
        let status = match *self.answer.lock().unwrap() {
            0 => 201,
            other => other,
        };
        Box::pin(async move {
            Ok(PushAnswer {
                status,
                ..PushAnswer::default()
            })
        })
    }

    fn sleep(&self, _: Duration) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

pub struct Server {
    pub addr: SocketAddr,
    pub dir: tempfile::TempDir,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<std::io::Result<()>>,
}

pub fn config(auth: Mode) -> Config {
    Config {
        bind: "127.0.0.1:0".parse().unwrap(),
        data: PathBuf::new(),
        web: PathBuf::new(),
        auth,
        demo: false,
        // Nothing listens on these, so a test that forgets a fake fails fast and stays offline.
        coinbase_rest: "http://127.0.0.1:1".into(),
        coinbase_ws: "ws://127.0.0.1:1".into(),
        kraken_rest: "http://127.0.0.1:1".into(),
        kraken_ws: "ws://127.0.0.1:1".into(),
        binance_rest: "http://127.0.0.1:1".into(),
        binance_ws: "ws://127.0.0.1:1".into(),
        hyperliquid_rest: "http://127.0.0.1:1".into(),
        hyperliquid_ws: "ws://127.0.0.1:1".into(),
        alpaca: [
            "http://127.0.0.1:1",
            "http://127.0.0.1:1",
            "ws://127.0.0.1:1",
        ]
        .map(str::to_owned),
        oanda: ["http://127.0.0.1:1", "http://127.0.0.1:1"].map(str::to_owned),
        tradingview: ["http://127.0.0.1:1", "http://127.0.0.1:1"].map(str::to_owned),
        key_file: PathBuf::new(),
        linger: Duration::from_millis(300),
        backoff: Backoff::new(Duration::from_millis(100), Duration::from_millis(400)),
        push: PushVia(Some(Arc::new(FakePush::default()))),
        push_contact: "mailto:test@example.com".into(),
    }
}

impl Server {
    pub async fn start(config: Config) -> Self {
        Self::start_with(config, |_| ()).await
    }

    /// `prepare` may put files into the data folder.
    pub async fn start_with(mut config: Config, prepare: impl FnOnce(&std::path::Path)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        config.data = dir.path().join("data");
        std::fs::create_dir_all(&config.data).unwrap();
        prepare(&config.data);
        config.web = dir.path().join("web");
        config.key_file = config.data.join("vault.key");
        std::fs::create_dir_all(config.web.join("assets")).unwrap();
        std::fs::write(config.web.join("index.html"), "<!doctype html>page").unwrap();
        std::fs::write(config.web.join("sw.js"), "// worker").unwrap();
        std::fs::write(
            config.web.join("assets/app-abc123.js"),
            "let x;".repeat(500),
        )
        .unwrap();
        let listener = TcpListener::bind(config.bind).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, stopped) = oneshot::channel::<()>();
        let task = tokio::spawn(serve(config, listener, async move {
            let _ = stopped.await;
        }));
        Self {
            addr,
            dir,
            stop: Some(stop),
            task,
        }
    }

    pub async fn with_coinbase(fake: &Fake) -> Self {
        let mut c = config(Mode::Open);
        c.coinbase_rest = format!("http://{}", fake.addr);
        c.coinbase_ws = format!("ws://{}", fake.addr);
        Self::start(c).await
    }

    pub async fn with_kraken(fake: &Fake) -> Self {
        let mut c = config(Mode::Open);
        c.kraken_rest = format!("http://{}", fake.addr);
        c.kraken_ws = format!("ws://{}/v2", fake.addr);
        Self::start(c).await
    }

    pub async fn with_binance(fake: &Fake) -> Self {
        let mut c = config(Mode::Open);
        c.binance_rest = format!("http://{}", fake.addr);
        c.binance_ws = format!("ws://{}/ws", fake.addr);
        Self::start(c).await
    }

    pub async fn with_hyperliquid(fake: &Fake) -> Self {
        let mut c = config(Mode::Open);
        c.hyperliquid_rest = format!("http://{}/info", fake.addr);
        c.hyperliquid_ws = format!("ws://{}/ws", fake.addr);
        Self::start(c).await
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    pub async fn get(&self, path: &str) -> (u16, Value) {
        let response = reqwest::get(self.url(path)).await.unwrap();
        let status = response.status().as_u16();
        (status, response.json().await.unwrap())
    }

    /// Search hits, once the source's list has arrived.
    pub async fn symbols(&self, query: &str) -> Vec<Value> {
        for _ in 0..200 {
            let (_, list) = self.get(&format!("/api/symbols?q={query}")).await;
            if let Some(list) = list.as_array().filter(|l| !l.is_empty()) {
                return list.clone();
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("no symbols");
    }

    /// A request from our own page.
    pub async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let request = reqwest::Client::new()
            .request(method.parse().unwrap(), self.url(path))
            .header("origin", format!("http://{}", self.addr));
        let request = match body {
            Some(body) => request.json(&body),
            None => request,
        };
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    pub async fn candles(&self, query: &str) -> (Vec<Value>, bool) {
        let (status, body) = self.get(&format!("/api/candles?{query}")).await;
        assert_eq!(status, 200, "{body}");
        (
            body["bars"].as_array().unwrap().clone(),
            body["more"].as_bool().unwrap(),
        )
    }

    pub async fn browser(&self) -> Browser {
        Browser::open(self.addr, &format!("http://{}", self.addr), &[])
            .await
            .unwrap()
    }

    pub async fn shut_down(self) {
        self.shut_down_keeping(|_| ()).await;
    }

    /// `keep` can copy files from the data folder before it goes.
    pub async fn shut_down_keeping(mut self, keep: impl FnOnce(&std::path::Path)) {
        self.stop.take().unwrap().send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(3), self.task)
            .await
            .expect("shuts down quickly")
            .unwrap()
            .unwrap();
        keep(&self.dir.path().join("data"));
    }
}

pub struct Browser {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
}

impl Browser {
    pub async fn open(
        addr: SocketAddr,
        origin: &str,
        headers: &[(&'static str, &str)],
    ) -> Result<Self, String> {
        let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
        if !origin.is_empty() {
            request
                .headers_mut()
                .insert("origin", origin.parse().unwrap());
        }
        for (k, v) in headers {
            request.headers_mut().insert(*k, v.parse().unwrap());
        }
        let (ws, _) = connect_async(request).await.map_err(|e| e.to_string())?;
        Ok(Self { ws })
    }

    pub async fn send(&mut self, message: Value) {
        self.ws
            .send(Message::text(message.to_string()))
            .await
            .unwrap();
    }

    pub async fn sub(&mut self, symbol: &str, tf: &str) {
        self.send(json!({"op": "sub", "symbol": symbol, "tf": tf}))
            .await;
    }

    pub async fn next(&mut self) -> Option<Value> {
        loop {
            match self.ws.next().await? {
                Ok(Message::Text(text)) => return serde_json::from_str(&text).ok(),
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    }

    /// Waits for one message of each kind, in whatever order they come.
    pub async fn each<const N: usize>(
        &mut self,
        what: &str,
        wants: [&dyn Fn(&Value) -> bool; N],
    ) -> [Value; N] {
        let mut found = [const { Value::Null }; N];
        while found.contains(&Value::Null) {
            let open: Vec<usize> = (0..N).filter(|i| found[*i].is_null()).collect();
            let message = self
                .until(what, |m| open.iter().any(|i| wants[*i](m)))
                .await;
            for i in open {
                if wants[i](&message) {
                    found[i] = message.clone();
                }
            }
        }
        found
    }

    /// Skips messages until one matches.
    pub async fn until(&mut self, what: &str, f: impl Fn(&Value) -> bool) -> Value {
        let find = async {
            loop {
                let message = self.next().await.expect("connection stays open");
                if f(&message) {
                    return message;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), find)
            .await
            .unwrap_or_else(|_| panic!("never received: {what}"))
    }
}
