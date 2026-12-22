//! Who is asking, and whether a browser request really comes from our own page.

use std::sync::Arc;

use axum::http::{HeaderMap, HeaderName, header};
use serde::Serialize;

use crate::store::Store;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Identity {
    pub login: String,
    pub name: String,
}

/// A way to log in. Swap this to support something other than Tailscale.
pub trait Auth: Send + Sync {
    fn identify(&self, headers: &HeaderMap) -> Option<Identity>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Tailscale,
    Open,
}

impl Mode {
    pub fn build(self) -> Arc<dyn Auth> {
        match self {
            Self::Tailscale => Arc::new(Tailscale),
            Self::Open => Arc::new(Open),
        }
    }
}

/// Trusts the headers Tailscale Serve sets. It removes copies sent by clients, so this holds as
/// long as nothing else can reach the port.
struct Tailscale;

const LOGIN: HeaderName = HeaderName::from_static("tailscale-user-login");
const NAME: HeaderName = HeaderName::from_static("tailscale-user-name");

impl Auth for Tailscale {
    fn identify(&self, headers: &HeaderMap) -> Option<Identity> {
        // Two values would mean that someone got a header past Serve.
        let mut logins = headers.get_all(LOGIN).iter();
        let (Some(login), None) = (logins.next(), logins.next()) else {
            return None;
        };
        let login = login.to_str().ok()?.trim().to_owned();
        if login.is_empty() {
            return None;
        }
        let name = headers
            .get(NAME)
            .map(|v| decode_words(&String::from_utf8_lossy(v.as_bytes())))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| login.clone());
        Some(Identity { login, name })
    }
}

/// Development only: everyone is the owner.
struct Open;

impl Auth for Open {
    fn identify(&self, _: &HeaderMap) -> Option<Identity> {
        Some(Identity {
            login: "local".into(),
            name: "Local".into(),
        })
    }
}

/// Serve sends names outside ASCII as RFC 2047 words, e.g. `=?utf-8?q?Ferris_B=C3=BCller?=`.
fn decode_words(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find("=?") {
        let word = &rest[start + 2..];
        let mut parts = word.splitn(3, '?');
        let decoded = match (parts.next(), parts.next(), parts.next()) {
            (Some(charset), Some(encoding), Some(tail))
                if charset.eq_ignore_ascii_case("utf-8") && encoding.eq_ignore_ascii_case("q") =>
            {
                tail.split_once("?=")
                    .map(|(text, after)| (decode_q(text), after))
            }
            _ => None,
        };
        let Some((text, after)) = decoded else { break };
        let before = &rest[..start];
        // Space between two encoded words is not part of the text.
        if !(before.trim().is_empty() && !out.is_empty()) {
            out.push_str(before);
        }
        out.push_str(&text);
        rest = after;
    }
    out.push_str(rest);
    out.trim().to_owned()
}

fn decode_q(s: &str) -> String {
    let mut bytes = Vec::new();
    let mut i = 0;
    let raw = s.as_bytes();
    while i < raw.len() {
        let hex = raw
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (raw[i], hex) {
            (b'=', Some(b)) => {
                bytes.push(b);
                i += 3;
                continue;
            }
            (b'_', _) => bytes.push(b' '),
            (b, _) => bytes.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// The first login to arrive owns the installation. Returns whether `login` is the owner.
pub async fn owns(store: &Arc<Store>, login: &str) -> rusqlite::Result<bool> {
    let login = login.to_owned();
    store
        .call(move |s| Ok(s.claim_meta("owner", &login)? == login))
        .await
}

/// Whether the page that sent this request was served by us.
pub fn same_origin(headers: &HeaderMap) -> bool {
    let text = |name: HeaderName| headers.get(name).and_then(|v| v.to_str().ok());
    let Some(origin) = text(header::ORIGIN) else {
        return false;
    };
    let Some((scheme, origin)) = origin.split_once("://") else {
        return false;
    };
    let default_port = if scheme == "https" { ":443" } else { ":80" };
    let plain = |host: &str| {
        let host = host.trim().to_ascii_lowercase();
        host.strip_suffix(default_port)
            .map_or(host.clone(), str::to_owned)
    };
    let origin = plain(origin);
    let forwarded = HeaderName::from_static("x-forwarded-host");
    !origin.is_empty()
        && [text(header::HOST), text(forwarded)]
            .into_iter()
            .flatten()
            .any(|host| plain(host) == origin)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (k, v) in pairs {
            map.append(*k, v.parse().unwrap());
        }
        map
    }

    #[test]
    fn tailscale_needs_exactly_one_login() {
        let id = |pairs: &[(&'static str, &str)]| Tailscale.identify(&headers(pairs));
        assert_eq!(id(&[]), None);
        assert_eq!(id(&[("tailscale-user-login", " ")]), None);
        let me = id(&[
            ("tailscale-user-login", "a@example.com"),
            ("tailscale-user-name", "=?utf-8?q?Ferris_B=C3=BCller?="),
        ])
        .unwrap();
        assert_eq!(
            (me.login.as_str(), me.name.as_str()),
            ("a@example.com", "Ferris Büller")
        );
        assert_eq!(
            id(&[
                ("tailscale-user-login", "a@example.com"),
                ("tailscale-user-login", "b@example.com")
            ]),
            None
        );
    }

    #[test]
    fn names_that_are_not_encoded_stay() {
        assert_eq!(decode_words("Ada Lovelace"), "Ada Lovelace");
        assert_eq!(decode_words("=?broken"), "=?broken");
        assert_eq!(decode_words("=?utf-8?q?a?= =?utf-8?q?b?="), "ab");
        assert_eq!(decode_words("=?utf-8?q?=ZZ=?="), "=ZZ=");
    }

    #[test]
    fn origin_must_match_the_host() {
        let ok = |pairs: &[(&'static str, &str)]| same_origin(&headers(pairs));
        let page = ("origin", "https://wick.tail1.ts.net");
        assert!(ok(&[page, ("host", "wick.tail1.ts.net")]));
        assert!(ok(&[page, ("host", "WICK.tail1.ts.net:443")]));
        assert!(ok(&[
            page,
            ("host", "127.0.0.1:8480"),
            ("x-forwarded-host", "wick.tail1.ts.net")
        ]));
        assert!(ok(&[
            ("origin", "http://localhost:5173"),
            ("host", "localhost:5173")
        ]));
        assert!(!ok(&[page, ("host", "127.0.0.1:8480")]));
        assert!(!ok(&[
            ("origin", "http://localhost:9999"),
            ("host", "localhost:8480")
        ]));
        assert!(!ok(&[
            ("origin", "https://wick.tail1.ts.net.evil.com"),
            ("host", "wick.tail1.ts.net")
        ]));
        assert!(!ok(&[("origin", "null"), ("host", "wick.tail1.ts.net")]));
        assert!(!ok(&[("host", "wick.tail1.ts.net")]));
    }

    #[tokio::test]
    async fn the_first_login_owns_it() {
        let store = Arc::new(Store::in_memory().unwrap());
        assert!(owns(&store, "a@example.com").await.unwrap());
        assert!(!owns(&store, "b@example.com").await.unwrap());
        assert!(owns(&store, "a@example.com").await.unwrap());
    }
}
