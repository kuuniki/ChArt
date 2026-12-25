mod common;

use common::{Fake, Server, price};
use serde_json::{Value, json};
use wickit_core::Timeframe;
use wickit_server::{
    clock,
    providers::{Backoff, Provider, ProviderError, hyperliquid::Hyperliquid},
};

const NOTICE: &str = "Contract price, not the market’s own";

fn times(bars: &[Value]) -> Vec<i64> {
    bars.iter().map(|b| b[0].as_i64().unwrap()).collect()
}

/// A server that already has the list of markets, and a fake that has forgotten the requests.
async fn start(fake: &Fake) -> Server {
    let server = Server::with_hyperliquid(fake).await;
    server.symbols("tsla").await;
    fake.with(|s| s.requests.clear());
    server
}

fn asked(fake: &Fake) -> usize {
    fake.with(|s| s.requests.len())
}

/// The source itself, with nothing of the app between it and the fake.
fn source(fake: &Fake) -> Hyperliquid {
    Hyperliquid::new(
        format!("http://{}/info", fake.addr),
        String::new(),
        Backoff::new(Default::default(), Default::default()),
    )
}

/// How many intervals of `step` the last request spanned.
fn last_span(fake: &Fake, step: i64) -> i64 {
    let request = fake.with(|s| s.requests.last().unwrap().clone());
    let mut ends = request.rsplit(' ').map(|n| n.parse::<i64>().unwrap());
    let (end, start) = (ends.next().unwrap(), ends.next().unwrap());
    (end - start) / step + 1
}

/// The open times of every `step` from `newest` back, `count` of them, oldest first.
fn back(newest: i64, step: i64, count: i64) -> Vec<i64> {
    (0..count).rev().map(|n| newest - n * step).collect()
}

#[tokio::test]
async fn the_first_page_takes_one_request() {
    let fake = Fake::hyperliquid().await;
    let server = start(&fake).await;
    let (bars, more) = server
        .candles("symbol=hyperliquid:TSLA&tf=1m&limit=500")
        .await;
    assert_eq!(bars.len(), 500);
    assert!(more);
    assert_eq!(asked(&fake), 1);
    server.shut_down().await;
}

#[tokio::test]
async fn pages_back_to_the_first_candle_and_ends_there() {
    let fake = Fake::hyperliquid().await;
    let hour = Timeframe::H1.bucket(clock::now());
    fake.with(|s| s.listed = hour - 3000 * 3600);
    let server = start(&fake).await;
    let mut all: Vec<i64> = Vec::new();
    let mut before = String::new();
    loop {
        let query = format!("symbol=hyperliquid:TSLA&tf=1h&limit=700{before}");
        let (bars, more) = server.candles(&query).await;
        let mut page = times(&bars);
        before = format!("&before={}", page[0]);
        page.extend(&all);
        all = page;
        if !more {
            break;
        }
    }
    assert_eq!(all, back(all[all.len() - 1], 3600, 3001));
    assert!(all[all.len() - 1] >= hour);
    server.shut_down().await;
}

#[tokio::test]
async fn a_quiet_market_still_gives_a_full_page() {
    let fake = Fake::hyperliquid().await;
    let minute = Timeframe::M1.bucket(clock::now());
    // 100 bars up to now, and before them more than two requests of flat candles.
    let silence = (minute - 12_000 * 60, minute - 99 * 60);
    fake.with(|s| s.silence = silence);
    let server = start(&fake).await;
    let (bars, more) = server
        .candles("symbol=hyperliquid:TSLA&tf=1m&limit=500")
        .await;
    let got = times(&bars);
    assert_eq!(got.len(), 500);
    assert!(more);
    assert!(got.iter().all(|t| *t < silence.0 || *t >= silence.1));
    assert!(got[0] < silence.0);
    server.shut_down().await;
}

#[tokio::test]
async fn asking_again_for_the_newest_bars_costs_one_small_request() {
    let fake = Fake::hyperliquid().await;
    let hour = Timeframe::H1.bucket(clock::now());
    // 100 bars up to now, and before them more than two requests of flat candles.
    fake.with(|s| s.silence = (hour - 12_000 * 3600, hour - 99 * 3600));
    let source = source(&fake);
    let first = source
        .history("TSLA", Timeframe::H1, None, 500)
        .await
        .unwrap();
    let cost = asked(&fake);
    assert!(cost > 2, "a walk through the quiet stretch");

    // Every candle the fake hands out from now on has more volume.
    fake.with(|s| s.extra = 5.0);
    let again = source
        .history("TSLA", Timeframe::H1, None, 500)
        .await
        .unwrap();
    assert_eq!(asked(&fake), cost + 1);
    assert!(last_span(&fake, 3600) <= 3);
    let times = |bars: &[wickit_core::Bar]| bars.iter().map(|b| b.t).collect::<Vec<_>>();
    assert_eq!(times(&again), times(&first));
    // Only the candles that could still change were read again: the last two.
    let read_again = again.iter().filter(|b| b.v == 15.0).count();
    assert!((1..=2).contains(&read_again));
    assert!(again.iter().rev().take(read_again).all(|b| b.v == 15.0));

    // Fewer bars come from what is kept, too.
    let few = source
        .history("TSLA", Timeframe::H1, None, 10)
        .await
        .unwrap();
    assert_eq!(asked(&fake), cost + 2);
    assert_eq!(times(&few), times(&again[490..]));
}

