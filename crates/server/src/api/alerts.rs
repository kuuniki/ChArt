//! Alerts and the devices that hear about them.

use axum::{
    Json, Router,
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    routing::{delete, get, post, put},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json, value::RawValue};
use wickit_alerts::{
    Alert,
    push::{Delivery, PushMessage, PushSubscription},
};

use super::{Error, Result};
use crate::{
    App,
    alerts::{View, db::Device, post::device_id},
    clock,
};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/alerts", get(list))
        .route("/api/alerts/log", delete(clear_log))
        .route("/api/alerts/{id}", put(save).delete(remove))
        .route("/api/alerts/{id}/on", post(on))
        .route("/api/alerts/{id}/off", post(off))
        .route("/api/push", get(push))
        .route("/api/push/devices", post(add_device))
        .route("/api/push/devices/{id}", delete(remove_device))
        .route("/api/push/devices/{id}/test", post(test_device))
}

#[derive(Serialize)]
struct Lists {
    alerts: Vec<View>,
    /// What fired, newest first.
    log: Vec<Box<RawValue>>,
}

async fn list(State(app): State<App>) -> Result<Json<Lists>> {
    let log = app.store.call(|s| s.firings()).await?;
    Ok(Json(Lists {
        alerts: app.alerts.list().await,
        log: log
            .into_iter()
            .filter_map(|json| RawValue::from_string(json).ok())
            .collect(),
    }))
}

async fn save(
    State(app): State<App>,
    Path(id): Path<String>,
    Json(alert): Json<Alert>,
) -> Result<StatusCode> {
    if alert.id != id {
        return Err(Error::bad("The alert has another id."));
    }
    app.alerts.put(alert).await.map_err(Error::bad)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(State(app): State<App>, Path(id): Path<String>) -> Result<StatusCode> {
    app.alerts.remove(&id).await.map_err(Error::bad)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn on(State(app): State<App>, Path(id): Path<String>) -> Result<StatusCode> {
    switch(&app, &id, true).await
}

async fn off(State(app): State<App>, Path(id): Path<String>) -> Result<StatusCode> {
    switch(&app, &id, false).await
}

async fn switch(app: &App, id: &str, on: bool) -> Result<StatusCode> {
    let done = app.alerts.switch(id, on).await;
    done.map_err(|why| Error::new(StatusCode::NOT_FOUND, why))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn clear_log(State(app): State<App>) -> Result<StatusCode> {
    app.store.call(|s| s.clear_firings()).await?;
    app.alerts.announce();
    Ok(StatusCode::NO_CONTENT)
}

/// A device without its secret address.
fn view(d: &Device) -> Value {
    json!({"id": d.id, "name": d.name, "made": d.made, "sent": d.sent, "problem": d.problem})
}

async fn push(State(app): State<App>) -> Result<Json<Value>> {
    let key = app.alerts.post.public_key();
    let key = key.map_err(|why| Error::new(StatusCode::INTERNAL_SERVER_ERROR, why))?;
    let devices = app.store.call(|s| s.devices()).await?;
    let devices: Vec<Value> = devices.iter().map(view).collect();
    Ok(Json(json!({"publicKey": key, "devices": devices})))
}

#[derive(Deserialize)]
struct NewDevice {
    #[serde(default)]
    name: String,
    subscription: PushSubscription,
    /// The address that this browser had before. Its name moves on, its entry goes.
    #[serde(default)]
    old: Option<String>,
}

async fn add_device(
    State(app): State<App>,
    headers: HeaderMap,
    Json(new): Json<NewDevice>,
) -> Result<Json<Value>> {
    // The guard compared it with the host, so it is the address of our own page.
    let site = headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| Error::bad("The browser did not say where the page is."))?;
    let old = new.old.as_deref().map(device_id);
    let name: String = new
        .name
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    let unnamed = name.trim().is_empty();
    let device = Device {
        id: device_id(new.subscription.endpoint.as_str()),
        name: if unnamed { "A device".into() } else { name },
        site: site.to_owned(),
        json: serde_json::to_string(&new.subscription).map_err(|e| Error::bad(e.to_string()))?,
        made: clock::now(),
        sent: None,
        problem: None,
    };
    let device = app
        .store
        .call(move |s| {
            let before = old.map(|id| s.device(&id)).transpose()?.flatten();
            let mut device = device;
            if let Some(before) = before {
                s.remove_device(&before.id)?;
                if unnamed {
                    device.name = before.name;
                }
            }
            s.save_device(&device)?;
            Ok(device)
        })
        .await?;
    let shown = view(&device);
    app.alerts.announce();
    Ok(Json(shown))
}

async fn remove_device(State(app): State<App>, Path(id): Path<String>) -> Result<StatusCode> {
    app.store.call(move |s| s.remove_device(&id)).await?;
    app.alerts.announce();
    Ok(StatusCode::NO_CONTENT)
}

async fn test_device(State(app): State<App>, Path(id): Path<String>) -> Result<Json<Value>> {
    let gone = "This device is no longer signed up. Turn notifications on again.";
    let device = app.store.call(move |s| s.device(&id)).await?;
    let device = device.ok_or_else(|| Error::new(StatusCode::NOT_FOUND, gone))?;
    let message = PushMessage {
        tag: format!("test:{}", clock::now()),
        title: "Wickit alerts work".into(),
        body: format!("This is how an alert looks on {}.", device.name),
        path: "/?alerts=1".into(),
    };
    let sent = app.alerts.post.send(&device, &message).await;
    app.alerts.announce();
    match sent {
        Ok(Delivery::Delivered) => Ok(Json(json!({"ok": true}))),
        Ok(Delivery::Gone) => Err(Error::new(StatusCode::NOT_FOUND, gone)),
        Ok(Delivery::Rejected { status, .. }) => Err(Error::new(
            StatusCode::BAD_GATEWAY,
            format!("The notification service refused it ({status})."),
        )),
        Ok(Delivery::Later { .. }) => Err(Error::new(
            StatusCode::BAD_GATEWAY,
            "The notification service cannot be reached. Check the server's internet connection.",
        )),
        Err(why) => Err(Error::new(StatusCode::INTERNAL_SERVER_ERROR, why)),
    }
}
