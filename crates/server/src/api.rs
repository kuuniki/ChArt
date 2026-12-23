use std::{collections::BTreeMap, path::Path as FilePath, sync::Arc};

use axum::{
    Extension, Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, Request, State, rejection::QueryRejection},
    http::{HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{any, get, post, put},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, value::RawValue};
use tower_http::{compression::CompressionLayer, set_header::SetResponseHeaderLayer};
use wickit_core::{Bar, Timeframe, date::DAY};

mod accounts;
mod alerts;
mod backups;
mod scripts;

use crate::{
    App, assets, auth, clock,
    engine::{Source, history::HistoryError},
    providers::{Hours, ProviderError, SymbolInfo, TestReport, Volume, plausible_native},
    spaces::Space,
    store::{Put, Versioned},
    symbols,
    vault::{KeyForm, KeyStatus, Secrets, VaultError},
    ws,
};

const STATE_KEYS: [&str; 4] = ["workspace", "watchlist", "prefs", "sets"];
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

impl From<VaultError> for Error {
    fn from(e: VaultError) -> Self {
        tracing::error!(error = %e, "saved keys failed");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
    }
}

type Result<T> = std::result::Result<T, Error>;

pub fn router(app: App, web: &FilePath) -> Router {
    let header = |name: HeaderName, value: &'static str| {
        SetResponseHeaderLayer::overriding(name, HeaderValue::from_static(value))
    };
    let api = Router::new()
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
        .route("/api/hours", get(hours))
        .route("/api/keys", get(keys))
        .route("/api/keys/{provider}", put(save_keys).delete(remove_keys))
        .route("/api/keys/{provider}/test", post(test_keys))
        .merge(accounts::routes())
        .merge(alerts::routes())
        .merge(backups::routes())
        .merge(scripts::routes())
        .route("/api/{*rest}", any(no_such_call))
        .route("/ws", any(ws::upgrade))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .merge(accounts::open_routes())
        .layer(middleware::from_fn(only_our_page))
        .layer(header(header::CACHE_CONTROL, "no-store"));
    Router::new()
        .merge(api)
        // The page itself is the same for everyone and has to show the way in.
        .merge(assets::router(web))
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

/// Another site may not change anything here in the name of someone who is signed in.
async fn only_our_page(request: Request, next: Next) -> Result<Response> {
    let reads = matches!(*request.method(), Method::GET | Method::HEAD);
    if (!reads || request.uri().path() == "/ws") && !auth::same_origin(request.headers()) {
        return Err(Error::new(
            StatusCode::FORBIDDEN,
            "This request did not come from the Wickit page.",
        ));
    }
    Ok(next.run(request).await)
}

/// Lets only people in who are signed in, each to what is theirs.
async fn guard(State(app): State<App>, mut request: Request, next: Next) -> Result<Response> {
    let Some(who) = app.accounts.who(request.headers()).await? else {
        return Err(Error::new(
            StatusCode::UNAUTHORIZED,
            "You are not signed in.",
        ));
    };
    let space = app.spaces.of(who.user).await.map_err(|e| {
        tracing::error!(error = %e, "an account could not be opened");
        Error::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Your account could not be opened. Restart Wickit on the server.",
        )
    })?;
    request.extensions_mut().insert(who);
    request.extensions_mut().insert(space);
    Ok(next.run(request).await)
}

/// The person who sent the request, with what runs for them.
type Mine = Extension<Arc<Space>>;

async fn no_such_call() -> Error {
    Error::new(StatusCode::NOT_FOUND, "There is no such API call.")
}

#[derive(Serialize)]
struct ProviderView {
    id: &'static str,
    name: &'static str,
    notes: &'static str,
    status: crate::providers::State,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    /// Which days and hours its markets trade.
    hours: Hours,
    volume: Volume,
    /// `None` for sources that work without keys.
    keys: Option<bool>,
}

