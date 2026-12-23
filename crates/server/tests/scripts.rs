//! Bringing in scripts, with a fake TradingView.

mod common;

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use common::{Server, config};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use wickit_server::{auth::Mode, config::Config};

const TWICE: &str = "// © maker\n//@version=5\nindicator('Twice', overlay = true)\nimport maker/Helpers/2 as h\nplot(h.twice(close), 'Double')\n";
const HELPERS: &str = "//@version=5\nlibrary('Helpers')\nimport maker/Base/1 as b\nexport twice(float x) =>\n    b.same(x) * 2\n";
const BASE: &str = "//@version=5\nlibrary('Base')\nexport same(float x) =>\n    x\n";

type Asked = Arc<Mutex<Vec<String>>>;

fn page(code: &str, part: &str, access: u8) -> Response {
    let idea = json!({"k": {"ssrIdeaData": {"uuid": code, "user": {"username": "maker"},
        "related": [], "script": {"script_id_part": part, "access": access}}}});
    let other =
        json!({"k": {"ssrIdeaData": {"uuid": "other", "script": {"script_id_part": "PUB;99"}}}});
    let block = |v: Value| {
        format!("<script type=\"application/prs.init-data+json\" nonce=\"n\">{v}</script>")
    };
    Html(format!("<html>{}{}</html>", block(other), block(idea))).into_response()
}

