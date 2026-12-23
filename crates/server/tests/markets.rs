//! Stocks and forex against stand-ins for Alpaca and OANDA, on a Wednesday morning in New York.

mod common;
#[path = "common/markets.rs"]
mod markets;

use std::{sync::Once, time::Duration};

use common::{Browser, Server, config};
use markets::{KEY, Market, SECRET, TOKEN, price};
use serde_json::{Value, json};
use wickit_core::{Calendar, Timeframe, date};
use wickit_server::{auth::Mode, clock};

/// Wednesday 2026-03-11 10:30:05 in New York.
const NOW: i64 = 1_773_239_405;

fn morning() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| clock::start_at(NOW * 1000));
}

async fn stocks(alpaca: &Market) -> Server {
    morning();
    let mut c = config(Mode::Open);
    c.alpaca = alpaca.alpaca_urls();
    Server::start(c).await
}

async fn with_keys(alpaca: &Market) -> Server {
    let server = stocks(alpaca).await;
    let (status, report) = server
        .call(
            "PUT",
            "/api/keys/alpaca",
            Some(json!({"fields": {"key": KEY, "secret": SECRET}})),
        )
        .await;
    assert_eq!((status, &report["ok"]), (200, &json!(true)), "{report}");
    // The symbol list loads right after the keys arrive.
    for _ in 0..100 {
        let (_, list) = server.get("/api/symbols?q=apple").await;
        if list[0]["id"] == "alpaca:AAPL" {
            return server;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("no symbols");
}

fn t(iso: &str) -> i64 {
    date::parse_ms(iso).unwrap() / 1000
}

async fn bar(browser: &mut Browser, symbol: &str, accept: impl Fn(&Value) -> bool) -> Value {
    browser
        .until(symbol, |m| {
            m["type"] == "bar" && m["symbol"] == symbol && accept(m)
        })
        .await
}

#[tokio::test]
async fn keys_are_tried_saved_hidden_and_removed() {
    let alpaca = Market::alpaca().await;
    let server = stocks(&alpaca).await;
    let (status, body) = server.get("/api/candles?symbol=alpaca:AAPL&tf=1h").await;
    assert_eq!(status, 424, "{body}");
    assert!(
        body["error"]
            .as_str()
            .unwrap()
            .contains("Alpaca keys in Settings")
    );
    let (_, list) = server.get("/api/providers").await;
    let find = |list: &Value| {
        list.as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "alpaca")
            .unwrap()
            .clone()
    };
    assert_eq!(find(&list)["keys"], false);
    assert_eq!(find(&list)["hours"], "us_stocks");

    let put = async |secret: &str| {
        let body = json!({"fields": {"key": KEY, "secret": secret}});
        server.call("PUT", "/api/keys/alpaca", Some(body)).await.1
    };
    let wrong = put("nonsense").await;
    assert_eq!(wrong["ok"], false);
    assert!(
        wrong["message"]
            .as_str()
            .unwrap()
            .contains("did not accept")
    );
    assert_eq!(put("").await["message"], "Secret key is missing.");
    let (_, saved) = server.get("/api/keys").await;
    assert_eq!(saved[0]["configured"], false);

    let right = put(SECRET).await;
    assert_eq!(right["ok"], true, "{right}");
    let (_, saved) = server.get("/api/keys").await;
    assert_eq!(
        (&saved[0]["provider"], &saved[0]["configured"]),
        (&json!("alpaca"), &json!(true))
    );
    assert!(!saved.to_string().contains(SECRET) && !saved.to_string().contains(KEY));
    let file = std::fs::read_to_string(server.dir.path().join("data/vault.json")).unwrap();
    assert!(!file.contains(SECRET) && file.contains("alpaca"));
    let (status, again) = server.call("POST", "/api/keys/alpaca/test", None).await;
    assert_eq!((status, &again["ok"]), (200, &json!(true)));

    assert_eq!(server.call("DELETE", "/api/keys/alpaca", None).await.0, 204);
    assert_eq!(
        server.get("/api/candles?symbol=alpaca:AAPL&tf=1h").await.0,
        424
    );
    assert_eq!(
        server
            .call("PUT", "/api/keys/coinbase", Some(json!({"fields": {}})))
            .await
            .0,
        404
    );
    // Another site cannot change anything.
    let foreign = reqwest::Client::new()
        .delete(server.url("/api/keys/alpaca"))
        .header("origin", "https://elsewhere.example");
    assert_eq!(foreign.send().await.unwrap().status(), 403);
}

#[tokio::test]
async fn stock_bars_follow_the_trading_day() {
    let alpaca = Market::alpaca().await;
    let server = with_keys(&alpaca).await;
    let labels =
        |bars: &[Value]| -> Vec<i64> { bars.iter().map(|b| b[0].as_i64().unwrap()).collect() };

    let (_, page) = server
        .get("/api/candles?symbol=alpaca:AAPL&tf=1h&limit=9")
        .await;
    let bars = page["bars"].as_array().unwrap();
    let at = |hour: &str| t(&format!("2026-03-{hour}:30:00Z"));
    // Tuesday's seven hours from the 09:30 open, then today's first and the one forming.
    let expected = [
        "10T13", "10T14", "10T15", "10T16", "10T17", "10T18", "10T19", "11T13", "11T14",
    ];
    assert_eq!(labels(bars), expected.map(at));
    assert_eq!(bars[0][1], price("AAPL", at("10T13")));
    // The last hour of a day has 30 minutes.
    assert_eq!(bars[6][4], price("AAPL", t("2026-03-10T20:00:00Z")));
    // Full-market volume ends at 10:15.
    assert_eq!(page["partial_from"], at("11T13"));
    let whole = bars[7][5].as_f64().unwrap() / bars[0][5].as_f64().unwrap();
    assert!(
        (0.7..0.8).contains(&whole),
        "45 of 60 minutes are whole: {whole}"
    );
    assert_eq!(page["more"], true);

    // Four-hour bars: 09:30 and 13:30; winter time before 8 March.
    let (bars, _) = server.candles("symbol=alpaca:AAPL&tf=4h&limit=200").await;
    assert_eq!(bars.len(), 200);
    let cal = Calendar::UsStocks {
        extended: false,
        days: std::sync::Arc::default(),
    };
    assert!(
        labels(&bars)
            .iter()
            .all(|l| cal.bucket(Timeframe::H4, *l) == *l && cal.is_open(*l))
    );
    assert!(labels(&bars).contains(&t("2026-03-06T14:30:00Z")));

    // Days are labelled with their date, weeks with their Monday, also when that was a holiday.
    let (days, _) = server.candles("symbol=alpaca:AAPL&tf=1D&limit=30").await;
    assert_eq!(days.last().unwrap()[0], t("2026-03-11T00:00:00Z"));
    assert!(
        !labels(&days).contains(&t("2026-02-16T00:00:00Z")),
        "Presidents' Day"
    );
    let (weeks, _) = server.candles("symbol=alpaca:AAPL&tf=1W&limit=120").await;
    assert_eq!(weeks.len(), 120);
    assert!(labels(&weeks).contains(&t("2026-02-16T00:00:00Z")));

    // Scrolling back joins without a hole or a repeat, and comes from the store the second time.
    let all = server
        .candles("symbol=alpaca:AAPL&tf=15m&limit=300")
        .await
        .0;
    let before = all[150][0].as_i64().unwrap();
    alpaca.with(|s| s.requests.clear());
    let older = server
        .candles(&format!(
            "symbol=alpaca:AAPL&tf=15m&limit=100&before={before}"
        ))
        .await
        .0;
    assert_eq!(older, all[50..150]);
    assert!(alpaca.with(|s| s.requests.is_empty()));

    // The same stock with extended hours starts at 04:00 New York time.
    let (bars, _) = server.candles("symbol=alpaca:AAPL_EXT&tf=1h&limit=8").await;
    assert_eq!(bars[1][0], t("2026-03-11T08:00:00Z"));
}

#[tokio::test]
async fn stock_prices_arrive_live_and_say_that_they_are_partial() {
    let alpaca = Market::alpaca().await;
    let server = with_keys(&alpaca).await;
    let mut browser = server.browser().await;
    browser.sub("alpaca:AAPL", "5m").await;
    browser.sub("alpaca:AAPL", "1W").await;
    browser
        .send(json!({"op": "quotes", "symbols": ["alpaca:AAPL", "alpaca:MSFT"]}))
        .await;
    alpaca
        .until("both stocks", |s| s.subscribed.len() == 2)
        .await;
    // Both load side by side, so either can be first.
    let [first, _] = browser
        .each(
            "both charts",
            [&|m| m["tf"] == "5m" && m["closed"] == true, &|m| {
                m["tf"] == "1W" && m["closed"] == false
            }],
        )
        .await;
    assert_eq!(first["partial"], true);

    // One trade changes the five minutes and the week, the next one the watchlist.
    alpaca.stock_trade("AAPL", clock::now_ms(), 999.0, 10.0);
    let [live, week] = browser
        .each(
            "the trade in both charts",
            [&|m| m["tf"] == "5m" && m["bar"][4] == 999.0, &|m| {
                m["tf"] == "1W" && m["bar"][4] == 999.0
            }],
        )
        .await;
    assert_eq!(
        (&live["bar"][0], &live["bar"][5]),
        (&json!(NOW / 300 * 300), &json!(10.0))
    );
    assert_eq!(live["partial"], true);
    assert_eq!(week["bar"][0], t("2026-03-09T00:00:00Z"));
    alpaca.stock_trade("AAPL", clock::now_ms(), 998.0, 10.0);
    let quote = browser
        .until("the quote", |m| m["type"] == "quote" && m["last"] == 998.0)
        .await;
    let close = price("AAPL", t("2026-03-10T20:00:00Z"));
    assert!((quote["open24h"].as_f64().unwrap() - close).abs() < 1e-9);

    // After an interruption the chart is told to load again.
    alpaca.kick();
    browser
        .until("a resync", |m| m["type"] == "resync" && m["tf"] == "5m")
        .await;
    alpaca
        .until("a second connection", |s| s.connections >= 3)
        .await;
}

#[tokio::test]
async fn the_limits_of_the_free_plan_are_explained() {
    let alpaca = Market::alpaca().await;
    alpaca.with(|s| s.room = 1);
    let server = with_keys(&alpaca).await;
    let mut browser = server.browser().await;
    browser.sub("alpaca:AAPL", "5m").await;
    bar(&mut browser, "alpaca:AAPL", |_| true).await;
    browser.sub("alpaca:MSFT", "5m").await;
    let notice = browser.until("the notice", |m| m["type"] == "notice").await;
    assert_eq!(notice["symbol"], "alpaca:MSFT");
    assert!(
        notice["message"]
            .as_str()
            .unwrap()
            .contains("streams 1 symbols")
    );

    // A second program with the same account.
    let other = with_keys(&alpaca).await;
    let mut second = other.browser().await;
    second.sub("alpaca:SPY", "5m").await;
    let status = second
        .until("the status", |m| {
            m["type"] == "status" && m["provider"] == "alpaca" && !m["message"].is_null()
        })
        .await;
    assert!(
        status["message"]
            .as_str()
            .unwrap()
            .contains("another program")
    );
}

#[tokio::test]
async fn a_share_split_reloads_the_history() {
    let alpaca = Market::alpaca().await;
    let server = with_keys(&alpaca).await;
    let query = "symbol=alpaca:NVDA&tf=1D&limit=50";
    let before = server.candles(query).await.0;
    let split = |db: &str| {
        // As if the last look had been a week ago.
        let db = rusqlite::Connection::open(server.dir.path().join(db)).unwrap();
        let week = t("2026-03-04T00:00:00Z").to_string();
        db.execute(
            "UPDATE meta SET value = ? WHERE key = 'splits:alpaca:NVDA'",
            [week],
        )
        .unwrap();
        db.execute("UPDATE bars SET c = 1, l = 1", []).unwrap();
    };
    split("data/wickit.db");
    // Until then, the newest bars are shared from memory.
    tokio::time::sleep(Duration::from_millis(2100)).await;
    assert_eq!(
        server.candles(query).await.0[0][4],
        1.0,
        "checked once a day"
    );
    let dir = server.dir.path().join("data");
    let copy = tempfile::tempdir().unwrap();
    for file in std::fs::read_dir(&dir).unwrap() {
        let file = file.unwrap();
        std::fs::copy(file.path(), copy.path().join(file.file_name())).unwrap();
    }
    alpaca.with(|s| s.splits.push(("NVDA".into(), "2026-03-09".into())));
    let mut c = config(Mode::Open);
    c.alpaca = alpaca.alpaca_urls();
    let next = Server::start_with(c, |data| {
        for file in std::fs::read_dir(copy.path()).unwrap() {
            let file = file.unwrap();
            std::fs::copy(file.path(), data.join(file.file_name())).unwrap();
        }
    })
    .await;
    assert_eq!(next.candles(query).await.0, before);
}

#[tokio::test]
async fn forex_days_end_at_five_in_new_york() {
    let oanda = Market::oanda().await;
    morning();
    let mut c = config(Mode::Open);
    c.oanda = oanda.oanda_urls();
    let server = Server::start(c).await;
    let put = async |token: &str| {
        let body = json!({"fields": {"token": token}});
        server.call("PUT", "/api/keys/oanda", Some(body)).await.1
    };
    assert_eq!(put("wrong").await["ok"], false);
    let report = put(TOKEN).await;
    assert_eq!(
        report["message"],
        "Connected to OANDA. 6 instruments are available."
    );
    let mut hits = Value::Null;
    for _ in 0..100 {
        hits = server.get("/api/symbols?q=gold").await.1;
        if hits[0]["id"] == "oanda:XAU_USD" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(hits[0]["kind"], "commodity", "{hits}");

    let labels =
        |bars: &[Value]| -> Vec<i64> { bars.iter().map(|b| b[0].as_i64().unwrap()).collect() };
    let (bars, _) = server.candles("symbol=oanda:EUR_USD&tf=4h&limit=40").await;
    assert_eq!(bars.last().unwrap()[0], t("2026-03-11T13:00:00Z"));
    // The weekend has no bars, and the clocks changed during it.
    let labels4 = labels(&bars);
    let friday = labels4
        .iter()
        .position(|l| *l == t("2026-03-06T18:00:00Z"))
        .unwrap();
    assert_eq!(labels4[friday + 1], t("2026-03-08T21:00:00Z"));
    let (days, _) = server.candles("symbol=oanda:EUR_USD&tf=1D&limit=8").await;
    let dates = ["02", "03", "04", "05", "06", "09", "10", "11"]
        .map(|d| t(&format!("2026-03-{d}T00:00:00Z")));
    assert_eq!(labels(&days), dates);
    let page = server
        .get("/api/candles?symbol=oanda:EUR_USD&tf=1W&limit=60")
        .await
        .1;
    assert_eq!(page["bars"].as_array().unwrap().len(), 60);
    assert!(page.get("partial_from").is_none(), "ticks are all there is");

    let mut browser = server.browser().await;
    browser.sub("oanda:EUR_USD", "1h").await;
    browser
        .send(json!({"op": "quotes", "symbols": ["oanda:XAU_USD"]}))
        .await;
    oanda.until("the stream", |s| s.subscribed.len() == 2).await;
    bar(&mut browser, "oanda:EUR_USD", |_| true).await;
    oanda.forex_price("EUR_USD", clock::now_ms(), 1.5);
    let live = bar(&mut browser, "oanda:EUR_USD", |m| {
        m["bar"][2].as_f64().unwrap() > 1.49
    })
    .await;
    assert_eq!(live["bar"][0], t("2026-03-11T14:00:00Z"));
    assert!(live.get("partial").is_none());
    oanda.forex_price("XAU_USD", clock::now_ms(), 4000.0);
    let quote = browser
        .until("the quote", |m| {
            m["type"] == "quote" && m["last"].as_f64().unwrap() > 3999.0
        })
        .await;
    let close = price("XAU_USD", t("2026-03-10T21:00:00Z"));
    assert!((quote["open24h"].as_f64().unwrap() - close).abs() < 0.01);
    // A symbol that the watchlist already streams gets a chart.
    browser.sub("oanda:XAU_USD", "1h").await;
    bar(&mut browser, "oanda:XAU_USD", |_| true).await;
}

#[tokio::test]
async fn the_page_learns_when_markets_open_and_can_search_one_of_them() {
    let alpaca = Market::alpaca().await;
    let server = with_keys(&alpaca).await;
    let (_, hours) = server.get("/api/hours").await;
    let day = |market: &str, date: &str| {
        let label = t(&format!("{date}T00:00:00Z"));
        let list = hours[market].as_array().unwrap();
        list.iter().find(|s| s[0] == label).cloned()
    };
    let open = |from: &str, to: &str| {
        let label = to[..10].to_owned() + "T00:00:00Z";
        Some(json!([t(&label), t(from), t(to)]))
    };
    assert_eq!(
        day("us_stocks", "2026-03-11"),
        open("2026-03-11T13:30:00Z", "2026-03-11T20:00:00Z")
    );
    assert_eq!(
        day("us_extended", "2026-03-11").unwrap()[1],
        t("2026-03-11T08:00:00Z")
    );
    assert_eq!(
        day("forex", "2026-03-12"),
        open("2026-03-11T21:00:00Z", "2026-03-12T21:00:00Z")
    );
    for market in ["us_stocks", "us_extended", "forex"] {
        assert_eq!(day(market, "2026-03-14"), None, "{market} on a Saturday");
    }

    let (_, stocks) = server.get("/api/symbols?q=&market=us_stocks").await;
    let stocks = stocks.as_array().unwrap().clone();
    assert!(!stocks.is_empty());
    assert!(stocks.iter().all(|s| s["provider"] == "alpaca"));
    let (_, crypto) = server.get("/api/symbols?q=apple&market=always").await;
    assert_eq!(crypto, json!([]));
}
