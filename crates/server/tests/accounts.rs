mod common;

use std::{sync::Arc, time::Duration};

use common::{Browser, FakePush, Server, config};
use reqwest::{Client, StatusCode, header};
use serde_json::{Value, json};
use wickit_server::{
    accounts::webauthn::{
        decode, encode,
        fake::{Passkey, client_data},
    },
    auth::Mode,
    config::PushVia,
};

/// Someone at a browser that keeps its cookie.
struct Person<'a> {
    server: &'a Server,
    login: Option<&'static str>,
    cookie: String,
}

const PAGE: &str = "https://wick.example.ts.net:8446";
const HOST: &str = "wick.example.ts.net";

impl<'a> Person<'a> {
    const fn new(server: &'a Server, login: Option<&'static str>) -> Self {
        Self {
            server,
            login,
            cookie: String::new(),
        }
    }

    async fn call(&mut self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let mut request = Client::new()
            .request(method.parse().unwrap(), self.server.url(path))
            .header(header::ORIGIN, PAGE)
            .header("x-forwarded-host", "wick.example.ts.net:8446")
            .header(header::COOKIE, &self.cookie)
            .header(
                header::USER_AGENT,
                "Mozilla/5.0 (X11; Linux x86_64; rv:150.0) Gecko/20100101 Firefox/150.0",
            );
        if let Some(login) = self.login {
            request = request.header("tailscale-user-login", login);
        }
        if !body.is_null() {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        if let Some(set) = response.headers().get(header::SET_COOKIE) {
            let set = set.to_str().unwrap();
            for part in ["Path=/", "Secure", "HttpOnly", "SameSite=Strict"] {
                assert!(set.contains(part), "{set}");
            }
            set.split(';').next().unwrap().clone_into(&mut self.cookie);
        }
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn get(&mut self, path: &str) -> (u16, Value) {
        self.call("GET", path, Value::Null).await
    }

    async fn post(&mut self, path: &str, body: Value) -> (u16, Value) {
        self.call("POST", path, body).await
    }

    async fn ok(&mut self, method: &str, path: &str, body: Value) -> Value {
        let (status, answer) = self.call(method, path, body).await;
        assert!((200..300).contains(&status), "{path}: {status} {answer}");
        answer
    }

    async fn make_passkey(&mut self, key: &Passkey) -> (u16, Value) {
        let ask = self
            .ok("POST", "/api/account/passkeys/start", Value::Null)
            .await;
        assert_eq!(ask["rp"]["id"], HOST);
        assert_eq!(ask["authenticatorSelection"]["residentKey"], "required");
        let data = client_data("webauthn.create", ask["challenge"].as_str().unwrap(), PAGE);
        let body =
            json!({"clientData": encode(&data), "attestation": encode(&key.attestation(HOST))});
        self.post("/api/account/passkeys", body).await
    }

    async fn sign_in(&mut self, key: &Passkey) -> (u16, Value) {
        let ask = self
            .ok("POST", "/api/signin/passkey/start", Value::Null)
            .await;
        self.answer(key, ask["challenge"].as_str().unwrap()).await
    }

    async fn answer(&mut self, key: &Passkey, challenge: &str) -> (u16, Value) {
        let data = client_data("webauthn.get", challenge, PAGE);
        let (auth, signature) = key.sign(&data, HOST);
        let body = json!({"id": encode(&key.id), "clientData": encode(&data),
            "data": encode(&auth), "signature": encode(&signature)});
        self.post("/api/signin/passkey", body).await
    }

    async fn socket(&self) -> Result<Browser, String> {
        let origin = format!("http://{}", self.server.addr);
        let cookie: &str = &self.cookie;
        Browser::open(self.server.addr, &origin, &[("cookie", cookie)]).await
    }
}

const ME: Option<&str> = Some("me@example.com");

async fn owner(server: &Server) -> Person<'_> {
    let mut me = Person::new(server, ME);
    me.ok("POST", "/api/signin/tailscale", Value::Null).await;
    me
}

#[tokio::test]
async fn the_first_login_becomes_the_owner() {
    let server = Server::start(config(Mode::Tailscale)).await;
    let mut me = Person::new(&server, ME);
    let (status, body) = me.get("/api/me").await;
    assert_eq!((status, &body["fresh"]), (401, &true.into()));
    assert_eq!(body["vouched"], "me@example.com");
    // Looking alone takes nothing.
    let mut nobody = Person::new(&server, None);
    let (status, body) = nobody.get("/api/me").await;
    assert_eq!((status, &body["vouched"]), (401, &Value::Null));
    assert_eq!(
        nobody.post("/api/signin/tailscale", Value::Null).await.0,
        403
    );

    let entered = me.ok("POST", "/api/signin/tailscale", Value::Null).await;
    assert_eq!(entered, json!({"id": 1, "name": "me", "owner": true}));
    assert_eq!(me.get("/api/me").await.1["session"], true);
    assert_eq!(me.get("/api/keys").await.0, 200);

    let mut you = Person::new(&server, Some("you@example.com"));
    let (status, body) = you.get("/api/me").await;
    assert_eq!((status, &body["fresh"]), (401, &false.into()));
    assert_eq!(body["vouched"], Value::Null);
    assert_eq!(you.post("/api/signin/tailscale", Value::Null).await.0, 403);
    for path in [
        "/api/keys",
        "/api/state/prefs",
        "/api/alerts",
        "/api/account",
        "/api/none",
    ] {
        assert_eq!(you.get(path).await.0, 401, "{path}");
    }
    assert!(you.socket().await.is_err());
    assert!(me.socket().await.is_ok());
    // The page itself is needed to sign in.
    let page = reqwest::get(server.url("/")).await.unwrap();
    assert_eq!(page.status(), StatusCode::OK);
}

#[tokio::test]
async fn another_site_can_neither_sign_in_nor_claim() {
    let server = Server::start(config(Mode::Tailscale)).await;
    for path in [
        "/api/signin/tailscale",
        "/api/signin/passkey/start",
        "/api/signin/code",
    ] {
        let request = Client::new()
            .post(server.url(path))
            .header("tailscale-user-login", "me@example.com")
            .header(header::ORIGIN, "https://evil.example")
            .json(&json!({"code": "x"}));
        assert_eq!(
            request.send().await.unwrap().status(),
            StatusCode::FORBIDDEN
        );
    }
    let me = owner(&server).await;
    let with = |origin: &str| {
        let (cookie, origin) = (me.cookie.clone(), origin.to_owned());
        async move {
            Browser::open(server.addr, &origin, &[("cookie", &cookie)])
                .await
                .is_ok()
        }
    };
    assert!(!with("https://evil.example").await);
}

#[tokio::test]
async fn a_passkey_signs_in_without_tailscale() {
    let server = Server::start(config(Mode::Tailscale)).await;
    let mut me = owner(&server).await;
    // Without a passkey, the login at Tailscale has to stay enough.
    let direct = |on: bool| json!({"direct": on});
    assert_eq!(me.call("PUT", "/api/account", direct(false)).await.0, 403);
    let key = Passkey::default();
    let (status, made) = me.make_passkey(&key).await;
    assert_eq!((status, &made["name"]), (200, &"Bitwarden".into()));
    assert_eq!(made["host"], HOST);
    assert!(made.get("key").is_none() && made.get("user").is_none());
    assert_eq!(me.make_passkey(&key).await.0, 403, "the same one again");

    let mut phone = Person::new(&server, None);
    assert_eq!(phone.sign_in(&Passkey::default()).await.0, 403);
    let (status, body) = phone.sign_in(&key).await;
    assert_eq!((status, &body["id"]), (200, &1.into()));
    assert_eq!(phone.get("/api/me").await.1["name"], "me");

    // An answer counts once, and only to a question that was asked.
    let ask = phone.post("/api/signin/passkey/start", Value::Null).await.1;
    let challenge = ask["challenge"].as_str().unwrap();
    assert_eq!(decode(challenge).unwrap().len(), 32);
    assert_eq!(phone.answer(&key, challenge).await.0, 200);
    assert_eq!(phone.answer(&key, challenge).await.0, 403);
    assert_eq!(phone.answer(&key, "bWFkZSB1cA").await.0, 403);
    // A question about a new passkey is not one about signing in.
    let ask = phone
        .post("/api/account/passkeys/start", Value::Null)
        .await
        .1;
    assert_eq!(
        phone
            .answer(&key, ask["challenge"].as_str().unwrap())
            .await
            .0,
        403
    );

    // Now the passkey can be asked for everywhere.
    me.ok("PUT", "/api/account", direct(false)).await;
    let mut other = Person::new(&server, ME);
    assert_eq!(other.get("/api/me").await.1["vouched"], Value::Null);
    assert_eq!(
        other.post("/api/signin/tailscale", Value::Null).await.0,
        403
    );
    let path = format!("/api/account/passkeys/{}", encode(&key.id));
    let (status, body) = me.call("DELETE", &path, Value::Null).await;
    assert_eq!(status, 403, "{body}");
    me.ok("PUT", "/api/account", direct(true)).await;
    me.ok("PUT", &path, json!({"name": " Vault "})).await;
    assert_eq!(
        me.get("/api/account").await.1["passkeys"][0]["name"],
        "Vault"
    );
    me.ok("DELETE", &path, Value::Null).await;
    assert_eq!(phone.sign_in(&key).await.0, 403);
}

#[tokio::test]
async fn devices_are_listed_and_signed_out() {
    let server = Server::start(config(Mode::Tailscale)).await;
    let mut me = owner(&server).await;
    let ask = me.ok("POST", "/api/account/device", Value::Null).await;
    let code = ask["code"]
        .as_str()
        .unwrap()
        .to_lowercase()
        .replace('-', " ");
    let mut phone = Person::new(&server, None);
    phone
        .ok("POST", "/api/signin/code", json!({"code": code}))
        .await;
    let mut late = Person::new(&server, None);
    let (status, _) = late.post("/api/signin/code", json!({"code": code})).await;
    assert_eq!(status, 403, "a code works once");

    let list = me.get("/api/account").await.1["sessions"].clone();
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 2);
    let there = list.iter().find(|s| s["here"] == false).unwrap();
    assert_eq!(
        (&there["way"], &there["name"]),
        (&"device".into(), &"Firefox on Linux".into())
    );

