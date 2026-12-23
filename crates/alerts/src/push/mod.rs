//! Web Push: message encryption (RFC 8291), sender identity (RFC 8292) and delivery (RFC 8030).
//!
//! Only endpoints of the known push services are accepted, because the endpoint comes from the
//! browser and the server would otherwise POST wherever it is told to.

mod encrypt;
mod endpoint;
mod message;
mod sender;
mod transport;
mod vapid;

use std::fmt;

use base64::{
    Engine,
    alphabet::URL_SAFE,
    engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig},
};

pub use encrypt::{MAX_PLAINTEXT, encrypt};
pub use endpoint::{Endpoint, PushSubscription};
pub use message::PushMessage;
pub use sender::{BoxFuture, Delivery, Options, PushSender, Request, Response, Transport, Urgency};
pub use transport::ReqwestTransport;
pub use vapid::VapidKey;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushError {
    /// Not an HTTPS URL of a known push service.
    Endpoint,
    /// `p256dh` or `auth` of the subscription is malformed.
    SubscriptionKeys,
    /// The stored VAPID private key cannot be read.
    VapidKey,
    /// The VAPID contact must be `mailto:someone@domain` or an https URL; Apple rejects others.
    Contact,
    PayloadTooLarge,
    /// The app address that the device gave is not usable.
    Site,
    /// The system has no randomness, or a cipher failed.
    Crypto,
}

impl fmt::Display for PushError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Endpoint => "This browser's notification service is not supported.",
            Self::SubscriptionKeys => "The browser sent incomplete notification keys. Turn notifications off and on again.",
            Self::VapidKey => "The saved notification key is damaged.",
            Self::Contact => "The notification contact must be a mailto: address or an https link.",
            Self::Site => "This device sent an address for the app that cannot be opened.",
            Self::PayloadTooLarge => "The notification text is too long.",
            Self::Crypto => "The notification could not be encrypted.",
        })
    }
}

impl std::error::Error for PushError {}

/// Unpadded base64url that also reads padded input, which some browsers' polyfills produce.
const B64: GeneralPurpose = GeneralPurpose::new(
    &URL_SAFE,
    GeneralPurposeConfig::new()
        .with_encode_padding(false)
        .with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

pub(crate) fn b64(bytes: impl AsRef<[u8]>) -> String {
    B64.encode(bytes)
}

pub(crate) fn unb64(text: &str) -> Option<Vec<u8>> {
    B64.decode(text).ok()
}