async fn providers(State(app): State<App>, Extension(mine): Mine) -> Json<Vec<ProviderView>> {
    Json(
        app.engine
            .sources_of(mine.user)
            .map(|s| {
                let info = s.hub.info();
                let (status, message) = s.hub.state();
                let needs_keys = s.hub.provider.key_form().is_some();
                ProviderView {
                    id: info.id,
                    name: info.name,
                    notes: info.notes,
                    status,
                    message,
                    hours: info.hours,
                    volume: info.volume,
                    keys: needs_keys.then(|| app.vault.status(info.id).configured),
                }
            })
            .collect(),
    )
}

/// One trading day: its date (the label of its daily bar), when it opens and when it closes.
type Session = (i64, i64, i64);

#[derive(Serialize)]
struct Upcoming {
    us_stocks: Vec<Session>,
    us_extended: Vec<Session>,
    forex: Vec<Session>,
}

/// The trading days from a week ago until two weeks ahead, for countdowns.
async fn hours(State(app): State<App>) -> Json<Upcoming> {
    let sources = &app.engine.sources;
    let days = |hours: Hours, native: &str| {
        let source = sources.iter().find(|s| s.hub.info().hours == hours);
        let calendar = source.map(|s| s.hub.provider.calendar(native));
        let today = clock::now().div_euclid(DAY);
        let list = calendar.iter().flat_map(|c| {
            (today - 7..today + 17).filter_map(|day| {
                let (open, close) = c.span(Timeframe::D1, day * DAY);
                c.is_open(open).then_some((day * DAY, open, close))
            })
        });
        list.collect()
    };
    Json(Upcoming {
        us_stocks: days(Hours::UsStocks, ""),
        us_extended: days(Hours::UsStocks, "_EXT"),
        forex: days(Hours::Forex, ""),
    })
}

fn usable(app: &App, source: &Source) -> bool {
    source.hub.provider.key_form().is_none() || app.vault.status(source.hub.info().id).configured
}

#[derive(Deserialize)]
struct SymbolQuery {
    #[serde(default)]
    q: String,
    limit: Option<usize>,
    /// Only symbols that trade at these hours, which tells the three kinds of markets apart.
    market: Option<Hours>,
}

async fn find_symbols(
    State(app): State<App>,
    Extension(mine): Mine,
    query: std::result::Result<Query<SymbolQuery>, QueryRejection>,
) -> Result<Json<Vec<SymbolInfo>>> {
    let Query(query) = query.map_err(|_| Error::bad("The search was not understood."))?;
    let lists: Vec<Arc<_>> = app
        .engine
        .sources_of(mine.user)
        // Without keys, none of these could be opened.
        .filter(|s| usable(&app, s))
        .filter(|s| query.market.is_none_or(|m| s.hub.info().hours == m))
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
    /// From this bar on, the volume is not all of the market's.
    #[serde(skip_serializing_if = "Option::is_none")]
    partial_from: Option<i64>,
}

async fn candles(
    State(app): State<App>,
    Extension(mine): Mine,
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
        .resolve(mine.user, &query.symbol)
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
                // The page offers the way to Settings for this status.
                HistoryError::Provider(ProviderError::Denied(why)) => {
                    Error::new(StatusCode::FAILED_DEPENDENCY, why)
                }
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
        partial_from: page.partial_from,
    }))
}

/// The fixed documents, and one with the drawings of each symbol.
fn state_key(app: &App, key: String) -> Result<String> {
    let known = STATE_KEYS.contains(&key.as_str())
        || key
            .strip_prefix("draw:")
            .and_then(|symbol| symbol.split_once(':'))
            .is_some_and(|(source, native)| {
                let mut sources = app.engine.sources.iter();
                sources.any(|s| s.hub.info().id == source) && plausible_native(native)
            });
    known
        .then_some(key)
        .ok_or_else(|| Error::new(StatusCode::NOT_FOUND, "There is no setting with this name."))
}

async fn read_state(
    State(app): State<App>,
    Extension(mine): Mine,
    Path(key): Path<String>,
) -> Result<Json<Versioned>> {
    let (of, key) = (mine.user, state_key(&app, key)?);
    Ok(Json(app.store.call(move |s| s.state(of, &key)).await?))
}

