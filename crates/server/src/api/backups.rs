//! Copies of what someone made: list, download, put back.

use axum::{
    Extension, Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State, rejection::BytesRejection},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde_json::{Value, json};
use wickit_core::date::{DAY, iso_day};

use super::{Error, MAX_STATE, Mine, Result, state_key};
use crate::{
    App,
    backups::{Copy, read},
    spaces::Space,
};

const MOST: usize = 32 * 1024 * 1024;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/backups", get(list))
        .route("/api/backups/now", get(now))
        .route(
            "/api/backups/restore",
            post(restore_file).layer(DefaultBodyLimit::max(MOST)),
        )
        .route("/api/backups/{made}", get(download))
        .route("/api/backups/{made}/restore", post(restore))
}

fn failed(e: &std::io::Error) -> Error {
    tracing::error!(error = %e, "backups failed");
    Error::new(
        StatusCode::INTERNAL_SERVER_ERROR,
        "The backups could not be used. Check the free disk space on the server.",
    )
}

const GONE: &str = "This backup is no longer kept.";

async fn list(State(app): State<App>, Extension(mine): Mine) -> Result<Json<Value>> {
    let all = app.backups.list(mine.user).await.map_err(|e| failed(&e))?;
    Ok(Json(json!({"backups": all})))
}

fn file(made: i64, text: Vec<u8>) -> Response {
    let day = iso_day(made.div_euclid(DAY));
    let name = format!("attachment; filename=\"wickit-{day}.json\"");
    let headers = [
        (header::CONTENT_TYPE, "application/json".to_owned()),
        (header::CONTENT_DISPOSITION, name),
    ];
    (headers, text).into_response()
}

async fn now(State(app): State<App>, Extension(mine): Mine) -> Result<Response> {
    let copy = app.backups.copy(&mine).await.map_err(|e| failed(&e))?;
    let text = serde_json::to_vec(&copy).map_err(|e| failed(&e.into()))?;
    Ok(file(copy.made, text))
}

async fn kept(app: &App, mine: &Space, made: i64) -> Result<Vec<u8>> {
    let found = app.backups.get(mine.user, made).await;
    let found = found.map_err(|e| failed(&e))?;
    found.ok_or_else(|| Error::new(StatusCode::NOT_FOUND, GONE))
}

async fn download(
    State(app): State<App>,
    Extension(mine): Mine,
    Path(made): Path<i64>,
) -> Result<Response> {
    Ok(file(made, kept(&app, &mine, made).await?))
}

async fn put_back(app: &App, mine: &Space, copy: Copy) -> Result<Json<Value>> {
    let known = |key: &str, json: &str| {
        json.len() <= MAX_STATE && json != "null" && state_key(app, key.to_owned()).is_ok()
    };
    let done = app.backups.put_back(mine, copy, known).await;
    Ok(Json(json!({"problems": done.map_err(|e| failed(&e))?})))
}

async fn restore(
    State(app): State<App>,
    Extension(mine): Mine,
    Path(made): Path<i64>,
) -> Result<Json<Value>> {
    let copy = read(&kept(&app, &mine, made).await?).map_err(Error::bad)?;
    put_back(&app, &mine, copy).await
}

async fn restore_file(
    State(app): State<App>,
    Extension(mine): Mine,
    body: std::result::Result<Bytes, BytesRejection>,
) -> Result<Json<Value>> {
    let too_big = |_| Error::new(StatusCode::PAYLOAD_TOO_LARGE, "This file is too large.");
    let copy = read(&body.map_err(too_big)?).map_err(Error::bad)?;
    put_back(&app, &mine, copy).await
}