#[tokio::test]
async fn a_larger_ask_reads_on_from_where_the_last_one_stopped() {
    let fake = Fake::hyperliquid().await;
    let source = source(&fake);
    let few = source
        .history("TSLA", Timeframe::H1, None, 10)
        .await
        .unwrap();
    assert_eq!((few.len(), asked(&fake)), (10, 1));
    let reached = fake.with(|s| s.requests[0].clone());
    let reached: i64 = reached.rsplit(' ').nth(1).unwrap().parse().unwrap();

    let many = source
        .history("TSLA", Timeframe::H1, None, 500)
        .await
        .unwrap();
    assert_eq!(
        asked(&fake),
        3,
        "the newest again, and one request for the older"
    );
    let older = fake.with(|s| s.requests[2].clone());
    let older: i64 = older.rsplit(' ').next().unwrap().parse().unwrap();
    assert_eq!(older, reached - 3600, "no candle is read twice");
    let got: Vec<i64> = many.iter().map(|b| b.t).collect();
    assert_eq!(got, back(few[9].t, 3600, 500));
}

#[tokio::test]
async fn a_market_younger_than_a_page_is_not_walked_again() {
    let fake = Fake::hyperliquid().await;
    let hour = Timeframe::H1.bucket(clock::now());
    fake.with(|s| s.listed = hour - 50 * 3600);
    let source = source(&fake);
    for requests in [1, 2] {
        let bars = source
            .history("TSLA", Timeframe::H1, None, 500)
            .await
            .unwrap();
        assert_eq!(bars.len(), 51, "short, which says it is the whole series");
        assert_eq!(asked(&fake), requests);
    }
    assert!(last_span(&fake, 3600) <= 3);
}

#[tokio::test]
async fn a_market_whose_last_trade_was_days_ago() {
    let fake = Fake::hyperliquid().await;
    let last = Timeframe::M1.bucket(clock::now()) - 3 * 86_400;
    fake.with(|s| s.until = Some(last + 60));
    let server = start(&fake).await;
    let (bars, more) = server
        .candles("symbol=hyperliquid:TSLA&tf=1m&limit=500")
        .await;
    assert_eq!(times(&bars), back(last, 60, 500));
    assert!(more);
    assert_eq!(asked(&fake), 2);
    server.shut_down().await;
}

#[tokio::test]
async fn a_market_that_never_traded() {
    let fake = Fake::hyperliquid().await;
    fake.with(|s| s.until = Some(0));
    let server = start(&fake).await;
    let (bars, more) = server
        .candles("symbol=hyperliquid:TSLA&tf=1m&limit=500")
        .await;
    assert!(bars.is_empty() && !more);
    assert_eq!(asked(&fake), 6, "a look far enough back");
    server.shut_down().await;
}

#[tokio::test]
async fn asking_after_the_last_trade_does_not_end_the_series() {
    let fake = Fake::hyperliquid().await;
    let minute = Timeframe::M1.bucket(clock::now());
    let last = minute - 86_400;
    fake.with(|s| s.until = Some(last + 60));
    let server = start(&fake).await;
    let query = format!(
        "symbol=hyperliquid:TSLA&tf=1m&limit=100&before={}",
        minute - 3600
    );
    let (bars, more) = server.candles(&query).await;
    assert_eq!(times(&bars), back(last, 60, 100));
    assert!(more);
    let query = format!(
        "symbol=hyperliquid:TSLA&tf=1m&limit=1500&before={}",
        times(&bars)[0]
    );
    let (older, more) = server.candles(&query).await;
    assert_eq!(times(&older), back(last - 100 * 60, 60, 1500));
    assert!(more);
    server.shut_down().await;
}

#[tokio::test]
async fn unknown_symbols_are_not_asked_for() {
    let fake = Fake::hyperliquid().await;
    let server = start(&fake).await;
    let (status, body) = server
        .get("/api/candles?symbol=hyperliquid:NOPE&tf=1h")
        .await;
    assert_eq!(status, 404);
    assert_eq!(body["error"], "There is no symbol called hyperliquid:NOPE.");
    assert_eq!(asked(&fake), 0);
    server.shut_down().await;

    // The source itself, which the list of symbols does not shield.
    let source = source(&fake);
    let got = source.history("NOPE", Timeframe::H1, None, 10).await;
    assert_eq!(got, Err(ProviderError::UnknownSymbol));
    assert_eq!(asked(&fake), 0, "Hyperliquid is not asked");
    let got = source.history("OLD", Timeframe::H1, None, 10).await;
    assert_eq!(got.unwrap().len(), 10, "delisted, but a name it knows");
}

