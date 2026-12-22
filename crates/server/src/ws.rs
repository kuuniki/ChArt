//! One browser connection.

use std::{collections::HashSet, sync::Arc, time::Duration};

use axum::{
    extract::{
        State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    response::Response,
};
use serde::Deserialize;
use tokio::{
    sync::watch,
    time::{Instant, MissedTickBehavior},
};
use wickline_core::Timeframe;

use crate::{App, engine::outbox::Outbox};

const MAX_SERIES: usize = 64;
const MAX_QUOTES: usize = 200;
const PING_EVERY: Duration = Duration::from_secs(25);
const SILENCE: Duration = Duration::from_secs(70);
/// A phone that stopped reading must not hold its connection open forever.
const SEND_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Request {
    Sub { symbol: String, tf: Timeframe },
    Unsub { symbol: String, tf: Timeframe },
    Quotes { symbols: Vec<String> },
    Ping,
}

pub async fn upgrade(State(app): State<App>, upgrade: WebSocketUpgrade) -> Response {
    upgrade
        .max_message_size(64 * 1024)
        .read_buffer_size(4 * 1024)
        .write_buffer_size(16 * 1024)
        .on_upgrade(move |socket| async move {
            let client = app.engine.join();
            run(&app, socket, &client).await;
            app.engine.leave(&client);
        })
}

async fn run(app: &App, mut socket: WebSocket, client: &Arc<Outbox>) {
    let mut series: HashSet<(String, Timeframe)> = HashSet::new();
    let mut stopping = app.stopping.clone();
    let mut heard = Instant::now();
    let mut ping = tokio::time::interval(PING_EVERY);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            messages = client.next() => {
                for message in messages {
                    if !send(&mut socket, Message::Text(message.into())).await {
                        return;
                    }
                }
            }
            received = socket.recv() => {
                let Some(Ok(message)) = received else { return };
                heard = Instant::now();
                match message {
                    Message::Text(text) => match serde_json::from_str(text.as_str()) {
                        Ok(request) => handle(app, client, &mut series, request).await,
                        Err(_) => client.error("This message was not understood.".into()),
                    },
                    Message::Close(_) => return,
                    _ => {}
                }
            }
            _ = ping.tick() => {
                if heard.elapsed() > SILENCE || !send(&mut socket, Message::Ping(Vec::new().into())).await {
                    return;
                }
            }
            () = stopped(&mut stopping) => {
                send(&mut socket, Message::Close(None)).await;
                return;
            }
        }
    }
}

async fn stopped(stopping: &mut watch::Receiver<bool>) {
    let _ = stopping.wait_for(|stop| *stop).await;
}

async fn send(socket: &mut WebSocket, message: Message) -> bool {
    matches!(
        tokio::time::timeout(SEND_TIMEOUT, socket.send(message)).await,
        Ok(Ok(()))
    )
}

async fn handle(
    app: &App,
    client: &Arc<Outbox>,
    series: &mut HashSet<(String, Timeframe)>,
    request: Request,
) {
    match request {
        Request::Ping => client.pong(),
        Request::Sub { symbol, tf } => {
            if series.len() >= MAX_SERIES && !series.contains(&(symbol.clone(), tf)) {
                client.error(format!(
                    "At most {MAX_SERIES} live charts fit in one window."
                ));
                return;
            }
            match app.engine.resolve(&symbol).await {
                Ok((hub, native)) if hub.watch(&native, tf, client) => {
                    series.insert((symbol, tf));
                }
                Ok((hub, _)) => client.error(format!("{} has no {tf} bars.", hub.info().name)),
                Err(why) => client.error(why),
            }
        }
        Request::Unsub { symbol, tf } => {
            if series.remove(&(symbol.clone(), tf)) {
                app.engine.unwatch(&symbol, tf, client);
            }
        }
        Request::Quotes { symbols } => {
            if symbols.len() > MAX_QUOTES {
                client.error(format!(
                    "A watchlist can follow at most {MAX_QUOTES} symbols."
                ));
                return;
            }
            app.engine.quotes(client, &symbols).await;
        }
    }
}
