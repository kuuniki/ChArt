use std::{collections::HashMap, future::Future, pin::Pin, sync::Mutex, time::Duration};

use aes_gcm::aead::Generate;
use sha2::{Digest, Sha256};

use super::{
    Endpoint, PushError, PushMessage, PushSubscription, VapidKey, b64, encrypt,
    vapid::check_contact,
};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    /// `Retry-After` header as sent.
    pub retry_after: Option<String>,
    /// The start of the body; push services explain refusals there.
    pub body: String,
}

/// How requests leave the machine. An implementation must NOT follow redirects (that would
/// defeat the endpoint allowlist) and should time out after about 10 seconds.
pub trait Transport: Send + Sync {
    fn post(&self, request: Request) -> BoxFuture<'_, Result<Response, String>>;
    fn sleep(&self, duration: Duration) -> BoxFuture<'_, ()>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Urgency {
    VeryLow,
    Low,
    Normal,
    /// Wakes a sleeping phone.
    High,
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// How long the push service keeps trying to reach a device that is off.
    pub ttl: Duration,
    pub urgency: Urgency,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            ttl: Duration::from_secs(86_400),
            urgency: Urgency::High,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    /// The push service took it. Whether the device showed it cannot be known.
    Delivered,
    /// The device unsubscribed. Delete the subscription.
    Gone,
    /// Trying again will not help.
    Rejected { status: u16, reason: String },
    /// Still failing after all retries, or asked to wait long. Keep the firing and try later.
    Later { after: Duration, reason: String },
}

/// Result of sending one message to every device.
#[derive(Debug, Default)]
pub struct Report {
    pub delivered: usize,
    /// Delete these.
    pub gone: Vec<Endpoint>,
    pub failed: Vec<(Endpoint, Delivery)>,
}

const ATTEMPTS: u32 = 4;
/// Longer waits are handed back to the caller instead of blocking here.
const MAX_WAIT: Duration = Duration::from_secs(30);
/// Services allow 24 hours; Apple also dislikes tokens that change more than once an hour.
const TOKEN_LIFE: i64 = 12 * 3600;
const MAX_TTL: Duration = Duration::from_secs(28 * 86_400);

pub struct PushSender<T> {
    transport: T,
    key: VapidKey,
    contact: String,
    /// Authorization header and its expiry per push service.
    tokens: Mutex<HashMap<String, (String, i64)>>,
}

impl<T: Transport> PushSender<T> {
    /// `contact` is a `mailto:` or https address where push services can reach the operator.
    pub fn new(transport: T, key: VapidKey, contact: &str) -> Result<Self, PushError> {
        check_contact(contact)?;
        Ok(Self {
            transport,
            key,
            contact: contact.to_owned(),
            tokens: Mutex::default(),
        })
    }

    pub fn public_key(&self) -> &str {
        self.key.public_string()
    }

    /// Sends to all devices at once. `now` is unix seconds.
    pub async fn send_all(
        &self,
        subscriptions: &[PushSubscription],
        message: &PushMessage,
        options: Options,
        now: i64,
    ) -> Result<Report, PushError> {
        let sends = subscriptions
            .iter()
            .map(|s| self.send(s, message, options, now));
        let mut report = Report::default();
        for (s, result) in subscriptions
            .iter()
            .zip(futures_util::future::join_all(sends).await)
        {
            match result? {
                Delivery::Delivered => report.delivered += 1,
                Delivery::Gone => report.gone.push(s.endpoint.clone()),
                other => report.failed.push((s.endpoint.clone(), other)),
            }
        }
        Ok(report)
    }