    let mut page = phone.socket().await.unwrap();
    let path = format!("/api/account/sessions/{}", there["id"].as_str().unwrap());
    me.ok("DELETE", &path, Value::Null).await;
    assert_eq!(phone.get("/api/me").await.0, 401);
    while page.next().await.is_some() {}

    let mut again = owner(&server).await;
    me.ok("DELETE", "/api/account/sessions", Value::Null).await;
    assert_eq!(again.get("/api/me").await.0, 401);
    let mut page = me.socket().await.unwrap();
    me.ok("POST", "/api/signout", Value::Null).await;
    assert_eq!(me.cookie, "__Host-wickit=");
    assert_eq!(me.get("/api/me").await.0, 401);
    while page.next().await.is_some() {}
}

#[tokio::test]
async fn a_recovery_code_works_once_and_guessing_stops() {
    let server = Server::start(config(Mode::Tailscale)).await;
    let mut me = owner(&server).await;
    let old = me.ok("POST", "/api/account/recovery", Value::Null).await;
    let new = me.ok("POST", "/api/account/recovery", Value::Null).await;
    assert!(me.get("/api/account").await.1["recovery"].is_i64());
    let mut lost = Person::new(&server, None);
    let try_it = |code: &Value| json!({"code": code});
    assert_eq!(
        lost.post("/api/signin/code", try_it(&old["code"])).await.0,
        403
    );
    lost.ok("POST", "/api/signin/code", try_it(&new["code"]))
        .await;
    assert_eq!(me.get("/api/account").await.1["recovery"], Value::Null);
    let code = me.ok("POST", "/api/account/recovery", Value::Null).await["code"].clone();
    for _ in 0..9 {
        assert_eq!(
            lost.post("/api/signin/code", try_it(&"0000-0000".into()))
                .await
                .0,
            403
        );
    }
    assert_eq!(lost.post("/api/signin/code", try_it(&code)).await.0, 429);
}

