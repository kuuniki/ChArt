use serde::Serialize;

use super::{MAX_PLAINTEXT, PushError};
use crate::Firing;

/// The JSON that `web/src/push/payload.ts` reads.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PushMessage {
    /// Notifications with the same tag replace each other on the device.
    pub tag: String,
    pub title: String,
    pub body: String,
    /// Same-origin path to open on tap.
    pub url: String,
    /// Unix seconds.
    pub at: i64,
}

impl PushMessage {
    /// Tapping opens `/?symbol=…&tf=…&alert=…`.
    pub fn from_firing(firing: &Firing) -> Self {
        let query = url::form_urlencoded::Serializer::new(String::from("/?"))
            .append_pair("symbol", &firing.series.symbol)
            .append_pair("tf", &firing.series.tf)
            .append_pair("alert", &firing.alert_id)
            .finish();
        Self {
            tag: firing.id.clone(),
            title: firing.title.clone(),
            body: firing.body.clone(),
            url: query,
            at: firing.event_at,
        }
    }

    /// Shortens the body until the JSON fits in one push message.
    pub(super) fn to_payload(&self) -> Result<Vec<u8>, PushError> {
        let mut message = self.clone();
        loop {
            let json = serde_json::to_vec(&message).map_err(|_| PushError::PayloadTooLarge)?;
            if json.len() <= MAX_PLAINTEXT {
                return Ok(json);
            }
            // Escapes make a character up to six bytes long, so shrink step by step.
            let kept = message.body.chars().count() * 3 / 4;
            if kept < 8 {
                return Err(PushError::PayloadTooLarge);
            }
            message.body = message.body.chars().take(kept).chain(['…']).collect();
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
            url: "/".into(),
            at: 0,
        };
        let json = message.to_payload().unwrap();
        assert!(json.len() <= MAX_PLAINTEXT && json.len() > MAX_PLAINTEXT / 2);
        let back: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert!(back["body"].as_str().unwrap().ends_with('…'));
        let huge = PushMessage {
            title: "x".repeat(5000),
            body: String::new(),
            ..message
        };
        assert_eq!(huge.to_payload(), Err(PushError::PayloadTooLarge));
    }
}
