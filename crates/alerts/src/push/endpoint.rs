use p256::PublicKey;
use serde::{Deserialize, Serialize};
use url::{Host, Url};

use super::{PushError, b64, unb64};

/// Exact hosts, and parent domains that push services use for sharded hosts.
const HOSTS: [&str; 3] = [
    "fcm.googleapis.com",
    "web.push.apple.com",
    "updates.push.services.mozilla.com",
];
const PARENTS: [&str; 3] = [
    ".push.apple.com",
    ".push.services.mozilla.com",
    ".notify.windows.com",
];

/// A push URL that is known to point at Apple, Google, Mozilla or Windows.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Endpoint {
    url: String,
    origin: String,
}

impl Endpoint {
    pub fn parse(text: &str) -> Result<Self, PushError> {
        if text.len() > 2048 {
            return Err(PushError::Endpoint);
        }
        let url = Url::parse(text).map_err(|_| PushError::Endpoint)?;
        let Some(Host::Domain(host)) = url.host() else {
            return Err(PushError::Endpoint);
        };
        let known = HOSTS.contains(&host) || PARENTS.iter().any(|p| host.ends_with(p));
        let plain = url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none();
        if !known || !plain {
            return Err(PushError::Endpoint);
        }
        // Keep the parsed form, so nothing downstream can read the text differently.
        Ok(Self {
            origin: format!("https://{host}"),
            url: url.into(),
        })
    }

    pub fn as_str(&self) -> &str {
        &self.url
    }

    /// `https://host`, the audience of a VAPID token.
    pub fn origin(&self) -> &str {
        &self.origin
    }
}

impl TryFrom<String> for Endpoint {
    type Error = PushError;
    fn try_from(text: String) -> Result<Self, PushError> {
        Self::parse(&text)
    }
}

impl From<Endpoint> for String {
    fn from(endpoint: Endpoint) -> String {
        endpoint.url
    }
}

/// What `PushSubscription.toJSON()` gives in the browser. Reading one from JSON validates it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Raw", into = "Raw")]
pub struct PushSubscription {
    pub endpoint: Endpoint,
    pub(super) key: PublicKey,
    pub(super) auth: [u8; 16],
}

#[derive(Serialize, Deserialize)]
struct Raw {
    endpoint: String,
    keys: RawKeys,
}

#[derive(Serialize, Deserialize)]
struct RawKeys {
    p256dh: String,
    auth: String,
}

impl PushSubscription {
    pub fn new(endpoint: &str, p256dh: &str, auth: &str) -> Result<Self, PushError> {
        let endpoint = Endpoint::parse(endpoint)?;
        let key = unb64(p256dh)
            .filter(|k| k.len() == 65)
            .and_then(|k| PublicKey::from_sec1_bytes(&k).ok())
            .ok_or(PushError::SubscriptionKeys)?;
        let auth = unb64(auth)
            .and_then(|a| a.try_into().ok())
            .ok_or(PushError::SubscriptionKeys)?;
        Ok(Self {
            endpoint,
            key,
            auth,
        })
    }
}

impl TryFrom<Raw> for PushSubscription {
    type Error = PushError;
    fn try_from(raw: Raw) -> Result<Self, PushError> {
        Self::new(&raw.endpoint, &raw.keys.p256dh, &raw.keys.auth)
    }
}

impl From<PushSubscription> for Raw {
    fn from(s: PushSubscription) -> Raw {
        Raw {
            endpoint: s.endpoint.into(),
            keys: RawKeys {
                p256dh: b64(s.key.to_sec1_bytes()),
                auth: b64(s.auth),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_services_pass() {
        for url in [
            "https://web.push.apple.com/QGuM",
            "https://fcm.googleapis.com/fcm/send/abc:def",
            "https://updates.push.services.mozilla.com/wpush/v2/gAAA",
            "https://wns2-par02p.notify.windows.com/w/?token=BQY%3d",
            "https://FCM.googleapis.com:443/x",
        ] {
            assert!(Endpoint::parse(url).is_ok(), "{url}");
        }
        let e = Endpoint::parse("https://web.push.apple.com/a/b?c=d").unwrap();
        assert_eq!(e.origin(), "https://web.push.apple.com");
    }

    #[test]
    fn everything_else_is_refused() {
        for url in [
            "http://web.push.apple.com/x",
            "https://web.push.apple.com:8443/x",
            "https://user@web.push.apple.com/x",
            "https://web.push.apple.com@127.0.0.1/x",
            "https://127.0.0.1/web.push.apple.com",
            "https://[::1]/x",
            "https://localhost/x",
            "https://evilpush.apple.com/x",
            "https://notify.windows.com.evil.example/x",
            "https://evilnotify.windows.com/x",
            "https://fcm.googleapis.com.evil.example/x",
            "https://storage.googleapis.com/x",
            "https://fcm.googleapis.com\\@evil.example/x#",
            "https://evil.example\\.push.apple.com/x",
            "https://fcm.googleapis.com./x",
            "https://fcm.googleapis.com/x#frag",
            "file:///etc/passwd",
            "",
        ] {
            assert!(Endpoint::parse(url).is_err(), "{url}");
        }
        assert!(
            Endpoint::parse(&format!("https://fcm.googleapis.com/{}", "a".repeat(2048))).is_err()
        );
        assert!(serde_json::from_str::<Endpoint>("\"https://10.0.0.1/\"").is_err());
    }
}
