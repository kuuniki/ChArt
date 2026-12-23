//! Sends notifications to the devices, and keeps trying until they took them.

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use futures_util::StreamExt as _;
use sha2::{Digest as _, Sha256};
use tokio::sync::Notify;
use wickit_alerts::{
    Firing,
    push::{
        Delivery as Outcome, Options, PushMessage, PushSender, PushSubscription, Transport,
        VapidKey,
    },
};

use super::db::{Delivery, Device};
use crate::{
    accounts::UserId,
    clock,
    store::Store,
    vault::{Credentials, Secrets},
};

/// Where the key that signs our notifications is kept in the vault.
const SLOT: &str = "push";
/// Push services want to know whom to write to about a misbehaving server. Nobody reads this one,
/// because nothing about the owner should leave the server without being asked for.
pub const CONTACT: &str = "mailto:wickit@example.com";
/// A notification older than this says nothing worth waking a phone for.
const STALE: i64 = 86_400;
const AT_ONCE: usize = 4;

type Sender = PushSender<Arc<dyn Transport>>;

pub struct Post {
    store: Arc<Store>,
    vault: Arc<dyn Credentials>,
    transport: Arc<dyn Transport>,
    contact: String,
    sender: Mutex<Option<Arc<Sender>>>,
    wake: Notify,
}

impl Post {
    pub fn new(
        store: Arc<Store>,
        vault: Arc<dyn Credentials>,
        transport: Arc<dyn Transport>,
        contact: String,
    ) -> Self {
        Self {
            store,
            vault,
            transport,
            contact,
            sender: Mutex::default(),
            wake: Notify::new(),
        }
    }

    /// The key is made on first use and then never changes: browsers tie themselves to it.
    fn sender(&self) -> Result<Arc<Sender>, String> {
        // Held to the end, or two first uses would each make a key.
        let mut kept = self.sender.lock().unwrap();
        if let Some(sender) = &*kept {
            return Ok(sender.clone());
        }
        let words = |e: &dyn std::fmt::Display| e.to_string();
        let saved = self.vault.get(SLOT).map_err(|e| words(&e))?;
        let key = match saved.as_ref().and_then(|s| s.get("key")) {
            Some(text) => VapidKey::from_private_string(text).map_err(|e| words(&e))?,
            None => {
                let key = VapidKey::generate().map_err(|e| words(&e))?;
                let secrets = Secrets::new([("key", key.to_private_string())]);
                self.vault
                    .set(SLOT, &secrets, clock::now())
                    .map_err(|e| words(&e))?;
                key
            }
        };
        let sender = PushSender::new(self.transport.clone(), key, &self.contact);
        let sender = Arc::new(sender.map_err(|e| words(&e))?);
        *kept = Some(sender.clone());
        Ok(sender)
    }

    pub fn public_key(&self) -> Result<String, String> {
        self.sender().map(|s| s.public_key().to_owned())
    }

    /// Something new may be waiting.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// Tells every device of someone but the one of this session, without trying again.
    pub async fn tell_others(&self, user: UserId, session: String, message: &PushMessage) {
        let devices = self
            .store
            .call(move |s| s.other_devices(user, &session))
            .await;
        for device in devices.unwrap_or_default() {
            // What went wrong is in the log and in the list of devices.
            let _ = self.send(&device, message).await;
        }
    }

    /// Runs until the task is aborted. `changed` is told when a device turned out to be gone.
    pub async fn run(&self, changed: impl Fn(UserId)) {
        loop {
            match self.round(&changed).await {
                Ok(()) => {}
                Err(e) => tracing::error!(error = %e, "notifications could not be read"),
            }
            let next = self.store.call(|s| s.next_due()).await.ok().flatten();
            let wait = next.map_or(600, |due| (due - clock::now()).clamp(1, 600));
            tokio::select! {
                () = self.wake.notified() => {}
                () = tokio::time::sleep(Duration::from_secs(wait as u64)) => {}
            }
        }
    }

    async fn round(&self, changed: &impl Fn(UserId)) -> rusqlite::Result<()> {
        let now = clock::now();
        let due = self.store.call(move |s| s.due(now)).await?;
        let results = futures_util::stream::iter(due)
            .map(|d| self.deliver(d, changed))
            .buffer_unordered(AT_ONCE)
            .collect::<Vec<_>>()
            .await;
        results.into_iter().collect()
    }

    async fn deliver(&self, d: Delivery, changed: &impl Fn(UserId)) -> rusqlite::Result<()> {
        let now = clock::now();
        let (firing, device) = (d.firing, d.device.id.clone());
        if let Err(e) = self.sender() {
            // The vault is locked. Nothing is lost: it is tried again.
            tracing::error!(error = %e, "notifications cannot be signed");
            let later = move |s: &Store| s.postpone(&firing, &device, now + 600);
            return self.store.call(later).await;
        }
        let message = serde_json::from_str(&d.json).map(|f: Firing| PushMessage::from_firing(&f));
        let outcome = match message {
            Ok(message) if d.at + STALE > now => self.send(&d.device, &message).await,
            _ => {
                return self
                    .store
                    .call(move |s| s.delivered(&firing, &device))
                    .await;
            }
        };
        let name = &d.device.name;
        match outcome {
            Ok(Outcome::Later { after, reason }) => {
                tracing::warn!(device = %name, %reason, "notification waits for another try");
                let due = now + after.as_secs() as i64;
                self.store
                    .call(move |s| s.postpone(&firing, &device, due))
                    .await
            }
            _ => {
                if matches!(outcome, Ok(Outcome::Gone)) {
                    changed(d.user);
                }
                self.store
                    .call(move |s| s.delivered(&firing, &device))
                    .await
            }
        }
    }

    /// Sends one message to one device and notes how it went.
    pub async fn send(&self, device: &Device, message: &PushMessage) -> Result<Outcome, String> {
        let now = clock::now();
        let sender = self.sender()?;
        let subscription: PushSubscription = serde_json::from_str(&device.json)
            .map_err(|_| "This device has to turn notifications on again.".to_owned())?;
        let site = device
            .site
            .parse()
            .map_err(|_| "The address of this device cannot be read.".to_owned())?;
        let outcome = sender
            .send(&subscription, &site, message, Options::default(), now)
            .await
            .map_err(|e| e.to_string());
        let id = device.id.clone();
        let noted = match &outcome {
            Ok(Outcome::Delivered) => {
                self.store
                    .call(move |s| s.note_device(&id, Some(now), None))
                    .await
            }
            Ok(Outcome::Gone) => {
                tracing::info!(device = %device.name, "device turned notifications off");
                self.store.call(move |s| s.remove_device(&id)).await
            }
            Ok(Outcome::Rejected { status, reason }) => {
                tracing::error!(device = %device.name, status, %reason, "notification refused");
                let why = format!("Refused by the notification service ({status}).");
                self.store
                    .call(move |s| s.note_device(&id, None, Some(&why)))
                    .await
            }
            Ok(Outcome::Later { .. }) => {
                self.store
                    .call(move |s| {
                        s.note_device(
                            &id,
                            None,
                            Some("The notification service cannot be reached."),
                        )
                    })
                    .await
            }
            Err(e) => {
                tracing::error!(device = %device.name, error = %e, "notification failed");
                Ok(())
            }
        };
        if let Err(e) = noted {
            tracing::error!(error = %e, "device could not be updated");
        }
        outcome
    }
}

/// A short name for a push address that does not give the address away.
pub fn device_id(endpoint: &str) -> String {
    let hash = Sha256::digest(endpoint.as_bytes());
    hash.iter().take(9).map(|b| format!("{b:02x}")).collect()
}
