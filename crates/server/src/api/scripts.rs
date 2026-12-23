//! Indicators brought in from TradingView or pasted.

use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State, rejection::JsonRejection},
    http::StatusCode,
    routing::{get, post, put},
};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};

use super::{Error, Mine, Result};
use crate::{
    App,
    scripts::{MAX_SOURCE, Refusal, Wanted, tradingview::plausible},
    spaces::Space,
};

pub fn routes() -> Router<App> {
    Router::new()
        .route(
            "/api/scripts",
            get(list)
                .post(add)
                .layer(DefaultBodyLimit::max(2 * MAX_SOURCE)),
        )
        .route("/api/scripts/find", get(find))
        .route("/api/scripts/fetching", put(set_fetching))
        .route("/api/scripts/{id}", get(read).delete(remove))
        .route("/api/scripts/{id}/restore", post(restore))
        .route("/api/scripts/{id}/renew", post(renew))
}

impl From<Refusal> for Error {
    fn from(why: Refusal) -> Self {
        match why {
            Refusal::Missing(why) => Self::new(StatusCode::NOT_FOUND, why),
            Refusal::Useless(why) => Self::new(StatusCode::UNPROCESSABLE_ENTITY, why),
            Refusal::Away(why) => Self::new(StatusCode::BAD_GATEWAY, why),
            Refusal::Off => Self::new(
                StatusCode::FORBIDDEN,
                "Fetching from TradingView is switched off in Settings. You can still paste the code of a script.",
            ),
            Refusal::Storage(why) => {
                tracing::error!(error = why, "database failed");
                Self::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "The script could not be saved.",
                )
            }
        }
    }
}

async fn list(Extension(mine): Mine) -> Result<Json<Value>> {
    let (scripts, fetching) = (mine.scripts.list().await?, mine.scripts.fetching().await?);
    Ok(Json(json!({"fetching": fetching, "scripts": scripts})))
}

/// The code of one script with its libraries, for the page to run.
async fn read(Extension(mine): Mine, Path(id): Path<String>) -> Result<Json<Value>> {
    let gone = || Error::new(StatusCode::NOT_FOUND, "This script was removed.");
    let saved = mine.scripts.get(id).await?.ok_or_else(gone)?;
    let libraries =
        RawValue::from_string(saved.libraries).map_err(|e| Error::bad(e.to_string()))?;
    let a = saved.about;
    Ok(Json(json!({
        "id": a.id, "name": a.name, "author": a.author, "link": a.link, "made": a.made,
        "source": saved.source, "libraries": libraries,
    })))
}

/// One of `link`, `name`, `part` and `source`.
#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
struct New {
    link: String,
    name: String,
    part: String,
    author: String,
    source: String,
    /// The script that pasted code replaces.
    id: Option<String>,
}

/// Tells the pages and the alerts.
async fn changed(app: &App, mine: &Space, id: &str) {
    app.engine.clients.of(mine.user, |c| c.scripts());
    mine.alerts.rewritten(id.to_owned()).await;
}

async fn add(
    State(app): State<App>,
    Extension(mine): Mine,
    body: std::result::Result<Json<New>, JsonRejection>,
) -> Result<Json<Value>> {
    let Json(new) =
        body.map_err(|_| Error::bad("A script needs a link or its code, up to 1 MB."))?;
    let wanted = if !new.source.trim().is_empty() {
        Wanted::Code {
            source: new.source,
            id: new.id,
        }
    } else if plausible(&new.part) {
        Wanted::Part {
            part: new.part,
            author: new.author.chars().take(100).collect(),
            link: new.link.chars().take(300).collect(),
        }
    } else if new.link.is_empty() && !new.name.trim().is_empty() {
        Wanted::Name(new.name.trim().chars().take(100).collect())
    } else {
        Wanted::Link(new.link)
    };
    let added = mine.scripts.add(wanted).await?;
    changed(&app, &mine, &added.about.id).await;
    Ok(Json(json!({"script": added.about, "notes": added.notes})))
}

/// Answers with the script when there was a newer version, and with null when there was none.
async fn renew(
    State(app): State<App>,
    Extension(mine): Mine,
    Path(id): Path<String>,
) -> Result<Json<Value>> {
    let newer = mine.scripts.renew(id.clone()).await?;
    if newer.is_some() {
        changed(&app, &mine, &id).await;
    }
    Ok(Json(json!({"script": newer.map(|a| a.about)})))
}

async fn remove(
    State(app): State<App>,
    Extension(mine): Mine,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    if mine.scripts.remove(id.clone()).await? {
        changed(&app, &mine, &id).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Undoes the removal of the last weeks.
async fn restore(
    State(app): State<App>,
    Extension(mine): Mine,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    if !mine.scripts.restore(id.clone()).await? {
        return Err(Error::new(
            StatusCode::NOT_FOUND,
            "This script is no longer kept. Bring it in again.",
        ));
    }
    changed(&app, &mine, &id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct Words {
    #[serde(default)]
    q: String,
}

async fn find(Extension(mine): Mine, Query(words): Query<Words>) -> Result<Json<Value>> {
    let words: String = words.q.trim().chars().take(100).collect();
    if words.chars().count() < 2 {
        return Ok(Json(json!([])));
    }
    Ok(Json(json!(mine.scripts.find(&words).await?)))
}

#[derive(Deserialize)]
struct Switch {
    on: bool,
}

async fn set_fetching(
    State(app): State<App>,
    Extension(mine): Mine,
    Json(switch): Json<Switch>,
) -> Result<StatusCode> {
    mine.scripts.set_fetching(switch.on).await?;
    app.engine.clients.of(mine.user, |c| c.scripts());
    Ok(StatusCode::NO_CONTENT)
}
