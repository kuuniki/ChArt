mod common;

use std::time::Duration;

use common::{Fake, Server, price};
use serde_json::{Value, json};
use wickit_core::{Timeframe, date};
use wickit_server::clock;

const DAY: i64 = 86_400;

fn trade(id: u64, t: i64, p: f64) -> Value {
    json!({"type": "match", "trade_id": id, "product_id": "BTC-USD", "side": "buy", "size": "2",
        "price": p.to_string(), "sequence": id, "time": date::iso(t)})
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

#[tokio::test]
async fn pages_back_over_a_silence_to_the_listing() {
    let fake = Fake::coinbase().await;
    let hour = Timeframe::H1.bucket(clock::now());
    let listed = hour - 5000 * 3600;
    // Longer than one page of hours, so whole requests come back empty.
    let silence = (
        Timeframe::D1.bucket(hour - 2000 * 3600),
        Timeframe::D1.bucket(hour - 1200 * 3600),
    );
    fake.with(|s| {
        s.listed = listed;
        s.silence = silence;
    });
    let server = Server::with_coinbase(&fake).await;
    let mut all: Vec<i64> = Vec::new();
    let mut before = String::new();
    loop {
        let query = format!("symbol=coinbase:QUIET-USD&tf=1h&limit=700{before}");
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

    // The second visit needs only the newest bars.
    fake.with(|s| s.requests.clear());
    let query = format!("symbol=coinbase:QUIET-USD&tf=1h&limit=1500&before={hour}");
    let (bars, _) = server.candles(&query).await;
    assert_eq!(bars.len(), 1500);
    assert_eq!(fake.with(|s| s.requests.len()), 0);
    server.shut_down().await;
}

#[tokio::test]
async fn wide_bars_are_built_from_native_ones() {
    let fake = Fake::coinbase().await;
    let server = Server::with_coinbase(&fake).await;
    let (bars, more) = server
        .candles("symbol=coinbase:BTC-USD&tf=4h&limit=400")
        .await;
    assert!(more && bars.len() == 400);
    for bar in &bars[..399] {
        let t = bar[0].as_i64().unwrap();
        assert_eq!(t % 14_400, 0);
        assert_eq!(bar[1], price(t));
        assert_eq!(bar[4], price(t + 3 * 3600) + 0.5);
        assert_eq!(bar[5], 40.0);
    }
    let (weeks, _) = server
        .candles("symbol=coinbase:BTC-USD&tf=1W&limit=5")
        .await;
    assert!(times(&weeks).iter().all(|t| (t - 4 * DAY) % (7 * DAY) == 0));
    assert_eq!(weeks[1][5], 70.0);
}

#[tokio::test]
async fn live_trades_gaps_and_reconnects() {
    let fake = Fake::coinbase().await;
    let server = Server::with_coinbase(&fake).await;
    let mut one = server.browser().await;
    let mut two = server.browser().await;
    early_in_a_minute().await;
    one.sub("coinbase:BTC-USD", "1m").await;
    two.sub("coinbase:BTC-USD", "5m").await;
    two.sub("coinbase:BTC-USD", "1m").await;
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

    // The next minute closes this one at once.
    fake.send(trade(103, minute + 60, 4000.0));
    let closed = one
        .until("the close", |m| {
            m["type"] == "bar" && m["closed"] == true && m["bar"][0] == minute
        })
        .await;
    assert_eq!(closed["tf"], "1m");
    let next = one
        .until("the next bar", |m| {
            m["closed"] == false && m["bar"][0] == minute + 60
        })
        .await;
    assert_eq!(
        next["bar"],
        json!([minute + 60, 4000.0, 4000.0, 4000.0, 4000.0, 2.0])
    );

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
        (&json!("coinbase:BTC-USD"), &json!("1m"))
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

/// The source confirms a symbol once, however many timeframes follow.
#[tokio::test]
async fn a_timeframe_opened_later_is_live_too() {
    let fake = Fake::coinbase().await;
    let server = Server::with_coinbase(&fake).await;
    let mut page = server.browser().await;
    early_in_a_minute().await;
    let now = clock::now();
    page.sub("coinbase:BTC-USD", "1m").await;
    page.until("bars at 1m", |m| m["type"] == "bar").await;
    fake.send(trade(100, now, 5000.0));
    page.until("the trade", |m| m["bar"][4] == 5000.0).await;

    for tf in ["5m", "4h"] {
        page.sub("coinbase:BTC-USD", tf).await;
        page.until("bars there", |m| m["type"] == "bar" && m["tf"] == tf)
            .await;
    }
    fake.send(trade(101, now, 5001.0));
    page.until("the next trade", |m| {
        m["tf"] == "5m" && m["bar"][4] == 5001.0
    })
    .await;
}

#[tokio::test]
async fn quotes_and_lingering_subscriptions() {
    let fake = Fake::coinbase().await;
    let server = Server::with_coinbase(&fake).await;
    let mut browser = server.browser().await;
    browser
        .send(json!({"op": "quotes", "symbols": ["coinbase:BTC-USD", "coinbase:ETH-USD", "coinbase:NOPE-USD"]}))
        .await;
    let error = browser.until("the refusal", |m| m["type"] == "error").await;
    assert_eq!(
        error["message"],
        "There is no symbol called coinbase:NOPE-USD."
    );
    browser.until("live", |m| m["state"] == "live").await;
    fake.send(
        json!({"type": "ticker", "product_id": "ETH-USD", "price": "3100.5", "open_24h": "3000"}),
    );
    let quote = browser.until("a quote", |m| m["type"] == "quote").await;
    assert_eq!(
        quote,
        json!({"type": "quote", "symbol": "coinbase:ETH-USD", "last": 3100.5, "open24h": 3000.0})
    );
    let subscribe = fake.with(|s| s.received[0].clone());
    assert_eq!(subscribe["channels"].as_array().unwrap().len(), 1);
    assert_eq!(subscribe["channels"][0]["name"], "ticker");

    // A second browser gets the last quote without waiting for the exchange.
    let mut late = server.browser().await;
    late.send(json!({"op": "quotes", "symbols": ["coinbase:ETH-USD"]}))
        .await;
    late.until("the known quote", |m| m["last"] == 3100.5).await;

    browser.send(json!({"op": "quotes", "symbols": []})).await;
    fake.until("the unsubscribe", |s| {
        s.received.iter().any(|m| {
            m["type"] == "unsubscribe" && m["channels"][0]["product_ids"] == json!(["BTC-USD"])
        })
    })
    .await;
    drop(late);
    drop(browser);
    for _ in 0..100 {
        if server.get("/api/providers").await.1[0]["status"] == "idle" {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the feed never went idle");
}

#[tokio::test]
async fn symbols_carry_the_days_volume() {
    let fake = Fake::coinbase().await;
    let server = Server::with_coinbase(&fake).await;
    let eth = server.symbols("eth").await;
    assert_eq!(eth[0]["volume"], 184876.95873021);
    assert_eq!(server.symbols("btc").await[0]["volume"], 9120.5);
    let quiet = server.symbols("quiet").await;
    assert_eq!(quiet[0].get("volume"), None, "the source did not say");
}

#[tokio::test]
async fn symbols_load_without_volumes_when_the_stats_fail() {
    let fake = Fake::coinbase().await;
    fake.with(|s| s.fail_stats = true);
    let server = Server::with_coinbase(&fake).await;
    let all = server.symbols("").await;
    assert_eq!(all.len(), 3);
    assert!(all.iter().all(|s| s.get("volume").is_none()));
}

#[tokio::test]
async fn symbols_do_not_wait_for_a_silent_stats_route() {
    let fake = Fake::coinbase().await;
    fake.with(|s| s.hang_stats = true);
    let server = Server::with_coinbase(&fake).await;
    let all = server.symbols("").await;
    assert_eq!(all.len(), 3);
    assert!(all.iter().all(|s| s.get("volume").is_none()));
}

#[tokio::test]
async fn an_outage_is_reported_not_hidden() {
    let fake = Fake::coinbase().await;
    let server = Server::with_coinbase(&fake).await;
    server
        .candles("symbol=coinbase:BTC-USD&tf=1h&limit=100")
        .await;
    fake.with(|s| s.fail_rest = true);
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let (status, body) = server
        .get("/api/candles?symbol=coinbase:BTC-USD&tf=1h")
        .await;
    assert_eq!(status, 502);
    assert_eq!(
        body["error"],
        "Coinbase could not be reached. Try again in a moment."
    );
}