    pub async fn send(
        &self,
        subscription: &PushSubscription,
        message: &PushMessage,
        options: Options,
        now: i64,
    ) -> Result<Delivery, PushError> {
        let request = Request {
            url: subscription.endpoint.as_str().to_owned(),
            headers: vec![
                (
                    "Authorization",
                    self.authorization(subscription.endpoint.origin(), now),
                ),
                ("Content-Encoding", "aes128gcm".into()),
                ("Content-Type", "application/octet-stream".into()),
                ("TTL", options.ttl.min(MAX_TTL).as_secs().to_string()),
                ("Urgency", options.urgency.as_str().into()),
                // A repeated send replaces the one still waiting for a sleeping device.
                ("Topic", b64(&Sha256::digest(message.tag.as_bytes())[..18])),
            ],
            body: encrypt(subscription, &message.to_payload()?)?,
        };

        let mut attempt = 1;
        loop {
            let (reason, asked) = match self.transport.post(request.clone()).await {
                Ok(r) => match r.status {
                    200..=299 => return Ok(Delivery::Delivered),
                    404 | 410 => return Ok(Delivery::Gone),
                    408 | 429 | 500..=599 => {
                        let asked = r
                            .retry_after
                            .and_then(|v| v.trim().parse().ok())
                            .map(Duration::from_secs);
                        (format!("HTTP {}", r.status), asked)
                    }
                    status => {
                        let reason = r
                            .body
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(200)
                            .collect();
                        return Ok(Delivery::Rejected { status, reason });
                    }
                },
                Err(reason) => (reason, None),
            };
            let wait = asked.unwrap_or_default().max(backoff(attempt));
            if attempt == ATTEMPTS || wait > MAX_WAIT {
                return Ok(Delivery::Later {
                    after: wait.max(Duration::from_secs(60)),
                    reason,
                });
            }
            self.transport.sleep(wait).await;
            attempt += 1;
        }
    }

    fn authorization(&self, origin: &str, now: i64) -> String {
        let mut tokens = self.tokens.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((header, expires)) = tokens.get(origin)
            && (now + 3600..=now + TOKEN_LIFE).contains(expires)
        {
            return header.clone();
        }
        let expires = now + TOKEN_LIFE;
        let header = self.key.authorization(origin, &self.contact, expires);
        tokens.insert(origin.to_owned(), (header.clone(), expires));
        header
    }
}

/// 1, 4, 16 seconds, plus up to a quarter so devices do not retry in step.
fn backoff(attempt: u32) -> Duration {
    let base = 1000 * 4u64.pow(attempt.min(4) - 1);
    let jitter = <[u8; 1]>::try_generate().map_or(0, |b| u64::from(b[0]));
    Duration::from_millis(base + base * jitter / 1024)
}

