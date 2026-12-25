mod common;

use common::{Fake, Server, price};
use serde_json::{Value, json};
use wickit_core::{Timeframe, date};
use wickit_server::clock;

fn ohlc(interval: i64, t: i64, close: f64, volume: f64) -> Value {
    json!({"channel": "ohlc", "type": "update", "timestamp": date::iso(t), "data": [{
        "symbol": "BTC/USD", "open": 50.0, "high": 9000.0, "low": 40.0, "close": close,
        "trades": 3, "volume": volume, "vwap": 60.0, "interval_begin": date::iso(t),
        "interval": interval, "timestamp": date::iso(t + interval * 60)}]})
}

#[tokio::test]
async fn history_ends_where_kraken_ends() {
    let fake = Fake::kraken().await;
    let server = Server::with_kraken(&fake).await;
    let (bars, more) = server
        .candles("symbol=kraken:BTC/USD&tf=1h&limit=1500")
        .await;
    assert!(!more);
    assert_eq!(bars.len(), 721);
    let first = bars[0][0].as_i64().unwrap();
    let query = format!("symbol=kraken:BTC/USD&tf=1h&before={first}");
    assert_eq!(server.candles(&query).await, (vec![], false));
    assert_eq!(
        fake.with(|s| s.requests.clone()),
        ["BTC/USD 60"],
        "no useless requests"
    );

    let (weeks, more) = server
        .candles("symbol=kraken:BTC/USD&tf=1W&limit=500")
        .await;
    assert!(!more && (102..=103).contains(&weeks.len()));
    let last = weeks.len() - 1;
    assert!(
        weeks[..last].iter().all(|w| w[5] == 70.0),
        "only whole weeks"
    );
}

#[tokio::test]
async fn live_bars_wide_bars_and_a_disconnect() {
    let fake = Fake::kraken().await;
    let server = Server::with_kraken(&fake).await;
    let mut browser = server.browser().await;
    // 2h is folded from 1h. The exchange gives one interval per symbol, so 1D is built from trades.
    browser.sub("kraken:BTC/USD", "1h").await;
    browser
        .until("1h", |m| m["tf"] == "1h" && m["closed"] == false)
        .await;
    browser.sub("kraken:BTC/USD", "2h").await;
    browser.sub("kraken:BTC/USD", "1D").await;
    let day = Timeframe::D1.bucket(clock::now());
    let daily = browser
        .until("1D", |m| m["tf"] == "1D" && m["closed"] == false)
        .await;
    assert_eq!(daily["bar"][0], day);
    fake.until("the trade channel", |s| {
        s.received.iter().any(|m| m["params"]["channel"] == "trade")
    })
    .await;
    // One more that is built from trades that are already coming in.
    browser.sub("kraken:BTC/USD", "5m").await;
    browser
        .until("5m", |m| m["tf"] == "5m" && m["closed"] == false)
        .await;
    assert_eq!(fake.with(|s| s.connections), 1);

    let hour = Timeframe::H1.bucket(clock::now());
    let two = Timeframe::H2.bucket(hour);
    fake.send(ohlc(60, hour, 8000.0, 33.0));
    let bar = browser
        .until("2h", |m| m["tf"] == "2h" && m["bar"][4] == 8000.0)
        .await;
    let volume = if hour == two { 33.0 } else { 43.0 };
    assert_eq!(
        (&bar["bar"][0], &bar["bar"][5]),
        (&json!(two), &json!(volume))
    );

    fake.send(json!({"channel": "trade", "type": "update", "data": [{"symbol": "BTC/USD", "side": "buy",
        "price": 9999.0, "qty": 1.0, "ord_type": "limit", "trade_id": 77, "timestamp": date::iso(clock::now())}]}));
    let daily = browser
        .until("the trade in 1D", |m| {
            m["tf"] == "1D" && m["bar"][4] == 9999.0
        })
        .await;
    assert_eq!(daily["bar"][5], 11.0);
    // The hourly series has its own bars and must not count the trade again.
    let (bars, _) = server.candles("symbol=kraken:BTC/USD&tf=1h&limit=1").await;
    assert_eq!(bars[0], json!([hour, 50.0, 9000.0, 40.0, 8000.0, 33.0]));

    fake.with(|s| s.ohlc.clear());
    fake.kick();
    browser
        .until("the outage", |m| m["state"] == "connecting")
        .await;
    let mut waiting = vec!["1h", "2h", "1D"];
    while !waiting.is_empty() {
        let m = browser
            .until("every resync", |m| m["type"] == "resync")
            .await;
        waiting.retain(|tf| m["tf"] != *tf);
    }
    let (bars, _) = server.candles("symbol=kraken:BTC/USD&tf=1h&limit=1").await;
    assert_eq!(bars[0][1], price(hour), "nothing stale survives");
}

