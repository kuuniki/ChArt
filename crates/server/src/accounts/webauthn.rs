//! Checks what a passkey says. Follows the W3C text "Web Authentication", sections 7.1 and 7.2, for
//! passkeys that need no user name and prove nothing about the device they are on.

use base64::{Engine as _, prelude::BASE64_URL_SAFE_NO_PAD as B64};
use ring::signature::{
    ECDSA_P256_SHA256_ASN1, ED25519, RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents,
    UnparsedPublicKey,
};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};

use super::cbor::{self, Item};

/// What we ask for, the most common first. Bitwarden always knows the first one.
pub const ALGORITHMS: [i64; 3] = [ES256, EDDSA, RS256];
const ES256: i64 = -7;
const EDDSA: i64 = -8;
const RS256: i64 = -257;

/// The page a passkey belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    /// `https://host:port`
    pub origin: String,
    /// The host alone. Passkeys are tied to it.
    pub host: String,
}

impl Site {
    pub fn of(origin: &str) -> Option<Self> {
        let (_, host) = origin.split_once("://")?;
        let host = host.split(':').next().filter(|h| !h.is_empty())?;
        Some(Self {
            origin: origin.to_ascii_lowercase(),
            host: host.to_ascii_lowercase(),
        })
    }
}

/// A new passkey.
#[derive(Debug, PartialEq, Eq)]
pub struct Made {
    pub id: Vec<u8>,
    /// COSE bytes; see [`verify`].
    pub key: Vec<u8>,
    pub count: u32,
    /// Which app or device keeps it.
    pub keeper: Option<&'static str>,
}

/// Why a passkey was not accepted. For the log: the person gets one plain sentence for all.
pub type Flaw = &'static str;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Client {
    r#type: String,
    challenge: String,
    origin: String,
    #[serde(default)]
    cross_origin: bool,
}

/// The challenge that an answer belongs to, before anything about it is checked.
pub fn challenge(client_data: &[u8]) -> Result<String, Flaw> {
    let client: Client =
        serde_json::from_slice(client_data).map_err(|_| "unreadable client data")?;
    Ok(client.challenge)
}

fn check_client(client_data: &[u8], kind: &str, site: &Site) -> Result<(), Flaw> {
    let client: Client =
        serde_json::from_slice(client_data).map_err(|_| "unreadable client data")?;
    if client.r#type != kind {
        return Err("made for something else");
    }
    if client.cross_origin || client.origin.to_ascii_lowercase() != site.origin {
        return Err("made on another page");
    }
    Ok(())
}

const PRESENT: u8 = 1;
const HAS_KEY: u8 = 1 << 6;

/// Splits authenticator data into its counter and what follows it.
fn check_data<'a>(data: &'a [u8], site: &Site) -> Result<(u8, u32, &'a [u8]), Flaw> {
    let (host, rest) = data.split_at_checked(32).ok_or("short data")?;
    let (head, rest) = rest.split_at_checked(5).ok_or("short data")?;
    if host != Sha256::digest(site.host.as_bytes()).as_slice() {
        return Err("made for another site");
    }
    // Whether the person was also recognised is not asked for: Bitwarden cannot always tell.
    if head[0] & PRESENT == 0 {
        return Err("nobody was there");
    }
    let count = u32::from_be_bytes([head[1], head[2], head[3], head[4]]);
    Ok((head[0], count, rest))
}