#[derive(Deserialize)]
struct Write {
    rev: i64,
    value: Box<RawValue>,
}

async fn write_state(
    State(app): State<App>,
    Extension(mine): Mine,
    Path(key): Path<String>,
    body: std::result::Result<Bytes, axum::extract::rejection::BytesRejection>,
) -> Result<Response> {
    let key = state_key(&app, key)?;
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
    let (of, name) = (mine.user, key.clone());
    let json: Arc<str> = write.value.get().into();
    let text = json.clone();
    let put = app
        .store
        .call(move |s| s.put_state(of, &name, write.rev, &text))
        .await?;
    Ok(match put {
        Put::Saved(rev) => {
            app.engine.clients.of(of, |c| c.saved(&key, rev));
            mine.alerts.drawn(&key, &json).await;
            Json(json!({"rev": rev})).into_response()
        }
        Put::Conflict(current) => (StatusCode::CONFLICT, Json(current)).into_response(),
    })
}

#[derive(Serialize)]
struct KeysView {
    provider: &'static str,
    name: &'static str,
    #[serde(flatten)]
    form: KeyForm,
    #[serde(flatten)]
    status: KeyStatus,
}

/// Which keys can be entered and which are saved. The values themselves never leave the server.
async fn keys(State(app): State<App>, Extension(mine): Mine) -> Json<Vec<KeysView>> {
    let sources = app.engine.sources_of(mine.user);
    Json(
        sources
            .filter_map(|s| {
                let (provider, info) = (&s.hub.provider, s.hub.info());
                Some(KeysView {
                    provider: info.id,
                    name: info.name,
                    form: provider.key_form()?,
                    status: app.vault.status(info.id),
                })
            })
            .collect(),
    )
}

fn keyed<'a>(app: &'a App, mine: &Space, id: &str) -> Result<&'a Source> {
    let mut sources = app.engine.sources_of(mine.user);
    sources
        .find(|s| s.hub.info().id == id && s.hub.provider.key_form().is_some())
        .ok_or_else(|| Error::new(StatusCode::NOT_FOUND, "This source uses no keys."))
}

#[derive(Deserialize)]
struct NewKeys {
    fields: BTreeMap<String, String>,
}

/// Tries the keys and saves them only when they work.
async fn save_keys(
    State(app): State<App>,
    Extension(mine): Mine,
    Path(id): Path<String>,
    body: std::result::Result<Json<NewKeys>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<TestReport>> {
    let source = keyed(&app, &mine, &id)?;
    // The rejection would quote the text it did not understand.
    let Json(body) = body.map_err(|_| Error::bad("Keys need JSON with fields."))?;
    let secrets = Secrets::new(body.fields);
    let provider = &source.hub.provider;
    let report = provider.test(Some(&secrets)).await;
    if report.ok {
        let id = provider.info().id;
        let vault = app.vault.clone();
        tokio::task::spawn_blocking(move || vault.set(id, &secrets, clock::now()))
            .await
            .map_err(|_| Error::new(StatusCode::INTERNAL_SERVER_ERROR, "Saving failed."))??;
        tracing::info!(provider = id, "keys saved");
    }
    Ok(Json(report))
}

async fn test_keys(
    State(app): State<App>,
    Extension(mine): Mine,
    Path(id): Path<String>,
) -> Result<Json<TestReport>> {
    Ok(Json(keyed(&app, &mine, &id)?.hub.provider.test(None).await))
}

async fn remove_keys(
    State(app): State<App>,
    Extension(mine): Mine,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    let id = keyed(&app, &mine, &id)?.hub.info().id;
    let vault = app.vault.clone();
    tokio::task::spawn_blocking(move || vault.remove(id))
        .await
        .map_err(|_| Error::new(StatusCode::INTERNAL_SERVER_ERROR, "Removing failed."))??;
    tracing::info!(provider = id, "keys removed");
    Ok(StatusCode::NO_CONTENT)
}
