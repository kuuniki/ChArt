use aes_gcm::{
    Aes128Gcm, KeyInit,
    aead::{Aead, Generate},
};
use hkdf::Hkdf;
use p256::{SecretKey, ecdh, elliptic_curve::sec1::ToSec1Point};
use sha2::Sha256;

use super::{PushError, PushSubscription};

/// Push services must accept 4096 bytes: header 86, padding delimiter 1, tag 16.
pub const MAX_PLAINTEXT: usize = 4096 - 86 - 1 - 16;
const RECORD_SIZE: u32 = 4096;

/// The `aes128gcm` request body for one subscription.
pub fn encrypt(subscription: &PushSubscription, plaintext: &[u8]) -> Result<Vec<u8>, PushError> {
    let key = SecretKey::try_generate().map_err(|_| PushError::Crypto)?;
    let salt = <[u8; 16]>::try_generate().map_err(|_| PushError::Crypto)?;
    encrypt_with(subscription, plaintext, &key, salt)
}

/// `key` and `salt` must never be used twice.
fn encrypt_with(
    subscription: &PushSubscription,
    plaintext: &[u8],
    key: &SecretKey,
    salt: [u8; 16],
) -> Result<Vec<u8>, PushError> {
    if plaintext.len() > MAX_PLAINTEXT {
        return Err(PushError::PayloadTooLarge);
    }
    let receiver = subscription.key.to_sec1_point(false);
    let sender = key.public_key().to_sec1_point(false);
    let shared = ecdh::diffie_hellman(key.to_nonzero_scalar(), subscription.key.as_affine());

    let info = [b"WebPush: info\0", receiver.as_bytes(), sender.as_bytes()].concat();
    let ikm: [u8; 32] = expand(&subscription.auth, shared.raw_secret_bytes(), &info);
    let cek: [u8; 16] = expand(&salt, &ikm, b"Content-Encoding: aes128gcm\0");
    let nonce: [u8; 12] = expand(&salt, &ikm, b"Content-Encoding: nonce\0");

    let mut body = Vec::with_capacity(86 + plaintext.len() + 17);
    body.extend_from_slice(&salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(65);
    body.extend_from_slice(sender.as_bytes());
    // 0x02 marks the last (here the only) record.
    let record = [plaintext, &[2]].concat();
    let sealed = Aes128Gcm::new(&cek.into())
        .encrypt(&nonce.into(), record.as_slice())
        .map_err(|_| PushError::Crypto)?;
    body.extend_from_slice(&sealed);
    Ok(body)
}

fn expand<const N: usize>(salt: &[u8], ikm: &[u8], info: &[u8]) -> [u8; N] {
    let mut out = [0; N];
    Hkdf::<Sha256>::new(Some(salt), ikm)
        .expand(info, &mut out)
        .expect("N is far below 255 hashes");
    out
}

/// The browser's side, to check that what we send can be read.
#[cfg(test)]
pub(super) fn decrypt(body: &[u8], receiver: &SecretKey, auth: &[u8]) -> Vec<u8> {
    let (salt, sender) = (
        &body[..16],
        p256::PublicKey::from_sec1_bytes(&body[21..86]).unwrap(),
    );
    let shared = ecdh::diffie_hellman(receiver.to_nonzero_scalar(), sender.as_affine());
    let info = [
        b"WebPush: info\0",
        receiver.public_key().to_sec1_point(false).as_bytes(),
        &body[21..86],
    ]
    .concat();
    let ikm: [u8; 32] = expand(auth, shared.raw_secret_bytes(), &info);
    let cek: [u8; 16] = expand(salt, &ikm, b"Content-Encoding: aes128gcm\0");
    let nonce: [u8; 12] = expand(salt, &ikm, b"Content-Encoding: nonce\0");
    let mut plain = Aes128Gcm::new(&cek.into())
        .decrypt(&nonce.into(), &body[86..])
        .unwrap();
    assert_eq!(plain.pop(), Some(2));
    plain
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::push::{b64, unb64};

    // RFC 8291, section 5 and appendix A.
    const P256DH: &str =
        "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";
    const RECEIVER: &str = "q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94";
    const SENDER: &str = "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw";
    const SALT: &str = "DGv6ra1nlYgDCS1FRnbzlw";
    const BODY: &str = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";

    fn subscription() -> PushSubscription {
        PushSubscription::new("https://web.push.apple.com/x", P256DH, AUTH).unwrap()
    }

    #[test]
    fn matches_the_rfc_8291_example() {
        let key = SecretKey::from_slice(&unb64(SENDER).unwrap()).unwrap();
        let salt = unb64(SALT).unwrap().try_into().unwrap();
        let body = encrypt_with(
            &subscription(),
            b"When I grow up, I want to be a watermelon",
            &key,
            salt,
        )
        .unwrap();
        assert_eq!(b64(body), BODY);
    }

    #[test]
    fn round_trips_with_fresh_keys_and_respects_the_size_limit() {
        let receiver = SecretKey::from_slice(&unb64(RECEIVER).unwrap()).unwrap();
        let auth = unb64(AUTH).unwrap();
        let text = vec![b'x'; MAX_PLAINTEXT];
        let (a, b) = (
            encrypt(&subscription(), &text).unwrap(),
            encrypt(&subscription(), &text).unwrap(),
        );
        assert_eq!(a.len(), 4096);
        assert_ne!(a[..86], b[..86]);
        assert_eq!(decrypt(&a, &receiver, &auth), text);
        assert_eq!(
            encrypt(&subscription(), &vec![0; MAX_PLAINTEXT + 1]),
            Err(PushError::PayloadTooLarge)
        );
    }

    #[test]
    fn subscription_json() {
        let json = format!(
            r#"{{"endpoint":"https://web.push.apple.com/x","expirationTime":null,"keys":{{"p256dh":"{P256DH}=","auth":"{AUTH}=="}}}}"#
        );
        let s: PushSubscription = serde_json::from_str(&json).unwrap();
        assert_eq!(s, subscription());
        assert_eq!(
            serde_json::from_str::<PushSubscription>(&serde_json::to_string(&s).unwrap()).unwrap(),
            s
        );
        for (key, auth) in [
            ("AAAA", AUTH),
            (P256DH, "AAAA"),
            (&"A".repeat(87), AUTH),
            ("", ""),
        ] {
            assert_eq!(
                PushSubscription::new("https://web.push.apple.com/x", key, auth),
                Err(PushError::SubscriptionKeys)
            );
        }
    }
}
