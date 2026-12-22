use std::{path::Path as FilePath, sync::Arc};

use axum::{
    Extension, Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, Request, State, rejection::QueryRejection},
    http::{HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, get},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, value::RawValue};
use tower_http::{compression::CompressionLayer, set_header::SetResponseHeaderLayer};
use wickline_core::{Bar, Timeframe};

use crate::{
    App, assets,
    auth::{self, Identity},
    engine::history::HistoryError,
    providers::{ProviderError, SymbolInfo},
    store::{Put, Versioned},
    symbols, ws,
};

const STATE_KEYS: [&str; 3] = ["workspace", "watchlist", "prefs"];
const MAX_STATE: usize = 256 * 1024;
const MAX_BARS: usize = 1500;

/// `style-src` allows inline styles because Lightweight Charts adds a style element for its logo.
const CSP: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; \
    style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self'; \
    connect-src 'self'; manifest-src 'self'; worker-src 'self'; base-uri 'none'; \
    form-action 'none'; frame-ancestors 'none'";

pub struct Error(StatusCode, String);

impl Error {
    fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self(status, message.into())
    }

    fn bad(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        tracing::error!(error = %e, "database failed");
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "The database could not be used. Check the free disk space on the server.",
        )
    }
}

type Result<T> = std::result::Result<T, Error>;

pub fn router(app: App, web: &FilePath) -> Router {
    let header = |name: HeaderName, value: &'static str| {
        SetResponseHeaderLayer::overriding(name, HeaderValue::from_static(value))
    };
    let api = Router::new()
        .route("/api/me", get(me))
        .route("/api/providers", get(providers))
        .route("/api/symbols", get(find_symbols))
        .route("/api/candles", get(candles))
        .route(
            "/api/state/{key}",
            get(read_state)
                .put(write_state)
                // Room for the wrapper, so an oversized value gets our own message.
                .layer(DefaultBodyLimit::max(MAX_STATE + 64 * 1024)),
        )
        .route("/api/{*rest}", any(no_such_call))
        .layer(header(header::CACHE_CONTROL, "no-store"));
    Router::new()
        .merge(api)
        .route("/ws", any(ws::upgrade))
        .merge(assets::router(web))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .route("/healthz", get(|| async { "ok" }))
        .layer(CompressionLayer::new())
        .layer(header(header::CONTENT_SECURITY_POLICY, CSP))
        .layer(header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(header(header::REFERRER_POLICY, "no-referrer"))
        .layer(header(header::X_FRAME_OPTIONS, "DENY"))
        .layer(header(
            HeaderName::from_static("cross-origin-opener-policy"),
            "same-origin",
        ))
        .layer(header(
            HeaderName::from_static("permissions-policy"),
            "camera=(), microphone=(), geolocation=()",
        ))
        .with_state(app)
}

/// Lets only the owner in, and only from our own page when something could change.
async fn guard(State(app): State<App>, mut request: Request, next: Next) -> Result<Response> {
    let Some(identity) = app.auth.identify(request.headers()) else {
        return Err(Error::new(
            StatusCode::UNAUTHORIZED,
            "Open Wickline through its Tailscale address.",
        ));
    };
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    if (!reads || request.uri().path() == "/ws") && !auth::same_origin(request.headers()) {
        return Err(Error::new(
            StatusCode::FORBIDDEN,
            "This request did not come from the Wickline page.",
        ));
    }
    if !auth::owns(&app.store, &identity.login).await? {
        return Err(Error::new(
            StatusCode::FORBIDDEN,
            "This Wickline belongs to someone else.",
        ));
    }
    request.extensions_mut().insert(identity);
    Ok(next.run(request).await)
}

async fn no_such_call() -> Error {
    Error::new(StatusCode::NOT_FOUND, "There is no such API call.")
}

async fn me(Extension(identity): Extension<Identity>) -> Json<Identity> {
    Json(identity)
}

#[derive(Serialize)]
struct ProviderView {
    id: &'static str,
    name: &'static str,
    notes: &'static str,
    status: crate::providers::State,
}

async fn providers(State(app): State<App>) -> Json<Vec<ProviderView>> {
    Json(
        app.engine
            .sources
            .iter()
            .map(|s| {
                let info = s.hub.info();
                ProviderView {
                    id: info.id,
                    name: info.name,
                    notes: info.notes,
                    status: s.hub.state(),
                }
            })
            .collect(),
    )
}

