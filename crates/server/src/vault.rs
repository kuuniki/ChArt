//! Keys for the data services, encrypted at rest.
//!
//! The vault file holds one XChaCha20-Poly1305 box per provider. The provider id is authenticated
//! with it, so a box cannot be moved to another provider. The 32-byte key sits in its own file,
//! mode 0600: keep that file out of backups of the data folder, or the encryption protects nothing.

use std::{
    collections::BTreeMap,
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Mutex,
};

use base64::{Engine, prelude::BASE64_STANDARD};
use chacha20poly1305::{
    AeadCore, KeyInit, XChaCha20Poly1305, XNonce,
    aead::{Aead, OsRng, Payload},
};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use zeroize::{Zeroize, Zeroizing};

/// Values by field name. Cannot be printed or serialized, and is wiped from memory when dropped.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Secrets(BTreeMap<String, String>);

impl Secrets {
    pub fn new<K: Into<String>, V: Into<String>>(fields: impl IntoIterator<Item = (K, V)>) -> Self {
        Self(
            fields
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        )
    }

    /// The trimmed value, `None` when missing or blank.
    pub fn get(&self, field: &str) -> Option<&str> {
        self.0
            .get(field)
            .map(|v| v.trim())
            .filter(|v| !v.is_empty())
    }

    /// Checks a form before it is saved. The error names the field, never its value.
    pub fn check(&self, fields: &[Field]) -> Result<(), String> {
        for field in fields {
            match self.get(field.id) {
                None if field.required => return Err(format!("{} is missing.", field.label)),
                // These values end up in HTTP headers and URLs.
                Some(v) if v.len() > 512 || v.chars().any(char::is_control) => {
                    return Err(format!("{} does not look right.", field.label));
                }
                _ => {}
            }
        }
        match self.0.keys().find(|k| fields.iter().all(|f| f.id != *k)) {
            Some(_) => Err("The form has a field this provider does not know.".into()),
            None => Ok(()),
        }
    }
}

impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secrets(hidden)")
    }
}

impl Drop for Secrets {
    fn drop(&mut self) {
        self.0.values_mut().for_each(Zeroize::zeroize);
    }
}

/// One input of the Settings form.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Field {
    pub id: &'static str,
    pub label: &'static str,
    pub help: &'static str,
    /// Render as a password input.
    pub secret: bool,
    pub required: bool,
}

/// The form for one service's keys in Settings.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct KeyForm {
    pub fields: &'static [Field],
    /// Where the user creates the keys.
    pub url: &'static str,
    /// What to do there, step by step.
    pub steps: &'static [&'static str],
}

/// Everything the API may say about stored keys.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KeyStatus {
    pub configured: bool,
    /// Unix seconds.
    pub saved_at: Option<i64>,
}

#[derive(Debug)]
pub enum VaultError {
    Io(io::Error),
    /// Written with another key file, or changed from outside.
    Locked,
}

impl fmt::Display for VaultError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "The saved keys cannot be read or written: {e}."),
            Self::Locked => f.write_str(
                "The saved keys cannot be unlocked with this key file. Remove them and enter them again.",
            ),
        }
    }
}

impl std::error::Error for VaultError {}

impl From<io::Error> for VaultError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Where providers get their keys from.
pub trait Credentials: Send + Sync + 'static {
    fn get(&self, provider: &str) -> Result<Option<Secrets>, VaultError>;
    fn set(&self, provider: &str, secrets: &Secrets, now: i64) -> Result<(), VaultError>;
    fn remove(&self, provider: &str) -> Result<(), VaultError>;
    fn status(&self, provider: &str) -> KeyStatus;
    /// Ticks after every `set` and `remove`.
    fn changes(&self) -> watch::Receiver<u64>;
}

#[derive(Clone, Serialize, Deserialize)]
struct Sealed {
    nonce: String,
    data: String,
    saved_at: i64,
}

type Boxes = BTreeMap<String, Sealed>;

pub struct FileVault {
    path: PathBuf,
    cipher: XChaCha20Poly1305,
    boxes: Mutex<Boxes>,
    changes: watch::Sender<u64>,
}

