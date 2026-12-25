//! Shared REST client behaviour: rate limiting, retries, and errors in our own terms.

use std::time::Duration;

use reqwest::{
    Client, RequestBuilder, Response, StatusCode,
    header::{self, HeaderName, HeaderValue},
};
use serde::de::DeserializeOwned;

use super::{ProviderError, Result, limiter::Limiter, socket::install_tls};

const TRIES: u32 = 3;

pub struct Http {
    client: Client,
    /// For answers without an end: it gives up on silence instead of on total time.
    streaming: Client,
    limiter: Limiter,
}

pub struct Answer {
    pub status: StatusCode,
    /// Where the answer sends us instead. Following it is up to the caller.
    pub location: Option<String>,
    /// How long the server wants to be left alone.
    pub retry_after: Option<Duration>,
    pub body: Vec<u8>,
}

impl Answer {
    pub fn json<T: DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_slice(&self.body).map_err(|e| ProviderError::Unexpected(e.to_string()))
    }
}

type Headers = [(HeaderName, HeaderValue)];

/// A header value that debug output and HTTP/2 compression leave alone.
pub fn hidden(value: &str) -> Result<HeaderValue> {
    let mut value = HeaderValue::from_str(value).map_err(|_| {
        ProviderError::Denied("The keys contain characters that keys cannot have.".into())
    })?;
    value.set_sensitive(true);
    Ok(value)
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
        let build = || {
            Client::builder()
                .user_agent(concat!("wickit/", env!("CARGO_PKG_VERSION")))
                // Keys only go to the host they are meant for.
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .pool_max_idle_per_host(2)
                .pool_idle_timeout(Duration::from_secs(30))
        };
        let valid = "the HTTP client settings are valid";
        Self {
            client: build()
                .timeout(Duration::from_secs(25))
                .build()
                .expect(valid),
            streaming: build()
                .read_timeout(Duration::from_secs(15))
                .build()
                .expect(valid),
            limiter,
        }
    }

    /// Opens an endless answer. No retries: the caller has its own.
    pub async fn stream(
        &self,
        url: &str,
        query: &[(&str, String)],
        headers: &Headers,
    ) -> std::result::Result<Response, reqwest::Error> {
        let request = self.streaming.get(url).query(query);
        with(request, headers).send().await
    }

    /// Asks until there is an answer that is neither "slow down" nor a server fault.
    pub async fn send(
        &self,
        url: &str,
        query: &[(&str, &str)],
        headers: &Headers,
    ) -> Result<Answer> {
        let mut error = ProviderError::Busy;
        for attempt in 0..TRIES {
            pause(attempt).await;
            match self.ask(url, query, headers).await {
                Ok(answer) => return Ok(answer),
                Err(e) => error = e,
            }
        }
        Err(error)
    }

    async fn ask(&self, url: &str, query: &[(&str, &str)], headers: &Headers) -> Result<Answer> {
        self.turn().await;
        let request = self.client.get(url).query(query);
        self.heed(with(request, headers)).await
    }

    /// Sends and tells a fault apart from an answer. Call [`Self::turn`] first.
    async fn heed(&self, request: RequestBuilder) -> Result<Answer> {
        let answer = read(request).await?;
        if answer.status == StatusCode::TOO_MANY_REQUESTS {
            self.limiter.pause(Duration::from_secs(2));
            return Err(ProviderError::Busy);
        }
        if answer.status.is_server_error() {
            let why = format!("status {}", answer.status.as_u16());
            return Err(ProviderError::Unreachable(why));
        }
        Ok(answer)
    }

    /// Waits until the next request may leave.
    pub async fn turn(&self) {
        self.limiter.wait().await;
    }

    /// One try that hands back every status, for a caller that reads refusals itself. Call
    /// [`Self::turn`] first.
    pub async fn once(
        &self,
        url: &str,
        query: &[(&str, &str)],
        headers: &Headers,
    ) -> Result<Answer> {
        let request = self.client.get(url).query(query);
        read(with(request, headers)).await
    }

    pub async fn get<B: DeserializeOwned, T>(
        &self,
        url: &str,
        query: &[(&str, &str)],
        judge: impl Fn(B) -> Verdict<T>,
    ) -> Result<T> {
        let request = self.client.get(url).query(query);
        self.judged(request, 1, judge).await
    }

    /// Like [`Self::get`], for a question sent as JSON. A source that weighs its requests
    /// has each try take `turns` turns.
    pub async fn post<B: DeserializeOwned, T>(
        &self,
        url: &str,
        body: &serde_json::Value,
        turns: u32,
        judge: impl Fn(B) -> Verdict<T>,
    ) -> Result<T> {
        let request = self.client.post(url).json(body);
        self.judged(request, turns, judge).await
    }

    async fn judged<B: DeserializeOwned, T>(
        &self,
        request: RequestBuilder,
        turns: u32,
        judge: impl Fn(B) -> Verdict<T>,
    ) -> Result<T> {
        let mut error = ProviderError::Busy;
        for attempt in 0..TRIES {
            pause(attempt).await;
            for _ in 0..turns {
                self.turn().await;
            }
            let again = request.try_clone().expect("the body is not a stream");
            let answer = match self.heed(again).await {
                Ok(answer) => answer,
                Err(e) => {
                    error = e;
                    continue;
                }
            };
            if answer.status == StatusCode::NOT_FOUND {
                return Err(ProviderError::UnknownSymbol);
            }
            if !answer.status.is_success() {
                let why = format!("status {}", answer.status.as_u16());
                return Err(ProviderError::Unexpected(why));
            }
            let body: B = answer.json()?;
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

async fn read(request: RequestBuilder) -> Result<Answer> {
    let unreachable = |e| ProviderError::Unreachable(reason(&e));
    let response = request.send().await.map_err(unreachable)?;
    let status = response.status();
    let text = |name| response.headers().get(name).and_then(|v| v.to_str().ok());
    let location = text(header::LOCATION).map(str::to_owned);
    let retry_after = text(header::RETRY_AFTER)
        .and_then(|v| v.parse().ok())
        .map(Duration::from_secs);
    let body = response.bytes().await.map_err(unreachable)?.into();
    Ok(Answer {
        status,
        location,
        retry_after,
        body,
    })
}

fn with(request: RequestBuilder, headers: &Headers) -> RequestBuilder {
    headers
        .iter()
        .fold(request, |r, (name, value)| r.header(name, value.clone()))
}

pub async fn pause(attempt: u32) {
    if attempt > 0 {
        let base = Duration::from_millis(400 << attempt);
        tokio::time::sleep(base.mul_f64(0.5 + fastrand::f64())).await;
    }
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