impl Urgency {
    fn as_str(self) -> &'static str {
        match self {
            Self::VeryLow => "very-low",
            Self::Low => "low",
            Self::Normal => "normal",
            Self::High => "high",
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use p256::SecretKey;

    use super::*;
    use crate::push::encrypt::decrypt;

    #[derive(Default)]
    struct Fake {
        answers: Mutex<VecDeque<Result<Response, String>>>,
        sent: Mutex<Vec<Request>>,
        slept: Mutex<Vec<Duration>>,
    }

    impl Transport for Fake {
        fn post(&self, request: Request) -> BoxFuture<'_, Result<Response, String>> {
            self.sent.lock().unwrap().push(request);
            let answer = self
                .answers
                .lock()
                .unwrap()
                .pop_front()
                .expect("an unexpected request");
            Box::pin(async { answer })
        }
        fn sleep(&self, duration: Duration) -> BoxFuture<'_, ()> {
            self.slept.lock().unwrap().push(duration);
            Box::pin(async {})
        }
    }

    fn status(status: u16) -> Result<Response, String> {
        Ok(Response {
            status,
            ..Response::default()
        })
    }

    fn wait(status: u16, retry_after: &str) -> Result<Response, String> {
        Ok(Response {
            status,
            retry_after: Some(retry_after.into()),
            ..Response::default()
        })
    }

    fn sender(answers: impl IntoIterator<Item = Result<Response, String>>) -> PushSender<Fake> {
        let fake = Fake {
            answers: Mutex::new(answers.into_iter().collect()),
            ..Fake::default()
        };
        PushSender::new(fake, VapidKey::generate().unwrap(), "mailto:a@b.example").unwrap()
    }

    fn device(url: &str) -> (PushSubscription, SecretKey) {
        let key = SecretKey::try_generate().unwrap();
        let s = PushSubscription::new(url, &b64(key.public_key().to_sec1_bytes()), &b64([7; 16]))
            .unwrap();
        (s, key)
    }

    fn message() -> PushMessage {
        PushMessage {
            tag: "a:1".into(),
            title: "BTC".into(),
            body: "up".into(),
            url: "/".into(),
            at: 5,
        }
    }

    const NOW: i64 = 1_800_000_000;

    #[tokio::test]
    async fn request_has_what_push_services_demand() {
        let s = sender([status(201), status(201)]);
        let (device, key) = device("https://web.push.apple.com/abc");
        let sent = s
            .send(&device, &message(), Options::default(), NOW)
            .await
            .unwrap();
        assert_eq!(sent, Delivery::Delivered);
        s.send(&device, &message(), Options::default(), NOW + 60)
            .await
            .unwrap();

        let requests = s.transport.sent.lock().unwrap();
        let header = |i: usize, name| {
            requests[i]
                .headers
                .iter()
                .find(|h| h.0 == name)
                .unwrap()
                .1
                .clone()
        };
        assert_eq!(requests[0].url, "https://web.push.apple.com/abc");
        assert_eq!(header(0, "TTL"), "86400");
        assert_eq!(header(0, "Urgency"), "high");
        assert_eq!(header(0, "Content-Encoding"), "aes128gcm");
        let topic = header(0, "Topic");
        assert!(
            topic.len() <= 32
                && topic
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
        );
        assert_eq!(topic, header(1, "Topic"));
        assert_eq!(
            header(0, "Authorization"),
            header(1, "Authorization"),
            "tokens are reused"
        );
        assert_ne!(requests[0].body, requests[1].body);
        let json: serde_json::Value =
            serde_json::from_slice(&decrypt(&requests[0].body, &key, &[7; 16])).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"tag":"a:1","title":"BTC","body":"up","url":"/","at":5})
        );
    }

    #[tokio::test]
    async fn retries_then_gives_the_firing_back() {
        let (device, _) = device("https://fcm.googleapis.com/fcm/send/x");
        let s = sender([
            Err("timeout".into()),
            wait(429, "7"),
            status(503),
            status(201),
        ]);
        assert_eq!(
            s.send(&device, &message(), Options::default(), NOW)
                .await
                .unwrap(),
            Delivery::Delivered
        );
        let slept = s.transport.slept.lock().unwrap().clone();
        assert_eq!(
            slept.iter().map(Duration::as_secs).collect::<Vec<_>>()[..2],
            [1, 7]
        );
        assert!((16..=20).contains(&slept[2].as_secs()));

        let s = sender([status(500), status(500), status(500), status(500)]);
        let d = s
            .send(&device, &message(), Options::default(), NOW)
            .await
            .unwrap();
        assert!(matches!(d, Delivery::Later { reason, .. } if reason == "HTTP 500"));

        let s = sender([wait(429, "3600")]);
        let d = s
            .send(&device, &message(), Options::default(), NOW)
            .await
            .unwrap();
        assert!(matches!(d, Delivery::Later { after, .. } if after.as_secs() == 3600));
    }

    #[tokio::test]
    async fn dead_devices_are_reported_and_refusals_are_not_retried() {
        let urls =
            ["a", "b", "c", "d"].map(|x| device(&format!("https://web.push.apple.com/{x}")).0);
        let refused = Ok(Response {
            status: 403,
            body: "BadJwtToken\n".into(),
            retry_after: None,
        });
        let s = sender([status(410), status(201), refused, status(302)]);
        let report = s
            .send_all(&urls, &message(), Options::default(), NOW)
            .await
            .unwrap();
        assert_eq!(report.delivered, 1);
        assert_eq!(report.gone, [urls[0].endpoint.clone()]);
        assert_eq!(
            report
                .failed
                .iter()
                .map(|f| f.1.clone())
                .collect::<Vec<_>>(),
            [
                Delivery::Rejected {
                    status: 403,
                    reason: "BadJwtToken".into()
                },
                Delivery::Rejected {
                    status: 302,
                    reason: String::new()
                },
            ]
        );
    }

    #[test]
    fn tokens_are_renewed_before_they_expire_and_per_service() {
        let s = sender([]);
        let first = s.authorization("https://web.push.apple.com", NOW);
        assert_ne!(first, s.authorization("https://fcm.googleapis.com", NOW));
        assert_eq!(
            first,
            s.authorization("https://web.push.apple.com", NOW + 10 * 3600)
        );
        assert_ne!(
            first,
            s.authorization("https://web.push.apple.com", NOW + 11 * 3600 + 1)
        );
    }
}
