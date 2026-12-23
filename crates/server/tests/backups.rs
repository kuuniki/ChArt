//! Copies of what someone made, and putting them back.

mod common;

use common::{Server, config};
use reqwest::{Client, header};
use serde_json::{Value, json};
use wickit_server::auth::Mode;

async fn call(server: &Server, method: &str, path: &str, body: Value) -> (u16, Value) {
    let origin = format!("http://{}", server.addr);
    let mut request = Client::new()
        .request(method.parse().unwrap(), server.url(path))
        .header(header::ORIGIN, origin);
    if !body.is_null() {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    let text = response.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn ok(server: &Server, method: &str, path: &str, body: Value) -> Value {
    let (status, answer) = call(server, method, path, body).await;
    assert!((200..300).contains(&status), "{path}: {status} {answer}");
    answer
}

fn alert(id: &str, price: f64) -> Value {
    json!({"id": id, "ticker": "BTC/USD", "symbol": "demo:BTC-USD", "tf": "1h",
        "check": "intrabar", "repeat": {"type": "once"},
        "condition": {"type": "cross", "direction": "up", "left": {"type": "price"},
            "right": {"type": "level", "value": price}}})
}

/// Documents, alerts with their switch, and scripts, without what changes by itself.
async fn everything(server: &Server) -> Value {
    let mut copy = ok(server, "GET", "/api/backups/now", Value::Null).await;
    copy["made"] = 0.into();
    copy
}

#[tokio::test]
async fn everything_comes_back_as_it_was() {
    let mut c = config(Mode::Open);
    c.demo = true;
    let server = Server::start(c).await;
    let s = &server;
    let put = |key: &'static str, rev: i64, value: Value| async move {
        let path = format!("/api/state/{key}");
        ok(s, "PUT", &path, json!({"rev": rev, "value": value})).await
    };
    put("workspace", 0, json!({"layouts": ["one"]})).await;
    put("draw:demo:BTC-USD", 0, json!({"drawings": [1]})).await;
    ok(s, "PUT", "/api/alerts/on", alert("on", 1e9)).await;
    ok(s, "PUT", "/api/alerts/off", alert("off", 2e9)).await;
    ok(s, "POST", "/api/alerts/off/off", Value::Null).await;
    let source = "//@version=6\nindicator('Mine')\nplot(close)\n";
    ok(s, "POST", "/api/scripts", json!({"source": source})).await;
    let before = everything(s).await;
    assert_eq!(before["alerts"].as_array().unwrap().len(), 2);
    assert_eq!(before["scripts"][0]["name"], "Mine");

    // Things go wrong.
    put("workspace", 1, json!({"layouts": []})).await;
    put("draw:demo:ETH-USD", 0, json!({"drawings": [2]})).await;
    ok(s, "DELETE", "/api/alerts/on", Value::Null).await;
    ok(s, "PUT", "/api/alerts/off", alert("off", 3e9)).await;
    ok(s, "PUT", "/api/alerts/new", alert("new", 4e9)).await;
    let script = before["scripts"][0]["id"].as_str().unwrap();
    ok(s, "DELETE", &format!("/api/scripts/{script}"), Value::Null).await;
    let wrong = everything(s).await;

    let done = ok(s, "POST", "/api/backups/restore", before.clone()).await;
    assert_eq!(done, json!({"problems": []}));
    assert_eq!(everything(s).await, before);
    // Other devices have to see a new revision, also of what is gone.
    let gone = ok(s, "GET", "/api/state/draw:demo:ETH-USD", Value::Null).await;
    assert_eq!(gone, json!({"rev": 2, "value": {}}));

    // What was there before is kept, so this can be undone.
    let kept = ok(s, "GET", "/api/backups", Value::Null).await;
    let made = kept["backups"][0]["made"].as_i64().unwrap();
    assert_eq!(kept["backups"].as_array().unwrap().len(), 1);
    let mut copy = ok(s, "GET", &format!("/api/backups/{made}"), Value::Null).await;
    assert_eq!(copy["made"], made);
    copy["made"] = 0.into();
    assert_eq!(copy, wrong);
    let undo = format!("/api/backups/{made}/restore");
    ok(s, "POST", &undo, Value::Null).await;
    assert_eq!(everything(s).await, wrong);
}

#[tokio::test]
async fn a_wrong_file_changes_nothing() {
    let mut c = config(Mode::Open);
    c.demo = true;
    let server = Server::start(c).await;
    let s = &server;
    let (status, why) = call(s, "POST", "/api/backups/restore", json!({"hello": 1})).await;
    assert_eq!(status, 400);
    assert!(why["error"].as_str().unwrap().contains("not a file"));
    assert_eq!(
        call(s, "POST", "/api/backups/5/restore", Value::Null)
            .await
            .0,
        404
    );
    // Only documents that Wickit has, and an alert it cannot follow is named.
    let file = json!({"wickit": 1, "name": "", "made": 1, "scripts": [],
        "state": {"prefs": {"a": 1}, "other": {"b": 1}, "draw:nowhere:X": {}},
        "alerts": [{"on": true, "alert": {"id": "x", "ticker": "GONE", "symbol": "nowhere:GONE",
            "tf": "1h", "check": "intrabar", "repeat": {"type": "once"}, "condition": alert("", 1.0)["condition"]}}]});
    let done = ok(s, "POST", "/api/backups/restore", file).await;
    let problems = done["problems"].as_array().unwrap();
    assert!(problems[0].as_str().unwrap().starts_with("Alert on GONE: "));
    let now = everything(s).await;
    assert_eq!(now["state"], json!({"prefs": {"a": 1}}));
}
