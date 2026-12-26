//! Alerts from the request to the notification, with a fake exchange and a fake push service.

mod common;

use std::{path::Path, sync::Arc, time::Duration};

use common::{Browser, Fake, FakePush, Server, config};
use serde_json::{Value, json};
use wickit_core::date;
use wickit_server::{
    auth::Mode,
    clock,
    config::{Config, PushVia},
};

const SYMBOL: &str = "coinbase:BTC-USD";
/// Far from the prices that the fake exchange has in its history (1000 to 2000).
const LOW: f64 = 40_000.0;
const HIGH: f64 = 60_000.0;

fn setup(fake: &Fake) -> (Config, Arc<FakePush>) {
    let push = Arc::new(FakePush::default());
    let mut c = config(Mode::Open);
    c.coinbase_rest = format!("http://{}", fake.addr);
    c.coinbase_ws = format!("ws://{}", fake.addr);
    c.push = PushVia(Some(push.clone()));
    (c, push)
}

/// A trade that happens now.
fn trade(fake: &Fake, id: u64, price: f64) {
    fake.send(
        json!({"type": "match", "trade_id": id, "product_id": "BTC-USD", "side": "buy",
        "size": "2", "price": price.to_string(), "sequence": id, "time": date::iso(clock::now())}),
    );
}

fn crossing(id: &str, right: Value) -> Value {
    json!({"id": id, "ticker": "BTC/USD", "symbol": SYMBOL, "tf": "1h", "check": "intrabar",
        "repeat": {"type": "once"},
        "condition": {"type": "cross", "direction": "up", "left": {"type": "price"}, "right": right}})
}

