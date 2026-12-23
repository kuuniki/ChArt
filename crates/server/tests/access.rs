mod common;

use common::{Browser, Server, config};
use reqwest::{Client, StatusCode, header};
use serde_json::{Value, json};
use wickit_server::auth::Mode;

const LOGIN: &str = "tailscale-user-login";

#[tokio::test]
async fn only_the_first_login_gets_in() {
    let server = Server::start(config(Mode::Tailscale)).await;
    let http = Client::new();
    let get = |path: &str, login: Option<&'static str>| {
        let mut request = http.get(server.url(path));
        if let Some(login) = login {
            request = request.header(LOGIN, login);
        }
        async { request.send().await.unwrap().status() }
    };
    assert_eq!(get("/healthz", None).await, StatusCode::OK);
    assert_eq!(get("/api/me", None).await, StatusCode::UNAUTHORIZED);
    assert_eq!(get("/", None).await, StatusCode::UNAUTHORIZED);
    assert_eq!(get("/api/me", Some("me@example.com")).await, StatusCode::OK);
    assert_eq!(
        get("/api/me", Some("you@example.com")).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get("/", Some("you@example.com")).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(get("/", Some("me@example.com")).await, StatusCode::OK);

    let same = format!("http://{}", server.addr);
    let me: &[(&'static str, &str)] = &[(LOGIN, "me@example.com")];
    assert!(Browser::open(server.addr, &same, me).await.is_ok());
    assert!(
        Browser::open(server.addr, "https://evil.example", me)
            .await
            .is_err()
    );
    assert!(Browser::open(server.addr, "", me).await.is_err());
    assert!(Browser::open(server.addr, &same, &[]).await.is_err());
    assert!(
        Browser::open(server.addr, &same, &[(LOGIN, "you@example.com")])
            .await
            .is_err()
    );
}

#[tokio::test]
async fn a_foreign_page_cannot_claim_ownership() {
    let server = Server::start(config(Mode::Tailscale)).await;
    let http = Client::new();
    let status = http
        .put(server.url("/api/state/prefs"))
        .header(LOGIN, "first@example.com")
        .header(header::ORIGIN, "https://evil.example")
        .body(r#"{"rev":0,"value":1}"#)
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, StatusCode::FORBIDDEN);
    let mine = http
        .get(server.url("/api/me"))
        .header(LOGIN, "me@example.com");
    assert_eq!(mine.send().await.unwrap().status(), StatusCode::OK);
}

#[tokio::test]
async fn state_syncs_and_conflicts() {
    let server = Server::start(config(Mode::Open)).await;
    let mut browser = server.browser().await;
    let http = Client::new();
    let origin = format!("http://{}", server.addr);
    let put = |key: &str, body: String, origin: &str| {
        let request = http
            .put(server.url(&format!("/api/state/{key}")))
            .header(header::ORIGIN, origin)
            .body(body);
        async {
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            (status, response.json::<Value>().await.unwrap())
        }
    };
    let value = json!({"layout": "2x2", "n": 1});
    let body = json!({"rev": 0, "value": value}).to_string();
    assert_eq!(
        put("workspace", body.clone(), "https://evil.example")
            .await
            .0,
        403
    );
    assert_eq!(
        put("workspace", body.clone(), &origin).await,
        (200, json!({"rev": 1}))
    );
    let note = browser.until("the save", |m| m["type"] == "state").await;
    assert_eq!(note, json!({"type": "state", "key": "workspace", "rev": 1}));
    assert_eq!(
        put("workspace", body, &origin).await,
        (409, json!({"rev": 1, "value": value}))
    );
    assert_eq!(
        server.get("/api/state/workspace").await,
        (200, json!({"rev": 1, "value": value}))
    );
    assert_eq!(put("secrets", "{}".into(), &origin).await.0, 404);
    assert_eq!(put("prefs", "nonsense".into(), &origin).await.0, 400);
    let sized = |n: usize| json!({"rev": 0, "value": "x".repeat(n)}).to_string();
    assert_eq!(put("prefs", sized(256 * 1024), &origin).await.0, 413);
    assert_eq!(put("prefs", sized(600 * 1024), &origin).await.0, 413);
    assert_eq!(put("prefs", sized(256 * 1024 - 2), &origin).await.0, 200);

    // Every symbol has a document for its drawings, and only symbols that can exist.
    let source = server.get("/api/providers").await.1[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let body = json!({"rev": 0, "value": {"drawings": []}}).to_string();
    let draw = format!("draw%3A{source}%3ABTC%2FUSD");
    assert_eq!(put(&draw, body.clone(), &origin).await.0, 200);
    let note = browser
        .until("the drawings", |m| {
            m["key"] != "prefs" && m["type"] == "state"
        })
        .await;
    assert_eq!(note["key"], format!("draw:{source}:BTC/USD"));
    for bad in [
        "draw%3A",
        "draw%3Anobody%3ABTC-USD",
        &format!("draw%3A{source}"),
        &format!("draw%3A{source}%3A..%2F..%2Fx%20y"),
    ] {
        assert_eq!(put(bad, body.clone(), &origin).await.0, 404, "{bad}");
    }
}

#[tokio::test]
async fn files_are_cached_by_kind_and_guarded() {
    let server = Server::start(config(Mode::Open)).await;
    let http = Client::builder().gzip(false).build().unwrap();
    let get = |path: &str| {
        let request = http
            .get(server.url(path))
            .header(header::ACCEPT_ENCODING, "gzip");
        async { request.send().await.unwrap() }
    };
    let of = |r: &reqwest::Response, name: &str| {
        r.headers()
            .get(name)
            .map_or(String::new(), |v| v.to_str().unwrap().to_owned())
    };
    for path in ["/", "/index.html", "/sw.js", "/some/page"] {
        let r = get(path).await;
        assert_eq!(
            (r.status().as_u16(), of(&r, "cache-control")),
            (200, "no-cache".into()),
            "{path}"
        );
    }
    assert!(
        get("/some/page")
            .await
            .text()
            .await
            .unwrap()
            .contains("page")
    );
    let r = get("/assets/app-abc123.js").await;
    assert!(of(&r, "cache-control").contains("immutable"));
    assert_eq!(of(&r, "content-encoding"), "gzip");
    let r = get("/assets/gone-000.js").await;
    assert_eq!(r.status().as_u16(), 404);
    assert!(!of(&r, "cache-control").contains("immutable"));
    assert_eq!(
        get("/../data/wickit.db").await.text().await.unwrap(),
        "<!doctype html>page"
    );
    assert_eq!(
        get("/%2e%2e/data/wickit.db").await.text().await.unwrap(),
        "<!doctype html>page"
    );
    let r = get("/api/me").await;
    assert_eq!(of(&r, "cache-control"), "no-store");
    let csp = of(&r, "content-security-policy");
    assert!(csp.contains("frame-ancestors 'none'") && csp.contains("'wasm-unsafe-eval'"));
    assert_eq!(of(&r, "x-content-type-options"), "nosniff");
    assert_eq!(get("/api/nope").await.status().as_u16(), 404);
}

#[tokio::test]
async fn the_socket_explains_bad_requests_and_closes_on_shutdown() {
    let mut c = config(Mode::Open);
    c.demo = true;
    let server = Server::start(c).await;
    let mut browser = server.browser().await;
    browser.send(json!({"op": "ping"})).await;
    browser.until("pong", |m| m["type"] == "pong").await;
    for bad in [
        json!({"op": "dance"}),
        json!({"op": "sub", "symbol": "demo:BTC-USD", "tf": "3m"}),
        json!({"op": "sub", "symbol": "demo:NOPE", "tf": "1m"}),
        json!({"op": "quotes", "symbols": vec!["demo:BTC-USD"; 201]}),
    ] {
        browser.send(bad).await;
        browser
            .until("an explanation", |m| m["type"] == "error")
            .await;
    }
    for i in 0..65 {
        let symbol = ["BTC", "ETH", "SOL", "XRP", "ADA", "DOGE", "AVAX", "LINK"][i / 9];
        let tf = ["1m", "5m", "15m", "30m", "1h", "2h", "4h", "1D", "1W"][i % 9];
        browser.sub(&format!("demo:{symbol}-USD"), tf).await;
    }
    let error = browser.until("the limit", |m| m["type"] == "error").await;
    assert_eq!(
        error["message"],
        "At most 64 live charts fit in one window."
    );
    server.shut_down().await;
    while browser.next().await.is_some() {}
}