#[tokio::test]
async fn people_are_invited_and_see_only_what_is_theirs() {
    let mut c = config(Mode::Tailscale);
    c.demo = true;
    let server = Server::start(c).await;
    let mut me = owner(&server).await;
    let put = json!({"rev": 0, "value": {"mine": true}});
    me.ok("PUT", "/api/state/workspace", put).await;
    let invite = me.ok("POST", "/api/people", json!({"name": "Ada"})).await;
    let take = me.ok("POST", "/api/people", json!({"name": "Bob"})).await;
    let invites = me.get("/api/account").await.1["invites"].clone();
    assert_eq!(
        (&invites[0]["name"], &invites[1]["name"]),
        (&"Ada".into(), &"Bob".into())
    );
    let path = format!("/api/people/invites/{}", invites[1]["id"].as_str().unwrap());
    me.ok("DELETE", &path, Value::Null).await;

    let mut ada = Person::new(&server, Some("ada@example.com"));
    assert_eq!(
        ada.post("/api/signin/code", json!({"code": take["code"]}))
            .await
            .0,
        403
    );
    let mut code = json!({"code": invite["code"]});
    let (status, body) = ada.post("/api/signin/code", code.clone()).await;
    assert_eq!((status, body), (200, json!({"invited": "Ada"})));
    assert_eq!(ada.get("/api/me").await.0, 401, "not before she has a name");
    code["name"] = "Ada L.".into();
    let entered = ada.ok("POST", "/api/signin/code", code.clone()).await;
    assert_eq!(entered, json!({"id": 2, "name": "Ada L.", "owner": false}));
    assert_eq!(ada.post("/api/signin/code", code).await.0, 403);

    // Nothing of the owner's, and nothing that needs the owner's keys.
    assert_eq!(ada.get("/api/state/workspace").await.1["rev"], 0);
    assert_eq!(ada.get("/api/keys").await.1, json!([]));
    let sources = ada.get("/api/providers").await.1;
    let sources: Vec<_> = sources
        .as_array()
        .unwrap()
        .iter()
        .map(|s| &s["id"])
        .collect();
    assert_eq!(
        sources,
        ["demo", "coinbase", "kraken", "binance", "hyperliquid"]
    );
    assert_eq!(
        me.get("/api/providers").await.1.as_array().unwrap().len(),
        7
    );
    for (method, path) in [
        ("POST", "/api/people"),
        ("DELETE", "/api/people/1"),
        ("POST", "/api/people/1/code"),
    ] {
        assert_eq!(
            ada.call(method, path, json!({"name": "x"})).await.0,
            403,
            "{path}"
        );
    }
    assert!(ada.get("/api/account").await.1.get("people").is_none());

    // Each has their own alert with the same id, and hears only about their own changes.
    let alert = |price: f64| {
        json!({"id": "same", "ticker": "BTC/USD", "symbol": "demo:BTC-USD", "tf": "1h",
        "check": "intrabar", "repeat": {"type": "once"},
        "condition": {"type": "cross", "direction": "up", "left": {"type": "price"},
            "right": {"type": "level", "value": price}}})
    };
    let (mut mine, mut hers) = (me.socket().await.unwrap(), ada.socket().await.unwrap());
    let (status, why) = ada.call("PUT", "/api/alerts/same", alert(1e9)).await;
    assert_eq!(status, 204, "{why}");
    hers.until("her alert", |m| m["type"] == "alerts").await;
    assert_eq!(me.get("/api/alerts").await.1["alerts"], json!([]));
    me.ok("PUT", "/api/alerts/same", alert(2e9)).await;
    mine.until("my alert", |m| m["type"] == "alerts").await;
    let b = |list: &Value| list["alerts"][0]["condition"]["right"]["value"].clone();
    assert_eq!(
        (
            b(&ada.get("/api/alerts").await.1),
            b(&me.get("/api/alerts").await.1)
        ),
        (1e9.into(), 2e9.into())
    );

    let people = me.get("/api/account").await.1["people"].clone();
    assert_eq!(
        (people.as_array().unwrap().len(), &people[0]["name"]),
        (1, &"Ada L.".into())
    );
    // She lost her browser, and the owner lets her in again.
    let code = me.ok("POST", "/api/people/2/code", Value::Null).await["code"].clone();
    let mut again = Person::new(&server, None);
    assert_eq!(
        again
            .ok("POST", "/api/signin/code", json!({"code": code}))
            .await["id"],
        2
    );

    assert_eq!(me.call("DELETE", "/api/people/1", Value::Null).await.0, 403);
    me.ok("DELETE", "/api/people/2", Value::Null).await;
    assert_eq!(ada.get("/api/me").await.0, 401);
    while hers.next().await.is_some() {}
    assert_eq!(ada.post("/api/signin/tailscale", Value::Null).await.0, 403);
    assert_eq!(me.get("/api/account").await.1["people"], json!([]));
    assert_eq!(b(&me.get("/api/alerts").await.1), 2e9);
}

