use serde_json::json;
use url::Url;

use super::{MAX_PLAINTEXT, PushError};
use crate::Firing;

#[derive(Debug, Clone, PartialEq)]
pub struct PushMessage {
    /// Notifications with the same tag replace each other on the device.
    pub tag: String,
    pub title: String,
    pub body: String,
    /// Path in the app to open on tap.
    pub path: String,
}

impl PushMessage {
    /// Tapping opens `/?symbol=…&tf=…&alert=…`.
    pub fn from_firing(firing: &Firing) -> Self {
        let path = url::form_urlencoded::Serializer::new(String::from("/?"))
            .append_pair("symbol", &firing.series.symbol)
            .append_pair("tf", &firing.series.tf)
            .append_pair("alert", &firing.alert_id)
            .finish();
        Self {
            tag: firing.id.clone(),
            title: firing.title.clone(),
            body: firing.body.clone(),
            path,
        }
    }

    /// A declarative push message (W3C Push API): iOS 18.4 and later shows it without running any
    /// of our code, other browsers hand it to the service worker. `site` is the address that the
    /// device uses for the app, because the link has to be absolute.
    /// Shortens the body until everything fits in one message.
    pub(super) fn to_payload(&self, site: &Url) -> Result<Vec<u8>, PushError> {
        let navigate = site.join(&self.path).map_err(|_| PushError::Site)?;
        if navigate.origin() != site.origin() {
            return Err(PushError::Site);
        }
        let mut body = self.body.clone();
        loop {
            let message = json!({
                "web_push": 8030,
                "notification": {
                    "title": self.title,
                    "body": body,
                    "navigate": navigate.as_str(),
                    "tag": self.tag,
                    "lang": "en",
                    "silent": false,
                },
            });
            let json = message.to_string().into_bytes();
            if json.len() <= MAX_PLAINTEXT {
                return Ok(json);
            }
            // Escapes make a character up to six bytes long, so shrink step by step.
            let kept = body.chars().count() * 3 / 4;
            if kept < 8 {
                return Err(PushError::PayloadTooLarge);
            }
            body = body.chars().take(kept).chain(['…']).collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_is_shortened_not_refused() {
        let message = PushMessage {
            tag: "a:1".into(),
            title: "T".into(),
            body: "\u{1}é".repeat(2000),
            path: "/?symbol=x".into(),
        };
        let site = Url::parse("https://wickit.example:8446").unwrap();
        let json = message.to_payload(&site).unwrap();
        assert!(json.len() <= MAX_PLAINTEXT && json.len() > MAX_PLAINTEXT / 2);
        let back: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(
            back["notification"]["navigate"],
            "https://wickit.example:8446/?symbol=x"
        );
        assert!(
            back["notification"]["body"]
                .as_str()
                .unwrap()
                .ends_with('…')
        );
        let huge = PushMessage {
            title: "x".repeat(5000),
            body: String::new(),
            ..message.clone()
        };
        assert_eq!(huge.to_payload(&site), Err(PushError::PayloadTooLarge));
        for path in ["https://evil.example/", "//evil.example"] {
            let away = PushMessage {
                path: path.into(),
                title: "T".into(),
                ..huge.clone()
            };
            assert_eq!(away.to_payload(&site), Err(PushError::Site), "{path}");
        }
    }
}
