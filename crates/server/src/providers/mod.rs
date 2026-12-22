//! Market data sources. Everything above this module only knows the [`Provider`] trait.

use std::{collections::BTreeSet, fmt};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use wickline_core::{Bar, Timeframe};

pub mod coinbase;
pub mod demo;
mod http;
pub mod kraken;
mod limiter;
mod names;
mod socket;

pub use socket::Backoff;

#[derive(Debug, Clone)]
pub struct ProviderInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub notes: &'static str,
    pub native: &'static [Timeframe],
    /// Bars one upstream request returns. Asking for fewer saves nothing.
    pub page: usize,
    /// True when history reaches back to the listing. False when only the newest `page` bars exist.
    pub deep: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SymbolInfo {
    /// `provider:NATIVE`
    pub id: String,
    pub provider: String,
    pub base: String,
    pub quote: String,
    pub name: String,
    pub tick: f64,
    pub kind: String,
}

impl SymbolInfo {
    pub fn native(&self) -> &str {
        self.id.split_once(':').map_or("", |(_, n)| n)
    }
}

/// One wanted live stream. `tf: None` asks for quotes only.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sub {
    pub native: String,
    pub tf: Option<Timeframe>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Live,
    Connecting,
    Down,
    Idle,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LiveEvent {
    /// Authoritative state of a native bar.
    Bar {
        native: String,
        tf: Timeframe,
        bar: Bar,
    },
    /// `time` is in unix milliseconds. `id` counts up by one per product, so a jump means loss.
    Trade {
        native: String,
        time: i64,
        price: f64,
        size: f64,
        id: u64,
    },
    Quote {
        native: String,
        last: f64,
        open24h: f64,
    },
    /// The stream for this symbol just (re)started: whatever came before it may be missing.
    /// `tf: None` covers every timeframe of the symbol.
    Subscribed {
        native: String,
        tf: Option<Timeframe>,
    },
    Status {
        state: State,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// Network trouble, a timeout or a 5xx answer.
    Unreachable(String),
    /// The exchange asked us to slow down and kept doing so.
    Busy,
    UnknownSymbol,
    /// An answer we could not make sense of.
    Unexpected(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable(why) => write!(f, "unreachable: {why}"),
            Self::Busy => f.write_str("rate limited"),
            Self::UnknownSymbol => f.write_str("unknown symbol"),
            Self::Unexpected(why) => write!(f, "unexpected answer: {why}"),
        }
    }
}

impl std::error::Error for ProviderError {}

pub type Result<T> = std::result::Result<T, ProviderError>;

#[async_trait]
pub trait Provider: Send + Sync + 'static {
    fn info(&self) -> &ProviderInfo;

    async fn symbols(&self) -> Result<Vec<SymbolInfo>>;

    /// The newest `limit` bars with open time < `before` (or up to now when `None`), ascending.
    ///
    /// The result has no holes: an interval missing between the first returned bar and `before`
    /// had no trades. Fewer than `limit` bars means nothing older can be had from here.
    /// With `None`, the last bar may still be forming.
    async fn history(
        &self,
        native: &str,
        tf: Timeframe,
        before: Option<i64>,
        limit: usize,
    ) -> Result<Vec<Bar>>;

    /// Keeps one shared upstream connection matching `wanted` until `wanted` or `out` closes.
    async fn run(&self, wanted: watch::Receiver<BTreeSet<Sub>>, out: mpsc::Sender<LiveEvent>);
}

/// Guards what may end up in upstream URLs and messages.
pub fn plausible_native(native: &str) -> bool {
    !native.is_empty()
        && native.len() <= 32
        && native
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'/' | b'.' | b'_'))
        && !native.contains("..")
        && !native.starts_with('/')
}

const FIAT: [&str; 9] = [
    "USD", "EUR", "GBP", "JPY", "CHF", "CAD", "AUD", "AED", "NZD",
];

fn kind_of(base: &str, quote: &str) -> &'static str {
    if FIAT.contains(&base) && FIAT.contains(&quote) {
        "forex"
    } else {
        "crypto"
    }
}

/// Exchanges send numbers as strings.
fn positive(s: &str) -> Option<f64> {
    s.parse().ok().filter(|n: &f64| n.is_finite() && *n > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natives_cannot_smuggle_urls() {
        assert!(plausible_native("BTC-USD"));
        assert!(plausible_native("BTC/USD"));
        for bad in ["", "../x", "/BTC", "BTC USD", "BTC?x=1", "BTC%2f", "a\"b"] {
            assert!(!plausible_native(bad), "{bad}");
        }
    }
}