/// Checks the answer to `navigator.credentials.create`.
pub fn register(client_data: &[u8], attestation: &[u8], site: &Site) -> Result<Made, Flaw> {
    check_client(client_data, "webauthn.create", site)?;
    let (outer, _) = cbor::read(attestation).ok_or("unreadable attestation")?;
    let data = outer.get(&Item::Text("authData")).and_then(Item::bytes);
    let (flags, count, rest) = check_data(data.ok_or("no data")?, site)?;
    if flags & HAS_KEY == 0 {
        return Err("no key");
    }
    let (keeper, rest) = rest.split_at_checked(16).ok_or("short data")?;
    let (size, rest) = rest.split_at_checked(2).ok_or("short data")?;
    let size = usize::from(u16::from_be_bytes([size[0], size[1]]));
    let (id, rest) = rest.split_at_checked(size).ok_or("short data")?;
    if id.is_empty() || id.len() > 1023 {
        return Err("bad id");
    }
    let (_, after) = cbor::read(rest).ok_or("unreadable key")?;
    let key = &rest[..rest.len() - after.len()];
    Key::read(key)?;
    Ok(Made {
        id: id.to_vec(),
        key: key.to_vec(),
        count,
        keeper: keeper_name(keeper),
    })
}

/// Checks the answer to `navigator.credentials.get` against the saved key. Returns the new counter.
pub fn verify(
    client_data: &[u8],
    data: &[u8],
    signature: &[u8],
    key: &[u8],
    site: &Site,
) -> Result<u32, Flaw> {
    check_client(client_data, "webauthn.get", site)?;
    let (_, count, _) = check_data(data, site)?;
    let mut signed = data.to_vec();
    signed.extend_from_slice(&Sha256::digest(client_data));
    if Key::read(key)?.signed(&signed, signature) {
        Ok(count)
    } else {
        Err("wrong signature")
    }
}

/// A public key out of its COSE form.
enum Key<'a> {
    P256([u8; 65]),
    Ed25519(&'a [u8]),
    Rsa { n: &'a [u8], e: &'a [u8] },
}

impl<'a> Key<'a> {
    fn read(cose: &'a [u8]) -> Result<Self, Flaw> {
        let (map, _) = cbor::read(cose).ok_or("unreadable key")?;
        let int = |label| map.get(&Item::Int(label)).and_then(Item::int);
        let bytes = |label| map.get(&Item::Int(label)).and_then(Item::bytes);
        match (int(1), int(3)) {
            (Some(2), Some(ES256)) if int(-1) == Some(1) => {
                let (Some(x), Some(y)) = (bytes(-2), bytes(-3)) else {
                    return Err("incomplete key");
                };
                let mut point = [4; 65];
                if x.len() != 32 || y.len() != 32 {
                    return Err("bad key");
                }
                point[1..33].copy_from_slice(x);
                point[33..].copy_from_slice(y);
                Ok(Self::P256(point))
            }
            (Some(1), Some(EDDSA)) if int(-1) == Some(6) => match bytes(-2) {
                Some(x) if x.len() == 32 => Ok(Self::Ed25519(x)),
                _ => Err("bad key"),
            },
            (Some(3), Some(RS256)) => match (bytes(-1), bytes(-2)) {
                (Some(n), Some(e)) => Ok(Self::Rsa { n, e }),
                _ => Err("incomplete key"),
            },
            _ => Err("unknown kind of key"),
        }
    }

    fn signed(&self, message: &[u8], signature: &[u8]) -> bool {
        match self {
            Self::P256(point) => {
                UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, point).verify(message, signature)
            }
            Self::Ed25519(x) => UnparsedPublicKey::new(&ED25519, x).verify(message, signature),
            Self::Rsa { n, e } => RsaPublicKeyComponents { n, e }.verify(
                &RSA_PKCS1_2048_8192_SHA256,
                message,
                signature,
            ),
        }
        .is_ok()
    }
}

/// From the public list at github.com/passkeydeveloper/passkey-authenticator-aaguids.
fn keeper_name(id: &[u8]) -> Option<&'static str> {
    let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
    Some(match hex.as_str() {
        "d548826e79b4db40a3d811116f7e8349" => "Bitwarden",
        "fbfc3007154e4ecc8c0b6e020557d7bd" => "Apple Passwords",
        "ea9b8d664d011d213ce4b6b48cb575d4" => "Google Password Manager",
        "bada5566a7aa401fbd9645619a55120d" => "1Password",
        "50726f746f6e5061737350726f746f6e" => "Proton Pass",
        "fdb141b25d84443e8a354698c205a502" => "KeePassXC",
        "adce000235bcc60a648b0b25f1f05503" => "Chrome on Mac",
        "53414d53554e47000000000000000000" => "Samsung Pass",
        "08987058cadc4b81b6e130de50dcbe96"
        | "9ddd1817af5a4672a2b93e3dd95000a9"
        | "6028b017b1d44c02b4b3afcdafc96bb2" => "Windows Hello",
        _ => return None,
    })
}

