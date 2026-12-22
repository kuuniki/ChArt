//! Rate limits, REST with retries, and websockets.

use std::{
    collections::VecDeque,
    sync::{Mutex, Once},
    time::Duration,
};

use futures_util::{SinkExt, StreamExt};
use reqwest::{
    Client, RequestBuilder, StatusCode,
    header::{HeaderMap, HeaderValue},
};
use tokio::{net::TcpStream, time::Instant};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};

use crate::mirror::{ProviderError, Result};

const TRIES: u32 = 3;
const TIMEOUT: Duration = Duration::from_secs(15);
const PING_EVERY: Duration = Duration::from_secs(15);
/// A pong is due after every ping, so this much silence means the line is dead.
const SILENCE: Duration = Duration::from_secs(40);

/// Never lets more than `count` requests start within any `window`.
pub struct Limiter {
    rules: &'static [(usize, Duration)],
    state: Mutex<(VecDeque<Instant>, Option<Instant>)>,
}

impl Limiter {
    pub fn new(rules: &'static [(usize, Duration)]) -> Self {
        Self {
            rules,
            state: Mutex::default(),
        }
    }

    pub async fn wait(&self) {
        let at = {
            let mut state = self.state.lock().unwrap();
            let (starts, paused) = &mut *state;
            let mut at = Instant::now();
            if let Some(until) = *paused {
                at = at.max(until);
            }
            for (count, window) in self.rules {
                if let Some(i) = starts.len().checked_sub(*count) {
                    at = at.max(starts[i] + *window);
                }
            }
            starts.push_back(at);
            let most = self.rules.iter().map(|r| r.0).max().unwrap_or(0);
            while starts.len() > most {
                starts.pop_front();
            }
            at
        };
        tokio::time::sleep_until(at).await;
    }

    pub fn pause(&self, by: Duration) {
        let until = Instant::now() + by;
        let mut state = self.state.lock().unwrap();
        state.1 = Some(state.1.map_or(until, |t| t.max(until)));
    }
}

pub fn install_tls() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Fails only when another provider is already installed, which is just as good.
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// A client that never follows redirects, so keys only go to the host they are meant for.
pub fn client(stream: bool) -> Client {
    install_tls();
    let builder = Client::builder()
        .user_agent("charts/0.1")
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .pool_max_idle_per_host(2)
        .pool_idle_timeout(Duration::from_secs(30));
    let builder = if stream {
        builder.read_timeout(TIMEOUT)
    } else {
        builder.timeout(Duration::from_secs(25))
    };
    builder.build().expect("the HTTP client settings are valid")
}

pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_slice(&self.body).map_err(|e| ProviderError::Unexpected(e.to_string()))
    }
}

/// Sends until there is an answer that is neither "slow down" nor a server fault.
pub async fn send(limiter: &Limiter, request: RequestBuilder) -> Result<Answer> {
    let mut error = ProviderError::Busy;
    for attempt in 0..TRIES {
        if attempt > 0 {
            let base = Duration::from_millis(400 << attempt);
            tokio::time::sleep(base.mul_f64(0.5 + fastrand::f64())).await;
        }
        limiter.wait().await;
        let Some(request) = request.try_clone() else {
            return Err(ProviderError::Unexpected("request cannot be repeated".into()));
        };
        let response = match request.send().await {
            Ok(r) => r,
            Err(e) => {
                error = ProviderError::Unreachable(reason(&e));
                continue;
            }
        };
        let (status, headers) = (response.status(), response.headers().clone());
        if status == StatusCode::TOO_MANY_REQUESTS {
            limiter.pause(Duration::from_secs(3 << attempt));
            error = ProviderError::Busy;
            continue;
        }
        if status.is_server_error() {
            error = ProviderError::Unreachable(format!("status {}", status.as_u16()));
            continue;
        }
        match response.bytes().await {
            Ok(body) => {
                return Ok(Answer {
                    status,
                    headers,
                    body: body.into(),
                });
            }
            Err(e) => error = ProviderError::Unreachable(reason(&e)),
        }
    }
    Err(error)
}

/// A header value that debug output and HTTP/2 compression leave alone.
pub fn hidden(value: &str) -> Result<HeaderValue> {
    let mut value = HeaderValue::from_str(value).map_err(|_| {
        ProviderError::Denied("The keys contain characters that keys cannot have.".into())
    })?;
    value.set_sensitive(true);
    Ok(value)
}

/// reqwest's own text repeats the whole URL and hides the cause.
pub fn reason(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        return "timed out".into();
    }
    let mut cause: &dyn std::error::Error = e;
    while let Some(next) = cause.source() {
        cause = next;
    }
    cause.to_string()
}

pub struct Socket {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    heard: Instant,
    pinged: Instant,
}

impl Socket {
    pub async fn connect(url: &str) -> std::result::Result<Self, String> {
        install_tls();
        let config = WebSocketConfig::default()
            .read_buffer_size(16 * 1024)
            .max_message_size(Some(4 << 20));
        let connect = connect_async_with_config(url, Some(config), true);
        let (ws, _) = tokio::time::timeout(TIMEOUT, connect)
            .await
            .map_err(|_| "connect timed out".to_owned())?
            .map_err(|e| e.to_string())?;
        let now = Instant::now();
        Ok(Self {
            ws,
            heard: now,
            pinged: now,
        })
    }

    pub async fn send(&mut self, json: &serde_json::Value) -> std::result::Result<(), String> {
        self.push(Message::text(json.to_string())).await
    }

    async fn push(&mut self, message: Message) -> std::result::Result<(), String> {
        tokio::time::timeout(TIMEOUT, self.ws.send(message))
            .await
            .map_err(|_| "send timed out".to_owned())?
            .map_err(|e| e.to_string())
    }

    /// The next text message. Safe to drop and call again.
    pub async fn recv(&mut self) -> std::result::Result<String, String> {
        loop {
            let deadline = (self.pinged + PING_EVERY).min(self.heard + SILENCE);
            match tokio::time::timeout_at(deadline, self.ws.next()).await {
                Ok(Some(Ok(message))) => {
                    self.heard = Instant::now();
                    match message {
                        Message::Text(text) => return Ok(text.as_str().to_owned()),
                        Message::Close(frame) => {
                            return Err(frame.map_or_else(
                                || "closed by the server".to_owned(),
                                |f| format!("closed by the server: {} {}", u16::from(f.code), f.reason),
                            ));
                        }
                        _ => {}
                    }
                }
                Ok(Some(Err(e))) => return Err(e.to_string()),
                Ok(None) => return Err("connection ended".into()),
                Err(_) => {
                    let now = Instant::now();
                    if now >= self.heard + SILENCE {
                        return Err("no data".into());
                    }
                    self.pinged = now;
                    self.push(Message::Ping(Vec::new().into())).await?;
                }
            }
        }
    }

    pub async fn close(mut self) {
        let _ = tokio::time::timeout(Duration::from_secs(2), self.ws.close(None)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn no_window_ever_holds_too_many() {
        const MINUTE: Duration = Duration::from_secs(60);
        let limiter = Limiter::new(&[(190, MINUTE)]);
        let start = Instant::now();
        let mut starts = Vec::new();
        for _ in 0..500 {
            limiter.wait().await;
            starts.push(start.elapsed());
        }
        assert_eq!(starts[189], Duration::ZERO);
        for (a, b) in starts.iter().zip(&starts[190..]) {
            assert!(*b - *a >= MINUTE);
        }
        limiter.pause(Duration::from_secs(500));
        limiter.wait().await;
        assert!(start.elapsed() >= Duration::from_secs(500));
    }
}
