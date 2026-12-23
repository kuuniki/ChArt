use std::time::Duration;

use super::{BoxFuture, Request, Response, Transport};

/// Sends over HTTPS with rustls. Needs a tokio runtime.
pub struct ReqwestTransport(reqwest::Client);

impl ReqwestTransport {
    pub fn new() -> Result<Self, reqwest::Error> {
        reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()
            .map(Self)
    }
}

impl Transport for ReqwestTransport {
    fn post(&self, request: Request) -> BoxFuture<'_, Result<Response, String>> {
        Box::pin(async move {
            let mut builder = self.0.post(request.url).body(request.body);
            for (name, value) in request.headers {
                builder = builder.header(name, value);
            }
            // The URL is a device's secret address, so keep it out of messages and logs.
            let plain = |e: reqwest::Error| e.without_url().to_string();
            let mut answer = builder.send().await.map_err(plain)?;
            let retry_after = answer
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned);
            let status = answer.status().as_u16();
            let mut body = Vec::new();
            if status >= 300 {
                while body.len() < 512 {
                    let Ok(Some(chunk)) = answer.chunk().await else {
                        break;
                    };
                    body.extend_from_slice(&chunk);
                }
                body.truncate(512);
            }
            Ok(Response {
                status,
                retry_after,
                body: String::from_utf8_lossy(&body).into_owned(),
            })
        })
    }

    fn sleep(&self, duration: Duration) -> BoxFuture<'_, ()> {
        Box::pin(tokio::time::sleep(duration))
    }
}
