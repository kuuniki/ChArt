mod common;

use std::time::Duration;

use common::{Fake, Server, config, price};
use serde_json::{Value, json};
use wickit_core::Timeframe;
use wickit_server::{auth::Mode, clock};

fn trade(id: u64, t: i64, p: f64) -> Value {
    json!({"e": "aggTrade", "E": t * 1000, "s": "BTCUSDT", "a": id, "p": p.to_string(), "q": "2",
        "f": id, "l": id, "T": t * 1000, "m": false})
}

fn ticker(symbol: &str, last: &str, open: &str) -> Value {
    json!({"e": "24hrMiniTicker", "E": 1, "s": symbol, "c": last, "o": open,
        "h": "1", "l": "1", "v": "1", "q": "1"})
}

fn times(bars: &[Value]) -> Vec<i64> {
    bars.iter().map(|b| b[0].as_i64().unwrap()).collect()
}

/// Seconds into the current minute matter to these tests, so start with room to spare.
async fn early_in_a_minute() {
    while !(1..40).contains(&(clock::now() % 60)) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

fn subscribed(received: &[Value], method: &str, stream: &str) -> bool {
    received
        .iter()
        .any(|m| m["method"] == method && m["params"].as_array().unwrap().contains(&json!(stream)))
}

#[tokio::test]
async fn pages_back_over_a_silence_to_the_listing() {
    let fake = Fake::binance().await;
    let hour = Timeframe::H1.bucket(clock::now());
    let listed = hour - 5000 * 3600;
    // Longer than two pages of hours, so some request holds only flat candles.
    let silence = (
        Timeframe::D1.bucket(hour - 3600 * 3600),
        Timeframe::D1.bucket(hour - 1200 * 3600),
    );
    fake.with(|s| {
        s.listed = listed;
        s.silence = silence;
    });
    let server = Server::with_binance(&fake).await;
    let mut all: Vec<i64> = Vec::new();
    let mut before = String::new();
    loop {
        let query = format!("symbol=binance:QUIETUSDT&tf=1h&limit=700{before}");
        let (bars, more) = server.candles(&query).await;
        let mut page = times(&bars);
        before = format!("&before={}", page[0]);
        page.extend(&all);
        all = page;
        if !more {
            break;
        }
    }
    let expected: Vec<i64> = (0..=5000)
        .rev()
        .map(|n| hour - n * 3600)
        .filter(|t| *t < silence.0 || *t >= silence.1)
        .collect();
    assert_eq!(all, expected);
    let daily = fake.with(|s| s.requests.iter().filter(|r| r.contains(" 1d ")).count());
    assert!(daily > 0, "daily candles find the end of the silence");

    // The second visit needs only the newest bars.
    fake.with(|s| s.requests.clear());
    let query = format!("symbol=binance:QUIETUSDT&tf=1h&limit=1500&before={hour}");
    let (bars, _) = server.candles(&query).await;
    assert_eq!(bars.len(), 1500);
    assert_eq!(fake.with(|s| s.requests.len()), 0);
    server.shut_down().await;
}

#[tokio::test]
async fn live_trades_gaps_and_reconnects() {
    let fake = Fake::binance().await;
    let server = Server::with_binance(&fake).await;
    let mut one = server.browser().await;
    let mut two = server.browser().await;
    early_in_a_minute().await;
    one.sub("binance:BTCUSDT", "1m").await;
    two.sub("binance:BTCUSDT", "5m").await;
    two.sub("binance:BTCUSDT", "1m").await;
    let minute = Timeframe::M1.bucket(clock::now());
    let first = one
        .until("the forming bar", |m| {
            m["type"] == "bar" && m["closed"] == false
        })
        .await;
    assert_eq!(
        first["bar"],
        json!([
            minute,
            price(minute),
            price(minute) + 1.0,
            price(minute) - 1.0,
            price(minute) + 0.5,
            10.0
        ])
    );
    fake.until("the trade stream", |s| {
        subscribed(&s.received, "SUBSCRIBE", "btcusdt@aggTrade")
    })
    .await;

    fake.send(trade(100, minute + 1, 5000.0));
    let bar = one
        .until("the trade", |m| m["type"] == "bar" && m["bar"][2] == 5000.0)
        .await;
    assert_eq!(
        (&bar["bar"][4], &bar["bar"][5]),
        (&json!(5000.0), &json!(12.0))
    );
    two.until("the same trade at 5m", |m| {
        m["tf"] == "5m" && m["bar"][4] == 5000.0
    })
    .await;
    assert_eq!(fake.with(|s| s.connections), 1, "one shared connection");

    // Trade 101 never arrives: REST has to repair the bar.
    fake.with(|s| s.extra = 90.0);
    fake.send(trade(102, minute + 2, 5001.0));
    one.until("the repaired bar", |m| {
        m["type"] == "bar" && m["bar"][5].as_f64().unwrap() >= 100.0
    })
    .await;

    fake.kick();
    one.until("the outage", |m| {
        m["type"] == "status" && m["state"] == "connecting"
    })
    .await;
    one.until("the recovery", |m| {
        m["type"] == "status" && m["state"] == "live"
    })
    .await;
    let resync = one.until("a resync", |m| m["type"] == "resync").await;
    assert_eq!(
        (&resync["symbol"], &resync["tf"]),
        (&json!("binance:BTCUSDT"), &json!("1m"))
    );
    one.until("bars again", |m| m["type"] == "bar").await;
    assert_eq!(fake.with(|s| s.connections), 2);
    // Ids may restart from anywhere after a reconnect.
    fake.send(trade(5000, clock::now(), 7000.0));
    one.until("trades again", |m| {
        m["type"] == "bar" && m["bar"][2] == 7000.0
    })
    .await;
}

#[tokio::test]
async fn quotes_from_the_ticker_and_from_trades() {
    let fake = Fake::binance().await;
    let server = Server::with_binance(&fake).await;
    let mut browser = server.browser().await;
    browser
        .send(json!({"op": "quotes", "symbols": ["binance:BTCUSDT", "binance:ETHUSDT"]}))
        .await;
    browser.until("live", |m| m["state"] == "live").await;
    fake.send(ticker("ETHUSDT", "3100.5", "3000"));
    let quote = browser.until("a quote", |m| m["type"] == "quote").await;
    assert_eq!(
        quote,
        json!({"type": "quote", "symbol": "binance:ETHUSDT", "last": 3100.5, "open24h": 3000.0})
    );
    let first = fake.with(|s| s.received[0].clone());
    assert_eq!(
        first["params"],
        json!(["btcusdt@miniTicker", "ethusdt@miniTicker"])
    );

    browser.sub("binance:BTCUSDT", "1m").await;
    browser.until("bars", |m| m["type"] == "bar").await;
    fake.send(ticker("BTCUSDT", "4000", "3900"));
    browser
        .until("the ticker", |m| {
            m["type"] == "quote" && m["last"] == 4000.0
        })
        .await;
    fake.send(trade(1, clock::now(), 4001.0));
    let quote = browser
        .until("the trade's quote", |m| {
            m["type"] == "quote" && m["last"] == 4001.0
        })
        .await;
    assert_eq!(quote["open24h"], 3900.0);

    browser.send(json!({"op": "quotes", "symbols": []})).await;
    fake.until("the unsubscribe", |s| {
        subscribed(&s.received, "UNSUBSCRIBE", "ethusdt@miniTicker")
    })
    .await;
}

#[tokio::test]
async fn symbols_carry_the_days_volume() {
    let fake = Fake::binance().await;
    let server = Server::with_binance(&fake).await;
    let eth = server.symbols("ethusdt").await;
    assert_eq!(eth[0]["id"], "binance:ETHUSDT");
    assert_eq!(eth[0]["volume"], 429135.9845);
    let quiet = server.symbols("quietusdt").await;
    assert_eq!(quiet[0].get("volume"), None, "the source did not say");
}

#[tokio::test]
async fn symbols_do_not_wait_for_a_silent_volume_route() {
    let fake = Fake::binance().await;
    fake.with(|s| s.hang_stats = true);
    let server = Server::with_binance(&fake).await;
    let all = server.symbols("").await;
    assert_eq!(all.len(), 4);
    assert!(all.iter().all(|s| s.get("volume").is_none()));
}

#[tokio::test]
async fn unknown_symbols_are_said_to_be_unknown() {
    let fake = Fake::binance().await;
    let server = Server::with_binance(&fake).await;
    let (status, body) = server
        .get("/api/candles?symbol=binance:NOPEUSDT&tf=1h")
        .await;
    assert_eq!(status, 404);
    assert_eq!(body["error"], "There is no symbol called binance:NOPEUSDT.");
    assert_eq!(fake.with(|s| s.requests.len()), 0, "Binance is not asked");

    // Listed a moment ago, and gone now.
    let (status, body) = server
        .get("/api/candles?symbol=binance:GONEUSDT&tf=1h")
        .await;
    assert_eq!(status, 404);
    assert_eq!(body["error"], "Binance does not know GONEUSDT.");
}

#[tokio::test]
async fn a_ban_is_not_asked_again() {
    let fake = Fake::binance().await;
    let server = Server::with_binance(&fake).await;
    server.symbols("btc").await;
    fake.with(|s| s.limit = Some(418));
    for symbol in ["BTCUSDT", "ETHUSDT"] {
        let (status, body) = server
            .get(&format!("/api/candles?symbol=binance:{symbol}&tf=1h"))
            .await;
        assert_eq!(status, 503);
        assert_eq!(
            body["error"],
            "Binance is asking us to slow down. Try again in a moment."
        );
    }
    assert_eq!(fake.with(|s| s.requests.len()), 1);
}

#[tokio::test]
async fn the_second_address_serves_where_the_first_refuses() {
    let refusing = Fake::refusing().await;
    let fake = Fake::binance().await;
    let mut c = config(Mode::Open);
    c.binance_rest = format!("http://{},http://{}", refusing.addr, fake.addr);
    c.binance_ws = format!("ws://{}/ws,ws://{}/ws", refusing.addr, fake.addr);
    let server = Server::start(c).await;
    server.symbols("btc").await;
    refusing.with(|s| s.requests.clear());
    let (bars, _) = server
        .candles("symbol=binance:BTCUSDT&tf=1h&limit=100")
        .await;
    assert_eq!(bars.len(), 100);
    assert_eq!(
        refusing.with(|s| s.requests.len()),
        0,
        "the address that answered is remembered"
    );

    let mut browser = server.browser().await;
    browser.sub("binance:BTCUSDT", "1m").await;
    browser.until("live", |m| m["state"] == "live").await;
    assert_eq!(fake.with(|s| s.connections), 1);
}