#[tokio::test]
async fn quotes_carry_the_day_open() {
    let fake = Fake::kraken().await;
    let server = Server::with_kraken(&fake).await;
    let mut browser = server.browser().await;
    browser
        .send(json!({"op": "quotes", "symbols": ["kraken:ETH/USD"]}))
        .await;
    fake.until("the ticker channel", |s| {
        s.received
            .iter()
            .any(|m| m["params"]["channel"] == "ticker")
    })
    .await;
    fake.send(
        json!({"channel": "ticker", "type": "update", "data": [{"symbol": "ETH/USD",
        "last": 3000.3, "change": 100.1, "change_pct": 3.45}]}),
    );
    let quote = browser.until("a quote", |m| m["type"] == "quote").await;
    assert_eq!(
        (&quote["last"], &quote["open24h"]),
        (&json!(3000.3), &json!(2900.2))
    );
}

#[tokio::test]
async fn symbols_carry_the_days_volume() {
    let fake = Fake::kraken().await;
    let server = Server::with_kraken(&fake).await;
    assert_eq!(server.symbols("eth").await[0]["volume"], 64762.62788914);
    assert_eq!(server.symbols("btc").await[0]["volume"], 2500.25);
}

#[tokio::test]
async fn symbols_load_without_volumes_when_the_ticker_fails() {
    let fake = Fake::kraken().await;
    fake.with(|s| s.fail_stats = true);
    let server = Server::with_kraken(&fake).await;
    let all = server.symbols("").await;
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|s| s.get("volume").is_none()));
}

#[tokio::test]
async fn symbols_do_not_wait_for_a_silent_ticker_route() {
    let fake = Fake::kraken().await;
    fake.with(|s| s.hang_stats = true);
    let server = Server::with_kraken(&fake).await;
    let all = server.symbols("").await;
    assert_eq!(all.len(), 2);
    assert!(all.iter().all(|s| s.get("volume").is_none()));
}

/// Talks to the real exchange. Run with `cargo test --test kraken -- --ignored`.
#[tokio::test]
#[ignore = "needs the internet"]
async fn real_weekly_bars_match_real_daily_bars() {
    let mut config = common::config(wickit_server::auth::Mode::Open);
    config.kraken_rest = "https://api.kraken.com".into();
    let server = Server::start(config).await;
    let (days, _) = server
        .candles("symbol=kraken:BTC/USD&tf=1D&limit=1500")
        .await;
    let (weeks, more) = server
        .candles("symbol=kraken:BTC/USD&tf=1W&limit=1500")
        .await;
    assert!(!more && weeks.len() > 100, "{} weeks", weeks.len());
    let n = |v: &Value| v.as_f64().unwrap();
    // Today's bar moves between the two requests.
    for week in &weeks[..weeks.len() - 1] {
        let start = week[0].as_i64().unwrap();
        let inside: Vec<&Value> = days
            .iter()
            .filter(|d| (start..start + 7 * 86_400).contains(&d[0].as_i64().unwrap()))
            .collect();
        assert_eq!((inside.len(), start % (7 * 86_400)), (7, 4 * 86_400));
        assert_eq!(week[1], inside[0][1]);
        assert_eq!(week[4], inside[6][4]);
        assert_eq!(
            n(&week[2]),
            inside.iter().map(|d| n(&d[2])).fold(0.0, f64::max)
        );
        assert_eq!(
            n(&week[3]),
            inside.iter().map(|d| n(&d[3])).fold(f64::MAX, f64::min)
        );
        let volume: f64 = inside.iter().map(|d| n(&d[5])).sum();
        assert!((n(&week[5]) - volume).abs() < 1e-6);
    }
}