async fn watched(fake: &Fake) {
    fake.until("a subscription", |s| {
        s.received.iter().any(|r| r["type"] == "subscribe")
    })
    .await;
    // The first load of bars.
    fake.until("a request for bars", |s| {
        s.requests.iter().any(|r| r.starts_with("BTC-USD 3600"))
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
}

async fn fired(browser: &mut Browser) -> Value {
    browser
        .until("a fired alert", |m| m["type"] == "fired")
        .await["firing"]
        .clone()
}

/// What a browser hands over, with the keys of the example in RFC 8291.
fn subscription(endpoint: &str) -> Value {
    json!({"endpoint": endpoint, "keys": {
        "p256dh": "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
        "auth": "BTBZMqHH6r4Tts7J_aSIgg"}})
}

async fn add_device(server: &Server) -> String {
    let subscription = subscription("https://web.push.apple.com/made-up");
    let body = json!({"name": "iPhone", "subscription": subscription});
    let (status, device) = server.call("POST", "/api/push/devices", Some(body)).await;
    assert_eq!(status, 200, "{device}");
    device["id"].as_str().unwrap().to_owned()
}

async fn put(server: &Server, alert: Value) {
    let path = format!("/api/alerts/{}", alert["id"].as_str().unwrap());
    let (status, body) = server.call("PUT", &path, Some(alert)).await;
    assert_eq!(status, 204, "{body}");
}

async fn list(server: &Server) -> Value {
    server.get("/api/alerts").await.1
}

fn copy(from: &Path, to: &Path) {
    for file in std::fs::read_dir(from).unwrap() {
        let file = file.unwrap();
        if file.path().is_file() {
            std::fs::copy(file.path(), to.join(file.file_name())).unwrap();
        }
    }
}

async fn until_sent(push: &FakePush, n: usize) {
    for _ in 0..100 {
        if push.sent.lock().unwrap().len() >= n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("only {} notifications", push.sent.lock().unwrap().len());
}

#[tokio::test]
async fn a_price_alert_reaches_the_page_and_the_phone() {
    let fake = Fake::coinbase().await;
    let (config, push) = setup(&fake);
    let server = Server::start(config).await;
    let device = add_device(&server).await;
    let mut browser = server.browser().await;
    put(
        &server,
        crossing("a", json!({"type": "level", "value": 50_000})),
    )
    .await;
    // Nobody looks at a chart: only the alert asks for prices.
    watched(&fake).await;
    trade(&fake, 1, LOW);
    trade(&fake, 2, HIGH);
    let firing = fired(&mut browser).await;
    assert_eq!(firing["title"], "BTC/USD 1h");
    assert_eq!(
        firing["body"],
        "Price crossed above 50,000.00, now 60,000.00"
    );
    until_sent(&push, 1).await;
    assert_eq!(
        push.sent.lock().unwrap()[0],
        "https://web.push.apple.com/made-up"
    );
    let all = list(&server).await;
    assert_eq!(all["alerts"][0]["status"], "triggered", "{all}");
    assert_eq!(all["alerts"][0]["firedCount"], 1);
    assert_eq!(all["log"][0]["alertId"], "a");

    // Done means done, until it is switched on again.
    trade(&fake, 3, LOW);
    trade(&fake, 4, HIGH);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let (status, _) = server.call("POST", "/api/alerts/a/on", None).await;
    assert_eq!(status, 204);
    assert_eq!(list(&server).await["alerts"][0]["status"], "active");
    watched(&fake).await;
    trade(&fake, 5, LOW);
    trade(&fake, 6, HIGH);
    fired(&mut browser).await;
    until_sent(&push, 2).await;
    assert_eq!(list(&server).await["log"].as_array().unwrap().len(), 2);

    // The device list keeps the address of the device to itself.
    let (_, shown) = server.get("/api/push").await;
    assert_eq!(shown["devices"][0]["name"], "iPhone");
    assert!(shown["devices"][0]["sent"].is_i64(), "{shown}");
    assert!(!shown.to_string().contains("made-up"));

    // A device that the push service no longer knows is forgotten.
    *push.answer.lock().unwrap() = 410;
    let test = format!("/api/push/devices/{device}/test");
    assert_eq!(server.call("POST", &test, None).await.0, 404);
    assert_eq!(server.get("/api/push").await.1["devices"], json!([]));

    assert_eq!(server.call("DELETE", "/api/alerts/log", None).await.0, 204);
    assert_eq!(server.call("DELETE", "/api/alerts/a", None).await.0, 204);
    assert_eq!(list(&server).await, json!({"alerts": [], "log": []}));
    server.shut_down().await;
}

#[tokio::test]
async fn an_indicator_alert_uses_the_history() {
    let fake = Fake::coinbase().await;
    let (config, _) = setup(&fake);
    let server = Server::start(config).await;
    let mut browser = server.browser().await;
    let average = json!({"type": "indicator", "id": "sma", "params": {"length": 20},
        "output": "ma", "label": "SMA 20"});
    put(&server, crossing("a", average)).await;
    watched(&fake).await;
    // The average of the history is between 1000 and 2000 and barely moves with one bar.
    trade(&fake, 1, 500.0);
    trade(&fake, 2, 5000.0);
    let firing = fired(&mut browser).await;
    let average = firing["right"].as_f64().unwrap();
    assert!((1000.0..2300.0).contains(&average), "{average}");
    server.shut_down().await;
}

#[tokio::test]
async fn alerts_survive_a_restart() {
    let fake = Fake::coinbase().await;
    let (config, push) = setup(&fake);
    let server = Server::start(config.clone()).await;
    add_device(&server).await;
    let key = server.get("/api/push").await.1["publicKey"].clone();
    put(
        &server,
        crossing("a", json!({"type": "level", "value": 50_000})),
    )
    .await;
    put(
        &server,
        crossing("off", json!({"type": "level", "value": 50_000})),
    )
    .await;
    assert_eq!(
        server.call("POST", "/api/alerts/off/off", None).await.0,
        204
    );
    watched(&fake).await;
    let kept = tempfile::tempdir().unwrap();
    server
        .shut_down_keeping(|data| copy(data, kept.path()))
        .await;

    fake.with(|s| {
        s.received.clear();
        s.requests.clear();
    });
    let server = Server::start_with(config, |data| copy(kept.path(), data)).await;
    // The same key, or every device would have to sign up again.
    assert_eq!(server.get("/api/push").await.1["publicKey"], key);
    let mut browser = server.browser().await;
    watched(&fake).await;
    trade(&fake, 1, LOW);
    trade(&fake, 2, HIGH);
    assert_eq!(fired(&mut browser).await["alertId"], "a");
    until_sent(&push, 1).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(push.sent.lock().unwrap().len(), 1);
    server.shut_down().await;
}

#[tokio::test]
async fn an_alert_follows_its_line() {
    let fake = Fake::coinbase().await;
    let (config, _) = setup(&fake);
    let server = Server::start(config).await;
    let mut browser = server.browser().await;
    let draw = async |rev: i64, price: Option<f64>| {
        let lines: Vec<Value> = price
            .map(|p| {
                json!({"id": "l1", "kind": "hline", "style": {},
                    "points": [{"time": clock::now() - 86_400, "price": p}]})
            })
            .into_iter()
            .collect();
        let body = json!({"rev": rev, "value": {"drawings": lines}});
        let path = format!("/api/state/draw:{SYMBOL}");
        let (status, body) = server.call("PUT", &path, Some(body)).await;
        assert_eq!(status, 200, "{body}");
        body["rev"].as_i64().unwrap()
    };
    let rev = draw(0, Some(70_000.0)).await;
    let line = json!({"type": "drawing", "id": "l1", "label": "Resistance"});
    put(&server, crossing("a", line)).await;
    watched(&fake).await;
    trade(&fake, 1, LOW);
    trade(&fake, 2, HIGH);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(list(&server).await["alerts"][0]["firedCount"], 0);

    // The line comes down past the price. That is no crossing; the next one is.
    let rev = draw(rev, Some(50_000.0)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    trade(&fake, 3, HIGH + 1.0);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(list(&server).await["alerts"][0]["firedCount"], 0);
    trade(&fake, 4, LOW);
    trade(&fake, 5, HIGH);
    assert_eq!(
        fired(&mut browser).await["body"],
        "Price crossed above Resistance, now 60,000.00"
    );

    server.call("POST", "/api/alerts/a/on", None).await;
    draw(rev, None).await;
    let all = list(&server).await;
    assert_eq!(
        all["alerts"][0]["problem"], "The line was deleted.",
        "{all}"
    );
    server.shut_down().await;
}

#[tokio::test]
async fn what_cannot_work_is_refused() {
    let fake = Fake::coinbase().await;
    let (config, _) = setup(&fake);
    let server = Server::start(config).await;
    let level = json!({"type": "level", "value": 50_000});
    let with = |change: &[(&str, Value)]| {
        let mut alert = crossing("a", level.clone());
        for (k, v) in change {
            alert[k] = v.clone();
        }
        alert
    };
    let unknown = json!({"type": "cross", "direction": "up", "left": {"type": "price"},
        "right": {"type": "indicator", "id": "sma", "params": {}, "output": "nope", "label": "x"}});
    for (bad, words) in [
        (with(&[("id", json!("b"))]), "another id"),
        (with(&[("symbol", json!("coinbase:NO-USD"))]), "no symbol"),
        (with(&[("tf", json!("7h"))]), "timeframe"),
        (with(&[("condition", unknown)]), "no such line"),
    ] {
        let (status, body) = server.call("PUT", "/api/alerts/a", Some(bad)).await;
        assert_eq!(status, 400, "{body}");
        assert!(body.to_string().contains(words), "{words}: {body}");
    }
    assert_eq!(list(&server).await["alerts"], json!([]));
    assert_eq!(server.call("POST", "/api/alerts/a/on", None).await.0, 404);
    server.shut_down().await;
}

#[tokio::test]
async fn a_device_keeps_its_place_when_its_address_changes() {
    let fake = Fake::coinbase().await;
    let (config, _) = setup(&fake);
    let server = Server::start(config).await;
    let first = add_device(&server).await;
    let moved = json!({"subscription": subscription("https://web.push.apple.com/moved"),
        "old": "https://web.push.apple.com/made-up"});
    let (status, second) = server.call("POST", "/api/push/devices", Some(moved)).await;
    assert_eq!(status, 200, "{second}");
    let devices = server.get("/api/push").await.1["devices"].clone();
    assert_eq!(devices.as_array().unwrap().len(), 1, "{devices}");
    assert_eq!(devices[0]["id"], second["id"]);
    assert_ne!(devices[0]["id"], first.as_str());
    assert_eq!(devices[0]["name"], "iPhone");
    server.shut_down().await;
}

const HIGH_UP: &str = "//@version=5\nindicator('High up')\nplot(ta.sma(close, 3), 'Mean')\nalertcondition(close > 50000, 'High', '{{ticker}} is high: {{close}}')\n";

async fn save_script(server: &Server, source: &str, id: Option<&str>) -> String {
    let body = json!({"source": source, "id": id});
    let (status, body) = server.call("POST", "/api/scripts", Some(body)).await;
    assert_eq!(status, 200, "{body}");
    body["script"]["id"].as_str().unwrap().to_owned()
}

fn on_signal(id: &str, script: &str, output: &str) -> Value {
    json!({"id": id, "ticker": "BTC/USD", "symbol": SYMBOL, "tf": "1h", "check": "intrabar",
        "repeat": {"type": "once"},
        "condition": {"type": "compare", "op": "appears",
            "left": {"type": "indicator", "id": script, "output": output, "label": "High up: High"},
            "right": {"type": "level", "value": 0}}})
}

#[tokio::test]
async fn an_alert_on_a_script_follows_its_code() {
    let fake = Fake::coinbase().await;
    let (config, _) = setup(&fake);
    let server = Server::start(config).await;
    let mut browser = server.browser().await;
    let script = save_script(&server, HIGH_UP, None).await;

    let path = "/api/alerts/x";
    let line = on_signal("x", &script, "p0");
    let (status, why) = server.call("PUT", path, Some(line)).await;
    assert_eq!(
        (status, &why["error"]),
        (400, &json!("High up has no such signal.")),
        "{why}"
    );
    let unknown = on_signal("x", "script:nothing", "a0");
    let (status, why) = server.call("PUT", path, Some(unknown)).await;
    assert_eq!(
        (status, &why["error"]),
        (400, &json!("This indicator was removed.")),
        "{why}"
    );

    put(&server, on_signal("a", &script, "a0")).await;
    watched(&fake).await;
    trade(&fake, 1, LOW);
    trade(&fake, 2, HIGH);
    assert_eq!(fired(&mut browser).await["body"], "BTC/USD is high: 60000");

    // Another signal before it: the alert stays with the one of the same name.
    let more = HIGH_UP.replace(
        "alertcondition",
        "alertcondition(false, 'Never')\nalertcondition",
    );
    save_script(&server, &more, Some(&script)).await;
    let output = |all: &Value| all["alerts"][0]["condition"]["left"]["output"].clone();
    assert_eq!(output(&list(&server).await), "a1");
    server.call("POST", "/api/alerts/a/on", None).await;
    watched(&fake).await;
    trade(&fake, 3, LOW);
    trade(&fake, 4, HIGH);
    assert_eq!(fired(&mut browser).await["body"], "BTC/USD is high: 60000");

    // Without the script the alert says so, and works again when it is back. The script goes before the
    // alert is switched on: the price is still high, and a late trade would fire it and leave nothing to say.
    let script_path = format!("/api/scripts/{script}");
    server.call("DELETE", &script_path, None).await;
    server.call("POST", "/api/alerts/a/on", None).await;
    // It says so once its series is watched again, which takes a moment.
    let mut all = list(&server).await;
    for _ in 0..100 {
        if !all["alerts"][0]["problem"].is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        all = list(&server).await;
    }
    assert_eq!(
        all["alerts"][0]["problem"], "This indicator was removed.",
        "{all}"
    );
    let (status, _) = server
        .call("POST", &format!("{script_path}/restore"), None)
        .await;
    assert_eq!(status, 204);
    let all = list(&server).await;
    assert!(all["alerts"][0]["problem"].is_null(), "{all}");
    watched(&fake).await;
    trade(&fake, 5, LOW);
    trade(&fake, 6, HIGH);
    assert_eq!(fired(&mut browser).await["body"], "BTC/USD is high: 60000");
    server.shut_down().await;
}