#[tokio::test]
async fn a_refusal_is_an_error_and_never_a_short_page() {
    let fake = Fake::hyperliquid().await;
    let server = start(&fake).await;
    fake.with(|s| s.fail_rest = true);
    let (status, _) = server
        .get("/api/candles?symbol=hyperliquid:TSLA&tf=1h")
        .await;
    assert_ne!(status, 200);
    fake.with(|s| s.fail_rest = false);
    let (bars, more) = server.candles("symbol=hyperliquid:TSLA&tf=1h").await;
    assert_eq!((bars.len(), more), (500, true));
    server.shut_down().await;
}

#[tokio::test]
async fn live_bars_each_with_the_notice() {
    let fake = Fake::hyperliquid().await;
    let server = start(&fake).await;
    let mut browser = server.browser().await;
    let noticed = |m: &Value| m["type"] == "notice" && m["message"] == NOTICE;
    browser.sub("hyperliquid:TSLA", "1m").await;
    let [notice, _] = browser
        .each("the notice and bars", [&noticed, &|m| m["type"] == "bar"])
        .await;
    assert_eq!(notice["symbol"], "hyperliquid:TSLA");
    assert_eq!(
        fake.with(|s| s.received[0].clone()),
        json!({"method": "subscribe",
            "subscription": {"type": "candle", "coin": "xyz:TSLA", "interval": "1m"}})
    );

    let minute = Timeframe::M1.bucket(clock::now());
    let p = price(minute).to_string();
    fake.send(json!({"channel": "candle", "data": {"t": minute * 1000,
        "T": (minute + 60) * 1000 - 1, "s": "xyz:TSLA", "i": "1m",
        "o": p, "c": "5000", "h": "5000", "l": p, "v": "20", "n": 4}}));
    browser
        .until("the live bar", |m| {
            m["type"] == "bar" && m["bar"][4] == 5000.0
        })
        .await;

    browser.sub("hyperliquid:TSLA", "1h").await;
    browser.until("the notice again", noticed).await;

    fake.kick();
    browser
        .until("the outage", |m| {
            m["type"] == "status" && m["state"] == "connecting"
        })
        .await;
    browser
        .until("the notice after reconnecting", noticed)
        .await;
}

#[tokio::test]
async fn quotes_from_the_last_trade_and_the_price_a_day_ago() {
    let fake = Fake::hyperliquid().await;
    let server = start(&fake).await;
    let mut browser = server.browser().await;
    browser
        .send(json!({"op": "quotes", "symbols": ["hyperliquid:TSLA", "hyperliquid:GOLD"]}))
        .await;
    let quote = browser
        .until("a quote", |m| m["symbol"] == "hyperliquid:TSLA")
        .await;
    assert_eq!(
        quote,
        json!({"type": "quote", "symbol": "hyperliquid:TSLA", "last": 392.5, "open24h": 380.0})
    );
    fake.send(json!({"channel": "trades", "data":
        [{"coin": "xyz:TSLA", "px": "393", "sz": "1", "time": 3000}]}));
    browser
        .until("the new trade", |m| {
            m["type"] == "quote" && m["last"] == 393.0
        })
        .await;
    browser
        .send(json!({"op": "quotes", "symbols": ["hyperliquid:GOLD"]}))
        .await;
    fake.until("the unsubscribe", |s| {
        s.received
            .iter()
            .any(|m| m["method"] == "unsubscribe" && m["subscription"]["coin"] == "xyz:TSLA")
    })
    .await;
}

#[tokio::test]
async fn symbols_say_what_they_are_and_sit_in_their_tab() {
    let fake = Fake::hyperliquid().await;
    let server = start(&fake).await;
    let tsla = server.symbols("tesla").await;
    assert_eq!(tsla[0]["id"], "hyperliquid:TSLA");
    assert_eq!(tsla[0]["name"], "Stock contract · tesla, ev");
    assert_eq!(tsla[0]["volume"], 100.0);
    let tab = |market: &str| {
        let path = format!("/api/symbols?q=&market={market}");
        let server = &server;
        async move {
            let (_, list) = server.get(&path).await;
            let ids = list.as_array().unwrap().iter().map(|s| s["id"].clone());
            ids.collect::<Vec<_>>()
        }
    };
    assert_eq!(tab("us_stocks").await, ["hyperliquid:TSLA"]);
    assert_eq!(tab("forex").await, ["hyperliquid:GOLD"]);
    assert!(tab("always").await.is_empty());
    server.shut_down().await;
}