#[tokio::test]
async fn other_devices_hear_about_a_sign_in_until_they_are_signed_out() {
    let push = Arc::new(FakePush::default());
    let mut c = config(Mode::Tailscale);
    c.push = PushVia(Some(push.clone()));
    let server = Server::start(c).await;
    let mut me = owner(&server).await;
    // The keys of the example in RFC 8291.
    let subscription = json!({"endpoint": "https://web.push.apple.com/made-up", "keys": {
        "p256dh": "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
        "auth": "BTBZMqHH6r4Tts7J_aSIgg"}});
    me.ok(
        "POST",
        "/api/push/devices",
        json!({"name": "Phone", "subscription": subscription}),
    )
    .await;
    // Signing in again in the same browser keeps it, and does not disturb it.
    me.ok("POST", "/api/signin/tailscale", Value::Null).await;
    let mut other = owner(&server).await;
    for _ in 0..100 {
        if push.sent.lock().unwrap().len() == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(push.sent.lock().unwrap().len(), 1);
    let devices = |body: Value| body["devices"].as_array().unwrap().len();
    assert_eq!(devices(other.get("/api/push").await.1), 1);
    me.ok("POST", "/api/signout", Value::Null).await;
    assert_eq!(devices(other.get("/api/push").await.1), 0);
}

#[tokio::test]
async fn sessions_and_people_survive_a_restart() {
    let server = Server::start(config(Mode::Tailscale)).await;
    let mut me = owner(&server).await;
    let put = json!({"rev": 0, "value": {"mine": true}});
    me.ok("PUT", "/api/state/workspace", put).await;
    let cookie = me.cookie.clone();
    let kept = tempfile::tempdir().unwrap();
    let file = kept.path().join("wickit.db");
    server
        .shut_down_keeping(|data| {
            std::fs::copy(data.join("wickit.db"), &file).unwrap();
        })
        .await;
    let server = Server::start_with(config(Mode::Tailscale), |data| {
        std::fs::copy(&file, data.join("wickit.db")).unwrap();
    })
    .await;
    let mut me = Person::new(&server, None);
    me.cookie = cookie;
    assert_eq!(
        me.get("/api/state/workspace").await.1["value"]["mine"],
        true
    );
}

#[tokio::test]
async fn without_tailscale_its_headers_count_for_nothing() {
    let server = Server::start(config(Mode::Accounts)).await;
    let mut me = Person::new(&server, ME);
    let (status, body) = me.get("/api/me").await;
    assert_eq!(
        (status, &body["fresh"], &body["vouched"]),
        (401, &true.into(), &Value::Null)
    );
    assert_eq!(me.post("/api/signin/tailscale", Value::Null).await.0, 403);
    // The code from the log of the server.
    let data = server.dir.path().join("data/wickit.db");
    let store = wickit_server::store::Store::open(&data).unwrap();
    let code = wickit_server::accounts::owner_code(&store).unwrap();
    let body = json!({"code": code});
    assert_eq!(
        me.post("/api/signin/code", body).await.1,
        json!({"invited": ""})
    );
    let body = json!({"code": code, "name": "Me"});
    assert_eq!(me.ok("POST", "/api/signin/code", body).await["owner"], true);
    let key = Passkey::default();
    assert_eq!(me.make_passkey(&key).await.0, 200);
    assert_eq!(me.get("/api/account").await.1["tailscale"], Value::Null);
    // Another code from the terminal lets the owner back in and nobody else become it.
    let code = wickit_server::accounts::owner_code(&store).unwrap();
    let mut back = Person::new(&server, None);
    let entered = back
        .ok(
            "POST",
            "/api/signin/code",
            json!({"code": code, "name": "Eve"}),
        )
        .await;
    assert_eq!(entered["name"], "Me");
}
