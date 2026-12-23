//! Signing in and out, and what a person can change about their account.

use axum::{
    Extension, Json, Router,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
};
use serde::Deserialize;
use serde_json::{Value, json};
use wickit_alerts::push::PushMessage;

use super::{Error, Result};
use crate::{
    App,
    accounts::{
        Answer, Entered, Refusal, UserId, Who,
        db::{Kind, Session, User},
        no_cookie, user_handle,
        webauthn::{ALGORITHMS, decode},
    },
    clock,
};

/// What works without being signed in.
pub fn open_routes() -> Router<App> {
    Router::new()
        .route("/api/me", get(me))
        .route("/api/signin/passkey/start", post(start_passkey))
        .route("/api/signin/passkey", post(finish_passkey))
        .route("/api/signin/tailscale", post(tailscale))
        .route("/api/signin/code", post(code))
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/signout", post(sign_out))
        .route("/api/account", get(account).put(change).delete(leave))
        .route("/api/account/passkeys/start", post(start_adding))
        .route("/api/account/passkeys", post(add_passkey))
        .route(
            "/api/account/passkeys/{id}",
            put(rename_passkey).delete(remove_passkey),
        )
        .route("/api/account/sessions", delete(end_others))
        .route("/api/account/sessions/{id}", delete(end_session))
        .route("/api/account/device", post(device_code))
        .route("/api/account/recovery", post(recovery_code))
        .route("/api/people", post(invite))
        .route("/api/people/invites/{id}", delete(take_back))
        .route("/api/people/{id}", delete(remove_person))
        .route("/api/people/{id}/code", post(code_for))
}

impl From<Refusal> for Error {
    fn from(why: Refusal) -> Self {
        match why {
            Refusal::No(why) => Self::new(StatusCode::FORBIDDEN, why),
            Refusal::Wait => Self::new(
                StatusCode::TOO_MANY_REQUESTS,
                "Too many wrong codes. Try again in ten minutes.",
            ),
            Refusal::Storage(e) => e.into(),
        }
    }
}

const GONE: Refusal = Refusal::No("This account no longer exists.");

/// The part of a hash that names it to the page. It opens nothing.
fn short(hash: &str) -> &str {
    &hash[..hash.len().min(16)]
}

fn about(user: &User) -> Value {
    json!({"id": user.id, "name": user.name, "owner": user.id == UserId::OWNER})
}

async fn me(State(app): State<App>, headers: HeaderMap) -> Result<Response> {
    if let Some(who) = app.accounts.who(&headers).await?
        && let Some(user) = app.store.call(move |s| s.user(who.user)).await?
    {
        let mut about = about(&user);
        about["session"] = who.session.is_some().into();
        return Ok(Json(about).into_response());
    }
    let body = json!({
        "error": "You are not signed in.",
        "vouched": app.accounts.vouched(&headers).await?,
        "fresh": app.store.call(|s| s.unclaimed()).await?,
    });
    Ok((StatusCode::UNAUTHORIZED, Json(body)).into_response())
}

fn cookie(value: &str) -> [(header::HeaderName, HeaderValue); 1] {
    let value = HeaderValue::from_str(value).expect("cookies are plain letters");
    [(header::SET_COOKIE, value)]
}

/// Hands the browser its secret, and tells the person's other devices.
fn let_in(app: &App, entered: &Entered, headers: &HeaderMap) -> Response {
    let user = &entered.user;
    let agent = crate::accounts::browser(headers);
    let message = PushMessage {
        tag: "signin".into(),
        title: "New sign-in to Wickit".into(),
        body: format!(
            "{agent} was just signed in to your account. If this was not you, sign it out in Settings."
        ),
        path: "/?settings=account".into(),
    };
    let (spaces, id, session) = (app.spaces.clone(), user.id, entered.session.clone());
    tokio::spawn(async move { spaces.post.tell_others(id, session, &message).await });
    (cookie(&entered.cookie), Json(about(user))).into_response()
}