impl FileVault {
    /// Creates the key file on first use. Damaged files are renamed, never deleted, so that the
    /// server starts and the keys can be entered again.
    pub fn open(vault: &Path, key_file: &Path) -> Result<Self, VaultError> {
        let key = load_key(key_file)?;
        let boxes = match private(vault) {
            Ok(mut file) => {
                let mut text = String::new();
                file.read_to_string(&mut text)?;
                serde_json::from_str(&text).or_else(|_| set_aside(vault).map(|()| Boxes::new()))?
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Boxes::new(),
            Err(e) => return Err(e.into()),
        };
        Ok(Self {
            path: vault.to_owned(),
            cipher: XChaCha20Poly1305::new(key.as_slice().into()),
            boxes: Mutex::new(boxes),
            changes: watch::Sender::new(0),
        })
    }

    fn change(&self, edit: impl FnOnce(&mut Boxes)) -> Result<(), VaultError> {
        let mut boxes = self.boxes.lock().unwrap();
        let mut next = boxes.clone();
        edit(&mut next);
        let text = serde_json::to_vec(&next).map_err(io::Error::from)?;
        let temp = self.path.with_extension("tmp");
        let _ = fs::remove_file(&temp);
        let mut file = create_private(&temp)?;
        file.write_all(&text)?;
        file.sync_all()?;
        fs::rename(&temp, &self.path)?;
        *boxes = next;
        drop(boxes);
        self.changes.send_modify(|n| *n += 1);
        Ok(())
    }
}

fn context(provider: &str) -> Vec<u8> {
    format!("wickit keys 1:{provider}").into_bytes()
}

impl Credentials for FileVault {
    fn get(&self, provider: &str) -> Result<Option<Secrets>, VaultError> {
        let Some(sealed) = self.boxes.lock().unwrap().get(provider).cloned() else {
            return Ok(None);
        };
        let decode = |s: &str| BASE64_STANDARD.decode(s).map_err(|_| VaultError::Locked);
        let (nonce, data) = (decode(&sealed.nonce)?, decode(&sealed.data)?);
        if nonce.len() != 24 {
            return Err(VaultError::Locked);
        }
        let payload = Payload {
            msg: &data,
            aad: &context(provider),
        };
        let plain = self
            .cipher
            .decrypt(XNonce::from_slice(&nonce), payload)
            .map(Zeroizing::new)
            .map_err(|_| VaultError::Locked)?;
        serde_json::from_slice(&plain)
            .map(|fields| Some(Secrets(fields)))
            .map_err(|_| VaultError::Locked)
    }

    fn set(&self, provider: &str, secrets: &Secrets, now: i64) -> Result<(), VaultError> {
        let plain = Zeroizing::new(serde_json::to_vec(&secrets.0).map_err(io::Error::from)?);
        let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
        let payload = Payload {
            msg: &plain,
            aad: &context(provider),
        };
        let data = self
            .cipher
            .encrypt(&nonce, payload)
            .map_err(|_| VaultError::Locked)?;
        let sealed = Sealed {
            nonce: BASE64_STANDARD.encode(nonce),
            data: BASE64_STANDARD.encode(data),
            saved_at: now,
        };
        self.change(|boxes| {
            boxes.insert(provider.to_owned(), sealed);
        })
    }

    fn remove(&self, provider: &str) -> Result<(), VaultError> {
        self.change(|boxes| {
            boxes.remove(provider);
        })
    }

    fn status(&self, provider: &str) -> KeyStatus {
        let saved_at = self.boxes.lock().unwrap().get(provider).map(|s| s.saved_at);
        KeyStatus {
            configured: saved_at.is_some(),
            saved_at,
        }
    }

    fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
}

fn create_private(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// Opens a file that only its owner may read, and closes it to others if a copy or a restored
/// backup left it open.
fn private(path: &Path) -> io::Result<File> {
    let file = File::open(path)?;
    if file.metadata()?.permissions().mode() & 0o077 != 0 {
        tracing::warn!(file = %path.display(), "other users could read this file, closing it");
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    Ok(file)
}

fn set_aside(path: &Path) -> io::Result<()> {
    tracing::error!(file = %path.display(), "this file is damaged and was renamed");
    fs::rename(path, path.with_extension("broken"))
}

fn load_key(path: &Path) -> Result<Zeroizing<Vec<u8>>, VaultError> {
    match create_private(path) {
        Ok(mut file) => {
            let key = Zeroizing::new(XChaCha20Poly1305::generate_key(&mut OsRng).to_vec());
            file.write_all(&key)?;
            file.sync_all()?;
            Ok(key)
        }
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            let mut key = Zeroizing::new(Vec::new());
            private(path)?.read_to_end(&mut key)?;
            if key.len() == 32 {
                Ok(key)
            } else {
                set_aside(path)?;
                load_key(path)
            }
        }
        Err(e) => Err(e.into()),
    }
}

/// Keeps keys in memory only.
pub struct MemoryVault {
    entries: Mutex<BTreeMap<String, (Secrets, i64)>>,
    changes: watch::Sender<u64>,
}

impl Default for MemoryVault {
    fn default() -> Self {
        Self {
            entries: Mutex::default(),
            changes: watch::Sender::new(0),
        }
    }
}

impl Credentials for MemoryVault {
    fn get(&self, provider: &str) -> Result<Option<Secrets>, VaultError> {
        let entries = self.entries.lock().unwrap();
        Ok(entries.get(provider).map(|(s, _)| s.clone()))
    }

    fn set(&self, provider: &str, secrets: &Secrets, now: i64) -> Result<(), VaultError> {
        self.entries
            .lock()
            .unwrap()
            .insert(provider.to_owned(), (secrets.clone(), now));
        self.changes.send_modify(|n| *n += 1);
        Ok(())
    }

    fn remove(&self, provider: &str) -> Result<(), VaultError> {
        self.entries.lock().unwrap().remove(provider);
        self.changes.send_modify(|n| *n += 1);
        Ok(())
    }

    fn status(&self, provider: &str) -> KeyStatus {
        let saved_at = self.entries.lock().unwrap().get(provider).map(|e| e.1);
        KeyStatus {
            configured: saved_at.is_some(),
            saved_at,
        }
    }

    fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys() -> Secrets {
        Secrets::new([("key", "PKTESTKEY"), ("secret", " hush-hush \n")])
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn survives_a_restart_and_never_stores_plain_text() {
        let dir = tempfile::tempdir().unwrap();
        let (vault, key) = (dir.path().join("vault.json"), dir.path().join("vault.key"));
        let v = FileVault::open(&vault, &key).unwrap();
        let mut changes = v.changes();
        v.set("alpaca", &keys(), 7).unwrap();
        assert!(changes.has_changed().unwrap());
        changes.mark_unchanged();
        assert_eq!((mode(&vault), mode(&key)), (0o600, 0o600));
        let text = fs::read_to_string(&vault).unwrap();
        assert!(!text.contains("PKTEST") && !text.contains("hush"));

        let v = FileVault::open(&vault, &key).unwrap();
        assert_eq!(
            v.get("alpaca").unwrap().unwrap().get("secret"),
            Some("hush-hush")
        );
        assert_eq!(v.status("alpaca").saved_at, Some(7));
        assert!(v.get("oanda").unwrap().is_none());
        v.remove("alpaca").unwrap();
        assert!(!v.status("alpaca").configured);
        assert!(!fs::read_to_string(&vault).unwrap().contains("alpaca"));
    }

    #[test]
    fn rejects_wrong_keys_and_swapped_boxes_and_closes_open_files() {
        let dir = tempfile::tempdir().unwrap();
        let (vault, key) = (dir.path().join("v"), dir.path().join("k"));
        FileVault::open(&vault, &key)
            .unwrap()
            .set("alpaca", &keys(), 0)
            .unwrap();

        let swapped = fs::read_to_string(&vault)
            .unwrap()
            .replace("alpaca", "oanda");
        let other = dir.path().join("swapped");
        create_private(&other)
            .unwrap()
            .write_all(swapped.as_bytes())
            .unwrap();
        let v = FileVault::open(&other, &key).unwrap();
        assert!(matches!(v.get("oanda"), Err(VaultError::Locked)));

        let v = FileVault::open(&vault, &dir.path().join("another-key")).unwrap();
        assert!(matches!(v.get("alpaca"), Err(VaultError::Locked)));

        fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).unwrap();
        let v = FileVault::open(&vault, &key).unwrap();
        assert!(v.get("alpaca").unwrap().is_some());
        assert_eq!(mode(&key), 0o600);
    }

    #[test]
    fn damaged_files_do_not_stop_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let (vault, key) = (dir.path().join("v.json"), dir.path().join("k.key"));
        fs::write(&vault, "{").unwrap();
        fs::write(&key, "short").unwrap();
        let v = FileVault::open(&vault, &key).unwrap();
        v.set("alpaca", &keys(), 0).unwrap();
        assert!(v.get("alpaca").unwrap().is_some());
        assert_eq!(fs::read(dir.path().join("k.broken")).unwrap(), b"short");
        assert_eq!(fs::read(dir.path().join("v.broken")).unwrap(), b"{");
    }

    #[test]
    fn debug_hides_everything() {
        assert_eq!(format!("{:?}", keys()), "Secrets(hidden)");
    }

    #[test]
    fn form_errors_name_the_field_only() {
        const FIELDS: &[Field] = &[Field {
            id: "key",
            label: "Key ID",
            help: "",
            secret: false,
            required: true,
        }];
        let check = |s: Secrets| s.check(FIELDS).unwrap_err();
        assert_eq!(check(Secrets::default()), "Key ID is missing.");
        assert_eq!(
            check(Secrets::new([("key", "a\nb")])),
            "Key ID does not look right."
        );
        assert!(!check(Secrets::new([("key", "a"), ("odd", "b")])).contains("odd"));
    }
}