pub fn encode(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

pub fn decode(text: &str) -> Option<Vec<u8>> {
    B64.decode(text.trim_end_matches('=')).ok()
}

/// A passkey made of software, for tests here and in `tests/`.
#[doc(hidden)]
pub mod fake {
    use ring::{
        rand::SystemRandom,
        signature::{ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair as _},
    };

    use super::*;

    pub struct Passkey {
        pub id: Vec<u8>,
        pub count: u32,
        /// 0x1d is what Bitwarden sends: present, recognised, kept in sync.
        pub flags: u8,
        pair: EcdsaKeyPair,
    }

    pub fn client_data(kind: &str, challenge: &str, origin: &str) -> Vec<u8> {
        serde_json::json!({"type": kind, "challenge": challenge, "origin": origin, "crossOrigin": false})
            .to_string()
            .into_bytes()
    }

    impl Default for Passkey {
        fn default() -> Self {
            let random = SystemRandom::new();
            let make = || {
                let pkcs8 =
                    EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &random).ok()?;
                EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &random)
                    .ok()
            };
            Self {
                id: std::iter::repeat_with(|| fastrand::u8(..))
                    .take(16)
                    .collect(),
                count: 0,
                flags: 0x1d,
                pair: make().expect("a key can be made"),
            }
        }
    }

    impl Passkey {
        fn data(&self, host: &str, flags: u8) -> Vec<u8> {
            let mut data = Sha256::digest(host.as_bytes()).to_vec();
            data.push(flags);
            data.extend(self.count.to_be_bytes());
            data
        }

        pub fn cose(&self) -> Vec<u8> {
            let point = self.pair.public_key().as_ref();
            let mut cose = b"\xa5\x01\x02\x03\x26\x20\x01\x21\x58\x20".to_vec();
            cose.extend(&point[1..33]);
            cose.extend(b"\x22\x58\x20");
            cose.extend(&point[33..]);
            cose
        }

        pub fn attestation(&self, host: &str) -> Vec<u8> {
            let mut data = self.data(host, self.flags | HAS_KEY);
            data.extend(b"\xd5\x48\x82\x6e\x79\xb4\xdb\x40\xa3\xd8\x11\x11\x6f\x7e\x83\x49");
            data.extend((self.id.len() as u16).to_be_bytes());
            data.extend(&self.id);
            data.extend(self.cose());
            let mut out = b"\xa3\x63fmt\x64none\x67attStmt\xa0\x68authData\x58".to_vec();
            out.push(data.len() as u8);
            out.extend(data);
            out
        }

        /// Authenticator data and signature.
        pub fn sign(&self, client_data: &[u8], host: &str) -> (Vec<u8>, Vec<u8>) {
            let data = self.data(host, self.flags);
            let mut signed = data.clone();
            signed.extend_from_slice(&Sha256::digest(client_data));
            let signature = self.pair.sign(&SystemRandom::new(), &signed);
            (data, signature.expect("signs").as_ref().to_vec())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        fake::{Passkey, client_data},
        *,
    };

    fn site() -> Site {
        Site::of("https://wick.example.ts.net:8446").unwrap()
    }

    #[test]
    fn the_site_is_the_host_without_its_port() {
        assert_eq!(site().host, "wick.example.ts.net");
        assert_eq!(Site::of("http://localhost:8097").unwrap().host, "localhost");
        assert_eq!(Site::of("null"), None);
        assert_eq!(Site::of("https://"), None);
    }

    #[test]
    fn a_passkey_is_made_and_signs_in() {
        let (key, site) = (Passkey::default(), site());
        let data = client_data("webauthn.create", "abc", &site.origin);
        assert_eq!(challenge(&data).unwrap(), "abc");
        let made = register(&data, &key.attestation(&site.host), &site).unwrap();
        assert_eq!((&made.id, made.keeper), (&key.id, Some("Bitwarden")));

        let data = client_data("webauthn.get", "def", &site.origin);
        let (auth, signature) = key.sign(&data, &site.host);
        assert_eq!(verify(&data, &auth, &signature, &made.key, &site), Ok(0));
        let other = Passkey::default().cose();
        assert_eq!(
            verify(&data, &auth, &signature, &other, &site),
            Err("wrong signature")
        );
        let changed = client_data("webauthn.get", "deg", &site.origin);
        assert_eq!(
            verify(&changed, &auth, &signature, &made.key, &site),
            Err("wrong signature")
        );
    }

    #[test]
    fn answers_for_another_page_or_purpose_are_refused() {
        let (mut key, site) = (Passkey::default(), site());
        let try_with = |key: &Passkey, kind: &str, origin: &str, host: &str| {
            let data = client_data(kind, "abc", origin);
            let (auth, signature) = key.sign(&data, host);
            verify(&data, &auth, &signature, &key.cose(), &site)
        };
        let (kind, origin, host) = ("webauthn.get", site.origin.as_str(), site.host.as_str());
        assert_eq!(try_with(&key, kind, origin, host), Ok(0));
        assert!(try_with(&key, "webauthn.create", origin, host).is_err());
        assert!(try_with(&key, kind, "https://evil.example", host).is_err());
        assert!(try_with(&key, kind, "https://wick.example.ts.net", host).is_err());
        assert!(try_with(&key, kind, origin, "evil.example").is_err());
        key.flags = 0x1c;
        assert_eq!(try_with(&key, kind, origin, host), Err("nobody was there"));
        // Bitwarden may not have asked who it is.
        key.flags = 0x19;
        assert_eq!(try_with(&key, kind, origin, host), Ok(0));
    }

    #[test]
    fn broken_answers_never_panic() {
        let (key, site) = (Passkey::default(), site());
        let data = client_data("webauthn.create", "abc", &site.origin);
        let whole = key.attestation(&site.host);
        for cut in 0..whole.len() {
            assert!(register(&data, &whole[..cut], &site).is_err(), "{cut}");
        }
        let mut dice = fastrand::Rng::with_seed(7);
        for _ in 0..20_000 {
            let mut bent = whole.clone();
            bent[dice.usize(..whole.len())] = dice.u8(..);
            let _ = register(&data, &bent, &site);
        }
    }

    #[test]
    fn other_kinds_of_keys_work() {
        use ring::{
            rand::SystemRandom,
            signature::{Ed25519KeyPair, KeyPair as _},
        };
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let mut cose = b"\xa4\x01\x01\x03\x27\x20\x06\x21\x58\x20".to_vec();
        cose.extend(pair.public_key().as_ref());
        let key = Key::read(&cose).unwrap();
        assert!(key.signed(b"hello", pair.sign(b"hello").as_ref()));
        assert!(!key.signed(b"hallo", pair.sign(b"hello").as_ref()));
        // {1: 3, 3: -257, -1: n, -2: e}
        let mut rsa = b"\xa4\x01\x03\x03\x39\x01\x00\x20\x59\x01\x00".to_vec();
        rsa.extend([0xff; 256]);
        rsa.extend(b"\x21\x43\x01\x00\x01");
        assert!(matches!(Key::read(&rsa), Ok(Key::Rsa { n, e }) if n.len() == 256 && e.len() == 3));
        assert!(Key::read(b"\xa2\x01\x02\x03\x38\x22").is_err(), "P-384");
    }
}
