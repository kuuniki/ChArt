//! Shared plumbing for the exchange websockets.

use std::{collections::BTreeSet, future::Future, sync::Once, time::Duration};

use futures_util::{SinkExt, StreamExt};
use tokio::{
    net::TcpStream,
    sync::{mpsc, watch},
    time::Instant,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};

use super::{LiveEvent, State, Sub};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// A connection that lasted this long earns a quick first retry.
const STABLE: Duration = Duration::from_secs(60);
const PING_EVERY: Duration = Duration::from_secs(15);
/// A pong is due after every ping, so this much silence means the line is dead.
const SILENCE: Duration = Duration::from_secs(40);

/// ring instead of aws-lc: smaller, and it needs no extra build tools.
#[allow(deprecated)]
pub fn install_tls() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        // Fails only when another provider is already installed, which is just as good.
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

/// Exponential with full jitter in the upper half, so many clients do not return in step.
#[derive(Debug, Clone)]
pub struct Backoff {
    first: Duration,
    max: Duration,
    failures: u32,
}

impl Backoff {
    pub fn new(first: Duration, max: Duration) -> Self {
        Self {
            first,
            max,
            failures: 0,
        }
    }

    pub fn reset(&mut self) {
        self.failures = 0;
    }

    /// True once retrying has gone on long enough to call the feed down.
    pub fn is_down(&self) -> bool {
        self.failures >= 3
    }

    pub fn delay(&mut self) -> Duration {
        let full = self
            .first
            .saturating_mul(1 << self.failures.min(16))
            .min(self.max);
        self.failures += 1;
        full.mul_f64(0.5 + fastrand::f64() / 2.0)
    }
}

/// Why a session ended.
pub enum End {
    /// We are shutting down.
    Stop,
    /// Nobody wants anything any more.
    Idle,
    Lost(String),
}

/// Runs `session` over and over: connects when something is wanted, retries with backoff when the
/// line drops, and reports the state. `url` may hold several addresses separated by commas: the next
/// one is tried when one cannot be connected to.
pub async fn keep_connected<F, Fut>(
    id: &'static str,
    url: &str,
    mut backoff: Backoff,
    mut wanted: watch::Receiver<BTreeSet<Sub>>,
    out: mpsc::Sender<LiveEvent>,
    session: F,
) where
    F: Fn(Socket, watch::Receiver<BTreeSet<Sub>>, mpsc::Sender<LiveEvent>) -> Fut,
    Fut: Future<Output = End>,
{
    let trying = |backoff: &Backoff| {
        if backoff.is_down() {
            State::Down
        } else {
            State::Connecting
        }
    };
    let urls: Vec<&str> = url.split(',').map(str::trim).collect();
    let mut at = 0;
    loop {
        if wanted.wait_for(|w| !w.is_empty()).await.is_err() {
            return;
        }
        let state = trying(&backoff);
        if out.send(LiveEvent::Status { state }).await.is_err() {
            return;
        }
        let started = Instant::now();
        let end = match Socket::connect(urls[at]).await {
            Ok(socket) => session(socket, wanted.clone(), out.clone()).await,
            Err(e) => {
                at = (at + 1) % urls.len();
                End::Lost(e)
            }
        };
        let (state, wait) = match end {
            End::Stop => return,
            End::Idle => {
                backoff.reset();
                (State::Idle, Duration::ZERO)
            }
            End::Lost(why) => {
                if started.elapsed() > STABLE {
                    backoff.reset();
                }
                let wait = backoff.delay();
                tracing::warn!(
                    provider = id,
                    reason = %why,
                    retry_ms = wait.as_millis() as u64,
                    "feed lost"
                );
                (trying(&backoff), wait)
            }
        };
        if out.send(LiveEvent::Status { state }).await.is_err() {
            return;
        }
        tokio::time::sleep(wait).await;
    }
}

pub struct Socket {
    ws: WebSocketStream<MaybeTlsStream<TcpStream>>,
    heard: Instant,
    pinged: Instant,
}

impl Socket {
    pub async fn connect(url: &str) -> Result<Self, String> {
        install_tls();
        let config = WebSocketConfig::default()
            .read_buffer_size(16 * 1024)
            .max_message_size(Some(4 << 20));
        let connect = connect_async_with_config(url, Some(config), true);
        let (ws, _) = tokio::time::timeout(CONNECT_TIMEOUT, connect)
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

    pub async fn send(&mut self, json: &serde_json::Value) -> Result<(), String> {
        self.push(Message::text(json.to_string())).await
    }

    async fn push(&mut self, message: Message) -> Result<(), String> {
        tokio::time::timeout(CONNECT_TIMEOUT, self.ws.send(message))
            .await
            .map_err(|_| "send timed out".to_owned())?
            .map_err(|e| e.to_string())
    }

    /// The next text message. Safe to drop and call again.
    pub async fn recv(&mut self) -> Result<String, String> {
        loop {
            let deadline = (self.pinged + PING_EVERY).min(self.heard + SILENCE);
            match tokio::time::timeout_at(deadline, self.ws.next()).await {
                Ok(Some(Ok(message))) => {
                    self.heard = Instant::now();
                    match message {
                        Message::Text(text) => return Ok(text.as_str().to_owned()),
                        Message::Close(frame) => {
                            let why = frame.map_or_else(String::new, |f| {
                                format!(": {} {}", u16::from(f.code), f.reason)
                            });
                            return Err(format!("closed by the exchange{why}"));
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

    #[test]
    fn backoff_grows_with_jitter_and_resets() {
        let mut b = Backoff::new(Duration::from_secs(1), Duration::from_secs(60));
        for full in [1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 60.0, 60.0] {
            let got = b.delay().as_secs_f64();
            assert!((full / 2.0..=full).contains(&got), "{got} for {full}");
        }
        assert!(b.is_down());
        b.reset();
        assert!(b.delay() <= Duration::from_secs(1) && !b.is_down());
    }
}