async fn start_passkey(State(app): State<App>, headers: HeaderMap) -> Result<Json<Value>> {
    let (challenge, site) = app.accounts.ask_to_enter(&headers)?;
    Ok(Json(json!({
        "challenge": challenge, "rpId": site.host, "userVerification": "preferred",
        "timeout": 300_000,
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Signed {
    id: String,
    client_data: String,
    data: String,
    signature: String,
    #[serde(default)]
    user: Option<String>,
}

fn bytes(text: &str) -> Result<Vec<u8>> {
    decode(text).ok_or_else(|| Error::bad("The answer of the passkey was not understood."))
}

async fn finish_passkey(
    State(app): State<App>,
    headers: HeaderMap,
    Json(signed): Json<Signed>,
) -> Result<Response> {
    let answer = Answer {
        id: signed.id,
        client_data: bytes(&signed.client_data)?,
        data: bytes(&signed.data)?,
        signature: bytes(&signed.signature)?,
        handle: signed.user.as_deref().map(bytes).transpose()?,
    };
    let entered = app.accounts.enter_with_passkey(answer, &headers).await?;
    Ok(let_in(&app, &entered, &headers))
}

async fn tailscale(State(app): State<App>, headers: HeaderMap) -> Result<Response> {
    let entered = app.accounts.enter_vouched(&headers).await?;
    Ok(let_in(&app, &entered, &headers))
}

#[derive(Deserialize)]
struct Typed {
    code: String,
    /// What a new person wants to be called.
    #[serde(default)]
    name: Option<String>,
}

async fn code(
    State(app): State<App>,
    headers: HeaderMap,
    Json(typed): Json<Typed>,
) -> Result<Response> {
    let name = typed.name.as_deref();
    let done = app.accounts.enter_with_code(&typed.code, name, &headers);
    Ok(match done.await? {
        Ok(entered) => let_in(&app, &entered, &headers),
        Err(invited) => Json(json!({"invited": invited})).into_response(),
    })
}

/// Closes the open pages of a session.
fn show_out(app: &App, session: &str) {
    app.engine.clients.each(|c| {
        if c.session() == Some(session) {
            c.show_out();
        }
    });
}

async fn sign_out(State(app): State<App>, Extension(who): Extension<Who>) -> Result<Response> {
    if let Some(session) = who.session {
        app.accounts.end(&session).await?;
        show_out(&app, &session);
        app.engine.clients.of(who.user, |c| c.alerts());
    }
    Ok((cookie(&no_cookie()), StatusCode::NO_CONTENT).into_response())
}

async fn account(State(app): State<App>, Extension(who): Extension<Who>) -> Result<Json<Value>> {
    let (of, owner, now) = (who.user, who.user == UserId::OWNER, clock::now());
    let read = move |s: &crate::store::Store| {
        let others = if owner { s.users()? } else { Vec::new() };
        let mut keys = Vec::new();
        for user in &others {
            keys.push(s.passkeys(user.id)?.len());
        }
        let people = others.into_iter().zip(keys).collect::<Vec<_>>();
        Ok((
            s.user(of)?,
            s.passkeys(of)?,
            s.sessions()?,
            s.codes(now)?,
            people,
        ))
    };
    let (user, passkeys, sessions, codes, people) = app.store.call(read).await?;
    let user = user.ok_or(GONE)?;
    let here = |s: &Session| who.session.as_deref() == Some(&*s.hash);
    let mine = sessions.iter().filter(|s| s.user == of);
    let mine = mine.map(|s| {
        json!({"id": short(&s.hash), "name": s.name, "way": s.way, "made": s.made,
            "seen": s.seen, "here": here(s)})
    });
    let recovery = codes
        .iter()
        .find(|c| c.kind == Kind::Recovery && c.user == Some(of));
    let mut view = json!({
        "id": user.id, "name": user.name, "owner": owner,
        "tailscale": user.login.as_ref().map(|l| json!({"login": l, "direct": user.direct})),
        "passkeys": passkeys,
        "sessions": mine.collect::<Vec<_>>(),
        "recovery": recovery.map(|c| c.made),
    });
    if owner {
        let people = people.iter().filter(|(u, _)| u.id != of).map(|(u, keys)| {
            let mut seen = sessions.iter().filter(|s| s.user == u.id).map(|s| s.seen);
            json!({"id": u.id, "name": u.name, "made": u.made, "passkeys": keys, "seen": seen.next()})
        });
        let invites = codes.iter().filter(|c| c.kind == Kind::Invite);
        view["people"] = people.collect();
        view["invites"] = invites
            .map(|c| json!({"id": short(&c.hash), "name": c.name, "made": c.made, "ends": c.ends}))
            .collect();
    }
    Ok(Json(view))
}

#[derive(Deserialize)]
struct Change {
    name: Option<String>,
    /// Whether the login at Tailscale is enough to get in.
    direct: Option<bool>,
}

async fn change(
    State(app): State<App>,
    Extension(who): Extension<Who>,
    Json(change): Json<Change>,
) -> Result<StatusCode> {
    if let Some(name) = change.name {
        app.accounts.rename(who.user, &name).await?;
    }
    if let Some(on) = change.direct {
        app.accounts.set_direct(who.user, on).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn start_adding(
    State(app): State<App>,
    Extension(who): Extension<Who>,
    headers: HeaderMap,
) -> Result<Json<Value>> {
    let (challenge, site, user, have) = app.accounts.ask_for_passkey(who.user, &headers).await?;
    let kinds = ALGORITHMS.map(|alg| json!({"type": "public-key", "alg": alg}));
    let have = have.iter().filter(|p| p.host == site.host);
    let have = have.map(|p| json!({"type": "public-key", "id": p.id}));
    Ok(Json(json!({
        "challenge": challenge,
        "rp": {"id": site.host, "name": "Wickit"},
        "user": {"id": user_handle(&user), "name": user.name, "displayName": user.name},
        "pubKeyCredParams": kinds,
        "excludeCredentials": have.collect::<Vec<_>>(),
        // Kept with its account, so that signing in needs no name.
        "authenticatorSelection": {
            "residentKey": "required", "requireResidentKey": true, "userVerification": "preferred",
        },
        "attestation": "none",
        "timeout": 300_000,
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NewPasskey {
    client_data: String,
    attestation: String,
}

async fn add_passkey(
    State(app): State<App>,
    Extension(who): Extension<Who>,
    headers: HeaderMap,
    Json(new): Json<NewPasskey>,
) -> Result<Json<Value>> {
    let (client, attestation) = (bytes(&new.client_data)?, bytes(&new.attestation)?);
    let added = app
        .accounts
        .add_passkey(who.user, &client, &attestation, &headers);
    Ok(Json(json!(added.await?)))
}

#[derive(Deserialize)]
struct Name {
    #[serde(default)]
    name: String,
}

async fn rename_passkey(
    State(app): State<App>,
    Extension(who): Extension<Who>,
    Path(id): Path<String>,
    Json(new): Json<Name>,
) -> Result<StatusCode> {
    app.accounts.rename_passkey(who.user, id, &new.name).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_passkey(
    State(app): State<App>,
    Extension(who): Extension<Who>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    app.accounts.remove_passkey(who.user, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Ends the sessions of someone that `which` picks.
async fn end(app: &App, of: UserId, which: impl Fn(&Session) -> bool) -> Result<()> {
    let all = app.store.call(|s| s.sessions()).await?;
    for session in all.iter().filter(|s| s.user == of && which(s)) {
        app.accounts.end(&session.hash).await?;
        show_out(app, &session.hash);
    }
    // Their notifications are gone too.
    app.engine.clients.of(of, |c| c.alerts());
    Ok(())
}

async fn end_session(
    State(app): State<App>,
    Extension(who): Extension<Who>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    end(&app, who.user, |s| short(&s.hash) == id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn end_others(State(app): State<App>, Extension(who): Extension<Who>) -> Result<StatusCode> {
    let here = who.session.as_deref();
    end(&app, who.user, |s| Some(&*s.hash) != here).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn shown((code, ends): (String, Option<i64>)) -> Json<Value> {
    Json(json!({"code": code, "ends": ends}))
}

async fn device_code(
    State(app): State<App>,
    Extension(who): Extension<Who>,
) -> Result<Json<Value>> {
    Ok(shown(app.accounts.device_code(who.user).await?))
}

async fn recovery_code(
    State(app): State<App>,
    Extension(who): Extension<Who>,
) -> Result<Json<Value>> {
    let code = app.accounts.recovery_code(who.user).await?;
    Ok(shown((code, None)))
}

/// Only the owner looks after people.
fn owner(who: &Who) -> Result<()> {
    if who.user == UserId::OWNER {
        Ok(())
    } else {
        Err(Error::new(
            StatusCode::FORBIDDEN,
            "Only the owner of this Wickit can do this.",
        ))
    }
}

async fn invite(
    State(app): State<App>,
    Extension(who): Extension<Who>,
    Json(new): Json<Name>,
) -> Result<Json<Value>> {
    owner(&who)?;
    Ok(shown(app.accounts.invite(&new.name).await?))
}

async fn take_back(
    State(app): State<App>,
    Extension(who): Extension<Who>,
    Path(id): Path<String>,
) -> Result<StatusCode> {
    owner(&who)?;
    let take = move |s: &crate::store::Store| {
        let all = s.codes(clock::now())?;
        let hit = all
            .iter()
            .find(|c| c.kind == Kind::Invite && short(&c.hash) == id);
        hit.map_or(Ok(false), |c| s.use_code(&c.hash))
    };
    app.store.call(take).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Lets someone back in who lost their passkey.
async fn code_for(
    State(app): State<App>,
    Extension(who): Extension<Who>,
    Path(id): Path<i64>,
) -> Result<Json<Value>> {
    owner(&who)?;
    let person = app.store.call(move |s| s.user(UserId(id))).await?;
    let person = person.ok_or(GONE)?;
    Ok(shown(app.accounts.device_code(person.id).await?))
}

async fn remove(app: &App, user: UserId) -> Result<()> {
    app.accounts.remove(user, || app.spaces.close(user)).await?;
    if let Err(e) = app.backups.forget(user).await {
        tracing::error!(error = %e, "the backups of someone who left are still there");
    }
    app.engine.clients.of(user, |c| c.show_out());
    Ok(())
}

async fn remove_person(
    State(app): State<App>,
    Extension(who): Extension<Who>,
    Path(id): Path<i64>,
) -> Result<StatusCode> {
    owner(&who)?;
    remove(&app, UserId(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Someone removes their own account.
async fn leave(State(app): State<App>, Extension(who): Extension<Who>) -> Result<Response> {
    remove(&app, who.user).await?;
    Ok((cookie(&no_cookie()), StatusCode::NO_CONTENT).into_response())
}