async fn script_page(Path(slug): Path<String>) -> Response {
    let moved = |to: &str| {
        (
            StatusCode::MOVED_PERMANENTLY,
            [(header::LOCATION, to.to_owned())],
        )
            .into_response()
    };
    match slug.as_str() {
        "Twice001" => moved("/script/Twice001-Twice/"),
        "Twice001-Twice" => page("Twice001", "PUB;01", 1),
        "Closed01" => page("Closed01", "PUB;02", 2),
        "Lib00001" => page("Lib00001", "PUB;03", 1),
        "Broken01" => page("Broken01", "PUB;04", 1),
        "Away0001" => moved("https://elsewhere.example/script/Away0001/"),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn code(
    State(asked): State<Asked>,
    Path((part, version)): Path<(String, String)>,
) -> Response {
    asked.lock().unwrap().push(format!("{part} {version}"));
    if part == "PUB;06" {
        // Its author changes it after the first time that someone asks.
        let asked = asked.lock().unwrap();
        let newer = asked.iter().filter(|a| a.starts_with("PUB;06")).count() > 1;
        let (version, value) = if newer {
            ("2.0", "open")
        } else {
            ("1.0", "close")
        };
        return Json(json!({"scriptName": "Alive", "scriptAccess": "open_no_auth", "version": version,
            "source": format!("//@version=6\nindicator('Alive')\nplot({value})\n"), "extra": {"kind": "study"}}))
        .into_response();
    }
    let (name, source, kind) = match (part.as_str(), version.as_str()) {
        ("PUB;01", "last") => ("Twice", TWICE, "study"),
        ("PUB;03", "last") => ("Helpers", HELPERS, "library"),
        ("PUB;03", "2.0") => ("Helpers", HELPERS, "library"),
        ("PUB;05", "1.0") => ("Base", BASE, "library"),
        ("PUB;04", "last") => (
            "Broken",
            "//@version=5\nindicator('Broken')\nplot(clsoe)\n",
            "study",
        ),
        ("STD;Own%Thing", "last") => (
            "Own thing",
            "//@version=6\nindicator('Own thing')\nplot(close)\n",
            "study",
        ),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    Json(
        json!({"scriptName": name, "scriptAccess": "open_no_auth", "source": source,
        "version": "1.0", "extra": {"kind": kind}}),
    )
    .into_response()
}

#[derive(serde::Deserialize)]
struct Prefix {
    lib_id_prefix: String,
}

async fn libraries(Query(q): Query<Prefix>) -> Json<Value> {
    Json(match q.lib_id_prefix.as_str() {
        "maker/Helpers/2" => json!([
            {"libId": "maker/Helpers/20", "scriptIdPart": "PUB;77", "version": "20.0"},
            {"libId": "maker/Helpers/2", "scriptIdPart": "PUB;03", "version": "2.0"},
        ]),
        "maker/Base/1" => {
            json!([{"libId": "maker/Base/1", "scriptIdPart": "PUB;05", "version": "1.0"}])
        }
        _ => json!([]),
    })
}

async fn site() -> (Config, Asked) {
    let asked = Asked::default();
    let own = json!([
        {"scriptName": "Own thing", "scriptAccess": "open_no_auth", "scriptIdPart": "STD;Own%Thing", "extra": {"kind": "study"}},
        {"scriptName": "Own secret thing", "scriptAccess": "closed_no_auth", "scriptIdPart": "STD;Secret", "extra": {"kind": "study"}},
    ]);
    let hits = json!({"results": [
        {"imageUrl": "Twice001", "scriptName": "Twice thing", "scriptIdPart": "PUB;01", "access": 1, "agreeCount": 7,
            "author": {"username": "maker"}, "extra": {"kind": "study"}},
        {"imageUrl": "Lib00001", "scriptName": "Helper thing", "scriptIdPart": "PUB;03", "access": 1,
            "author": {"username": "maker"}, "extra": {"kind": "library"}},
    ]});
    let router = Router::new()
        .route("/script/{slug}/", get(script_page))
        .route("/pine-facade/get/{part}/{version}", get(code))
        .route("/pine-facade/lib_list/", get(libraries))
        .route("/pine-facade/list", get(|| async { Json(own) }))
        .route("/pubscripts-suggest-json/", get(|| async { Json(hits) }))
        .with_state(asked.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let mut c = config(Mode::Open);
    c.tradingview = [url.clone(), url];
    (c, asked)
}

async fn add(server: &Server, body: Value) -> (u16, Value) {
    server.call("POST", "/api/scripts", Some(body)).await
}

#[tokio::test]
async fn a_link_becomes_an_indicator_with_all_its_libraries() {
    let (config, _) = site().await;
    let server = Server::start(config).await;
    let mut browser = server.browser().await;
    let link = json!({"link": "https://www.tradingview.com/script/Twice001/"});
    let (status, added) = add(&server, link.clone()).await;
    assert_eq!(status, 200, "{added}");
    let script = &added["script"];
    assert_eq!(script["name"], "Twice");
    assert_eq!(script["author"], "maker");
    assert_eq!(
        script["link"],
        "https://www.tradingview.com/script/Twice001/"
    );
    let id = script["id"].as_str().unwrap();
    assert!(id.starts_with("script:"));
    browser
        .until("news about scripts", |m| m["type"] == "scripts")
        .await;

    let (_, code) = server
        .call("GET", &format!("/api/scripts/{id}"), None)
        .await;
    assert_eq!(code["source"], TWICE);
    assert_eq!(
        code["libraries"],
        json!({"maker/Helpers/2": HELPERS, "maker/Base/1": BASE})
    );

    // The same link again is the same script.
    let (_, again) = add(&server, link).await;
    assert_eq!(again["script"]["id"], script["id"]);
    let (_, list) = server.call("GET", "/api/scripts", None).await;
    assert_eq!(list["scripts"].as_array().unwrap().len(), 1);
    assert_eq!(list["fetching"], true);

    let (status, _) = server
        .call("DELETE", &format!("/api/scripts/{id}"), None)
        .await;
    assert_eq!(status, 204);
    let (status, _) = server
        .call("GET", &format!("/api/scripts/{id}"), None)
        .await;
    assert_eq!(status, 404);

    // Removing it was a mistake.
    let restore = format!("/api/scripts/{id}/restore");
    let (status, _) = server.call("POST", &restore, None).await;
    assert_eq!(status, 204);
    let (_, back) = server
        .call("GET", &format!("/api/scripts/{id}"), None)
        .await;
    assert_eq!(back["source"], code["source"]);
    let (status, _) = server.call("POST", &restore, None).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn says_why_a_link_does_not_work() {
    let (config, asked) = site().await;
    let server = Server::start(config).await;
    for (link, status, words) in [
        (
            "https://www.tradingview.com/script/Nothing1/",
            404,
            "no script",
        ),
        (
            "https://www.tradingview.com/chart/Twice001/",
            404,
            "not the address",
        ),
        (
            "https://www.tradingview.com/script/Closed01/",
            422,
            "closed",
        ),
        (
            "https://www.tradingview.com/script/Lib00001/",
            422,
            "library",
        ),
        (
            "https://www.tradingview.com/script/Broken01/",
            422,
            "Line 3",
        ),
        // Never follows a link to another site.
        (
            "https://www.tradingview.com/script/Away0001/",
            404,
            "no script",
        ),
    ] {
        let (got, answer) = add(&server, json!({"link": link})).await;
        assert_eq!(got, status, "{link} {answer}");
        let why = answer["error"].as_str().unwrap();
        assert!(why.contains(words), "{link}: {why}");
    }
    // The closed one was not even asked for.
    assert!(
        !asked
            .lock()
            .unwrap()
            .iter()
            .any(|a| a.starts_with("PUB;02"))
    );
}

#[tokio::test]
async fn finds_scripts_by_name_and_adds_one() {
    let (config, _) = site().await;
    let server = Server::start(config).await;
    let (_, found) = server.call("GET", "/api/scripts/find?q=thing", None).await;
    let names: Vec<_> = found
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Own thing", "Twice thing"]);
    let own = &found[0];
    let (status, added) = add(
        &server,
        json!({"part": own["part"], "author": own["author"]}),
    )
    .await;
    assert_eq!(status, 200, "{added}");
    assert_eq!(added["script"]["author"], "TradingView");
    let (_, named) = add(&server, json!({"name": "own THING"})).await;
    assert_eq!(named["script"]["id"], added["script"]["id"]);
    let (status, _) = add(&server, json!({"name": "thing"})).await;
    assert_eq!(status, 404);
}

#[tokio::test]
async fn a_newer_version_takes_the_place_of_the_old_one() {
    let (config, _) = site().await;
    let server = Server::start(config).await;
    let (status, added) = add(&server, json!({"part": "PUB;06", "author": "maker"})).await;
    assert_eq!(status, 200, "{added}");
    assert_eq!(added["script"]["version"], "1.0");
    let id = added["script"]["id"].as_str().unwrap();
    let renew = format!("/api/scripts/{id}/renew");
    let (status, newer) = server.call("POST", &renew, None).await;
    assert_eq!(status, 200, "{newer}");
    assert_eq!(newer["script"]["version"], "2.0");
    assert_eq!(newer["script"]["id"], id);
    assert_eq!(newer["script"]["author"], "maker");
    let (_, code) = server
        .call("GET", &format!("/api/scripts/{id}"), None)
        .await;
    assert!(code["source"].as_str().unwrap().contains("plot(open)"));
    assert_eq!(
        server.call("POST", &renew, None).await,
        (200, json!({"script": null}))
    );

    // Code that was changed here has no newer version, and is not lost to one.
    let mine = json!({"source": "//@version=6\nindicator('Mine')\nplot(high)\n", "id": id});
    let (_, changed) = add(&server, mine).await;
    assert_eq!(changed["script"]["version"], "");
    assert_eq!(server.call("POST", &renew, None).await.0, 422);
    let gone = server.call("POST", "/api/scripts/script:0/renew", None);
    assert_eq!(gone.await.0, 404);
}

#[tokio::test]
async fn nothing_is_fetched_when_it_is_switched_off() {
    let (config, asked) = site().await;
    let server = Server::start(config).await;
    let off = server
        .call("PUT", "/api/scripts/fetching", Some(json!({"on": false})))
        .await;
    assert_eq!(off.0, 204);
    let (status, _) = add(
        &server,
        json!({"link": "https://www.tradingview.com/script/Twice001/"}),
    )
    .await;
    assert_eq!(status, 403);
    let (status, _) = server.call("GET", "/api/scripts/find?q=thing", None).await;
    assert_eq!(status, 403);
    // Code that needs nothing from elsewhere still works, and can be replaced.
    let source = "//@version=5\nindicator('Mine')\nplot(close)\n";
    let (status, added) = add(&server, json!({"source": source})).await;
    assert_eq!(status, 200, "{added}");
    let id = &added["script"]["id"];
    let (_, changed) = add(
        &server,
        json!({"source": source.replace("Mine", "Mine 2"), "id": id}),
    )
    .await;
    assert_eq!(
        (&changed["script"]["id"], changed["script"]["name"].as_str()),
        (id, Some("Mine 2"))
    );
    let (status, answer) = add(&server, json!({"source": TWICE})).await;
    assert_eq!(status, 422);
    assert!(
        answer["error"]
            .as_str()
            .unwrap()
            .contains("maker/Helpers/2"),
        "{answer}"
    );
    assert!(asked.lock().unwrap().is_empty());
}
