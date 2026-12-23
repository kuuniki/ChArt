use std::fmt;

use p256::{
    SecretKey,
    ecdsa::{Signature, SigningKey, signature::Signer},
    elliptic_curve::{Generate, sec1::ToSec1Point},
};

use super::{PushError, b64, unb64};

/// The server's identity towards push services. Create it once and keep it: browsers tie each
/// subscription to it, so a new key silently ends all notifications until devices re-subscribe.
#[derive(Clone)]
pub struct VapidKey {
    key: SigningKey,
    public: String,
}

impl VapidKey {
    pub fn generate() -> Result<Self, PushError> {
        SecretKey::try_generate()
            .map(|k| Self::from_secret(&k))
            .map_err(|_| PushError::Crypto)
    }

    /// Reads what [`Self::to_private_string`] wrote (raw key, base64url).
    pub fn from_private_string(text: &str) -> Result<Self, PushError> {
        unb64(text.trim())
            .filter(|k| k.len() == 32)
            .and_then(|k| SecretKey::from_slice(&k).ok())
            .map(|k| Self::from_secret(&k))
            .ok_or(PushError::VapidKey)
    }

    fn from_secret(secret: &SecretKey) -> Self {
        let public = b64(secret.public_key().to_sec1_point(false).as_bytes());
        Self {
            key: SigningKey::from(secret),
            public,
        }
    }

    /// Secret. Store it like a password.
    pub fn to_private_string(&self) -> String {
        b64(self.key.to_bytes())
    }

    /// The `applicationServerKey` for the browser.
    pub fn public_string(&self) -> &str {
        &self.public
    }

    /// `Authorization` header value for one push service origin.
    pub(super) fn authorization(&self, origin: &str, contact: &str, expires_at: i64) -> String {
        let header = b64(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = serde_json::json!({ "aud": origin, "exp": expires_at, "sub": contact });
        let signed = format!("{header}.{}", b64(claims.to_string()));
        let signature: Signature = self.key.sign(signed.as_bytes());
        format!(
            "vapid t={signed}.{}, k={}",
            b64(signature.to_bytes()),
            self.public
        )
    }
}

impl fmt::Debug for VapidKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VapidKey")
            .field("public", &self.public)
            .finish_non_exhaustive()
    }
}

/// Apple answers 403 to contacts it does not like, so check before the first push.
pub(super) fn check_contact(contact: &str) -> Result<(), PushError> {
    let clean = contact.len() <= 200
        && !contact.contains(|c: char| c.is_whitespace() || c.is_control() || "<>\"".contains(c));
    let ok = if let Some(address) = contact.strip_prefix("mailto:") {
        address.split_once('@').is_some_and(|(user, domain)| {
            !user.is_empty()
                && domain.contains('.')
                && !domain.starts_with('.')
                && !domain.ends_with('.')
        })
    } else {
        contact.starts_with("https://")
            && url::Url::parse(contact)
                .is_ok_and(|u| u.host_str().is_some_and(|h| h != "localhost"))
    };
    if clean && ok {
        Ok(())
    } else {
        Err(PushError::Contact)
    }
}

#[cfg(test)]
mod tests {
    use p256::ecdsa::{VerifyingKey, signature::Verifier};

    use super::*;

    #[test]
    fn key_survives_storage_and_stays_out_of_logs() {
        let key = VapidKey::generate().unwrap();
        let private = key.to_private_string();
        let again = VapidKey::from_private_string(&format!("{private}\n")).unwrap();
        assert_eq!(again.public_string(), key.public_string());
        assert_eq!(unb64(key.public_string()).unwrap().len(), 65);
        assert!(!format!("{key:?}").contains(&private));
        assert!(VapidKey::from_private_string("nope").is_err());
        assert!(VapidKey::from_private_string(&b64([0; 32])).is_err());
    }

    #[test]
    fn token_verifies() {
        let key = VapidKey::generate().unwrap();
        let header = key.authorization(
            "https://web.push.apple.com",
            "mailto:a@b.example",
            1_800_000_000,
        );
        let (token, k) = header
            .strip_prefix("vapid t=")
            .unwrap()
            .split_once(", k=")
            .unwrap();
        assert_eq!(k, key.public_string());
        let (signed, signature) = token.rsplit_once('.').unwrap();
        let verifier = VerifyingKey::from_sec1_bytes(&unb64(k).unwrap()).unwrap();
        verifier
            .verify(
                signed.as_bytes(),
                &Signature::from_slice(&unb64(signature).unwrap()).unwrap(),
            )
            .unwrap();
        let claims: serde_json::Value =
            serde_json::from_slice(&unb64(signed.split_once('.').unwrap().1).unwrap()).unwrap();
        assert_eq!(
            claims,
            serde_json::json!({"aud":"https://web.push.apple.com","exp":1_800_000_000,"sub":"mailto:a@b.example"})
        );
    }

    #[test]
    fn contacts() {
        for good in ["mailto:a@b.example", "https://wickline.example.ts.net"] {
            assert!(check_contact(good).is_ok());
        }
        for bad in [
            "",
            "a@b.example",
            "mailto:root@localhost",
            "mailto: a@b.c",
            "mailto:<a@b.c>",
            "https://localhost",
            "http://x.y",
        ] {
            assert_eq!(check_contact(bad), Err(PushError::Contact), "{bad}");
        }
    }
}