#[derive(Deserialize)]
struct SymbolQuery {
    #[serde(default)]
    q: String,
    limit: Option<usize>,
}

async fn find_symbols(
    State(app): State<App>,
    query: std::result::Result<Query<SymbolQuery>, QueryRejection>,
) -> Result<Json<Vec<SymbolInfo>>> {
    let Query(query) = query.map_err(|_| Error::bad("The search was not understood."))?;
    let lists: Vec<Arc<_>> = app
        .engine
        .sources
        .iter()
        .map(|s| s.catalog.list())
        .collect();
    let limit = query.limit.unwrap_or(50).clamp(1, 200);
    Ok(Json(symbols::search(&lists, &query.q, limit)))
}

#[derive(Deserialize)]
struct CandleQuery {
    symbol: String,
    tf: String,
    before: Option<i64>,
    limit: Option<usize>,
}

#[derive(Serialize)]
struct Candles {
    symbol: String,
    tf: Timeframe,
    bars: Vec<Bar>,
    more: bool,
}

async fn candles(
    State(app): State<App>,
    query: std::result::Result<Query<CandleQuery>, QueryRejection>,
) -> Result<Json<Candles>> {
    let Query(query) = query.map_err(|_| Error::bad("Bars need a symbol and a timeframe."))?;
    let tf: Timeframe = query
        .tf
        .parse()
        .map_err(|_| Error::bad("This timeframe is not available."))?;
    // Far enough for any market, small enough that no later sum can overflow.
    if query.before.is_some_and(|b| !(0..1 << 40).contains(&b)) {
        return Err(Error::bad("The end time is out of range."));
    }
    let limit = query.limit.unwrap_or(500).clamp(1, MAX_BARS);
    let (hub, native) = app
        .engine
        .resolve(&query.symbol)
        .await
        .map_err(|why| Error::new(StatusCode::NOT_FOUND, why))?;
    let name = hub.info().name;
    let page = app
        .engine
        .candles(hub, &native, tf, query.before, limit)
        .await
        .map_err(|e| {
            tracing::warn!(provider = hub.info().id, symbol = native, %tf, error = %e, "bars failed");
            match e {
                HistoryError::Store(e) => e.into(),
                HistoryError::Timeframe => Error::bad(format!("{name} has no {tf} bars.")),
                HistoryError::Provider(ProviderError::UnknownSymbol) => Error::new(
                    StatusCode::NOT_FOUND,
                    format!("{name} does not know {native}."),
                ),
                HistoryError::Provider(ProviderError::Busy) => Error::new(
                    StatusCode::SERVICE_UNAVAILABLE,
                    format!("{name} is asking us to slow down. Try again in a moment."),
                ),
                HistoryError::Provider(_) => Error::new(
                    StatusCode::BAD_GATEWAY,
                    format!("{name} could not be reached. Try again in a moment."),
                ),
            }
        })?;
    Ok(Json(Candles {
        symbol: query.symbol,
        tf,
        bars: page.bars,
        more: page.more,
    }))
}

fn state_key(key: &str) -> Result<&'static str> {
    STATE_KEYS
        .into_iter()
        .find(|k| *k == key)
        .ok_or_else(|| Error::new(StatusCode::NOT_FOUND, "There is no setting with this name."))
}

async fn read_state(State(app): State<App>, Path(key): Path<String>) -> Result<Json<Versioned>> {
    let key = state_key(&key)?;
    Ok(Json(app.store.call(move |s| s.state(key)).await?))
}

#[derive(Deserialize)]
struct Write {
    rev: i64,
    value: Box<RawValue>,
}

async fn write_state(
    State(app): State<App>,
    Path(key): Path<String>,
    body: std::result::Result<Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<Response> {
    let key = state_key(&key)?;
    let too_big = || {
        Error::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "This is too large to save. The limit is 256 KB.",
        )
    };
    let body = body.map_err(|_| too_big())?;
    let write: Write = serde_json::from_slice(&body)
        .map_err(|_| Error::bad("Saving needs JSON with rev and value."))?;
    if write.value.get().len() > MAX_STATE {
        return Err(too_big());
    }
    let put = app
        .store
        .call(move |s| s.put_state(key, write.rev, write.value.get()))
        .await?;
    Ok(match put {
        Put::Saved(rev) => {
            app.engine.clients.each(|c| c.saved(key, rev));
            Json(json!({"rev": rev})).into_response()
        }
        Put::Conflict(current) => (StatusCode::CONFLICT, Json(current)).into_response(),
    })
}
