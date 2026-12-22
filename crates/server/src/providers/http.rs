//! Shared REST client behaviour: rate limiting, retries, and errors in our own terms.

use std::time::Duration;

use reqwest::{Client, StatusCode};
use serde::de::DeserializeOwned;

use super::{ProviderError, Result, limiter::Limiter, socket::install_tls};

const TRIES: u32 = 3;

pub struct Http {
    client: Client,
    limiter: Limiter,
}

/// What a body means, decided by the provider.
pub enum Verdict<T> {
    Done(T),
    /// Rate limited in the body rather than by status.
    Slow,
    Fail(ProviderError),
}

impl Http {
    pub fn new(limiter: Limiter) -> Self {
        install_tls();
        let client = Client::builder()
            .user_agent(concat!("wickline/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(25))
            .pool_max_idle_per_host(2)
            .pool_idle_timeout(Duration::from_secs(30))
            .build()
            .expect("the HTTP client settings are valid");
        Self { client, limiter }
    }

    pub async fn get<B: DeserializeOwned, T>(
        &self,
        url: &str,
        query: &[(&str, &str)],
        judge: impl Fn(B) -> Verdict<T>,
    ) -> Result<T> {
        let mut error = ProviderError::Busy;
        for attempt in 0..TRIES {
            if attempt > 0 {
                let base = Duration::from_millis(400 << attempt);
                tokio::time::sleep(base.mul_f64(0.5 + fastrand::f64())).await;
            }
            self.limiter.wait().await;
            let response = match self.client.get(url).query(query).send().await {
                Ok(r) => r,
                Err(e) => {
                    error = ProviderError::Unreachable(reason(&e));
                    continue;
                }
            };
            let status = response.status();
            if status == StatusCode::TOO_MANY_REQUESTS {
                self.limiter.pause(Duration::from_secs(2));
                error = ProviderError::Busy;
                continue;
            }
            if status == StatusCode::NOT_FOUND {
                return Err(ProviderError::UnknownSymbol);
            }
            if status.is_server_error() {
                error = ProviderError::Unreachable(format!("status {}", status.as_u16()));
                continue;
            }
            if !status.is_success() {
                return Err(ProviderError::Unexpected(format!(
                    "status {}",
                    status.as_u16()
                )));
            }
            let bytes = match response.bytes().await {
                Ok(b) => b,
                Err(e) => {
                    error = ProviderError::Unreachable(reason(&e));
                    continue;
                }
            };
            let body: B = serde_json::from_slice(&bytes)
                .map_err(|e| ProviderError::Unexpected(e.to_string()))?;
            match judge(body) {
                Verdict::Done(value) => return Ok(value),
                Verdict::Fail(e) => return Err(e),
                Verdict::Slow => {
                    self.limiter.pause(Duration::from_secs(3));
                    error = ProviderError::Busy;
                }
            }
        }
        Err(error)
    }
}

/// reqwest's own text repeats the whole URL and hides the cause.
fn reason(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        return "timed out".into();
    }
    let mut cause: &dyn std::error::Error = e;
    while let Some(next) = cause.source() {
        cause = next;
    }
    cause.to_string()
}
