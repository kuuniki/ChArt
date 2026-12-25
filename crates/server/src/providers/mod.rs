//! Market data sources. Everything above this module only knows the [`Provider`] trait.

use std::{collections::BTreeSet, fmt, time::Duration};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};
use wickit_core::{Bar, Calendar, Timeframe};

use crate::{
    clock,
    vault::{KeyForm, Secrets},
};

pub mod alpaca;
pub mod binance;
pub mod coinbase;
pub mod demo;
mod drive;
mod forex;
pub(crate) mod http;
pub mod hyperliquid;
pub mod kraken;
pub(crate) mod limiter;
mod names;
pub mod oanda;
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
    pub hours: Hours,
    pub volume: Volume,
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
    /// What traded in the last 24 hours, in units of the base, when the source says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f64>,
    /// The market of the same base that traded far more. Set by the search only, never stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busier: Option<String>,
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
    /// Something the user should know, in their words. `native: None` concerns the whole source.
    /// Without a message, an earlier one no longer applies.
    Notice {
        native: Option<String>,
        message: Option<String>,
    },
}

/// Which calendar the page counts down with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hours {
    Always,
    UsStocks,
    Forex,
}

/// What the volume of a source is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Volume {
    /// Traded amounts at one exchange.
    Exchange,
    /// The whole market, except for the newest bars.
    Delayed,
    /// Price changes, not traded amounts.
    Ticks,
}

/// How much of the market the volume of one bar counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    /// Everything that this source ever shows.
    Full,
    /// Full up to 15 minutes ago, one exchange after that.
    Mixed,
    /// One exchange with a few percent of the market's volume.
    IexOnly,
}

impl Coverage {
    pub const fn is_partial(self) -> bool {
        !matches!(self, Self::Full)
    }
}

/// The result of testing keys, in words for the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TestReport {
    pub ok: bool,
    pub message: String,
}

impl TestReport {
    pub fn good(message: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: message.into(),
        }
    }

    pub fn bad(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
        }
    }

    fn from_error(service: &str, e: &ProviderError) -> Self {
        Self::bad(match e {
            ProviderError::Denied(why) => why.clone(),
            ProviderError::Unreachable(why) => {
                format!(
                    "{service} cannot be reached ({why}). Check the server's internet connection."
                )
            }
            ProviderError::Busy => {
                format!("{service} says there were too many requests. Try again in a minute.")
            }
            ProviderError::UnknownSymbol => format!("{service} did not know the test symbol."),
            ProviderError::Unexpected(why) => {
                format!("{service} gave an answer Wickit does not understand ({why}).")
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// Network trouble, a timeout or a 5xx answer.
    Unreachable(String),
    /// The exchange asked us to slow down and kept doing so.
    Busy,
    UnknownSymbol,
    /// Keys are missing or refused. The text is for the user.
    Denied(String),
    /// An answer we could not make sense of.
    Unexpected(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable(why) => write!(f, "unreachable: {why}"),
            Self::Busy => f.write_str("rate limited"),
            Self::UnknownSymbol => f.write_str("unknown symbol"),
            Self::Denied(why) => f.write_str(why),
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

    /// Whether [`Self::symbols`] says how much each market traded when all goes well.
    fn tells_volume(&self) -> bool {
        false
    }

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

    /// Where the bars of a symbol begin and end, and when its market is open.
    fn calendar(&self, _native: &str) -> Calendar {
        Calendar::Utc
    }

    /// Bars labelled before this will not change any more and may be stored.
    fn settled_before(&self, _native: &str, tf: Timeframe) -> i64 {
        // Exchanges may still revise a bar for a moment after it closed.
        tf.bucket(clock::now() - 60)
    }

    fn coverage(&self, _native: &str, _tf: Timeframe, _label: i64) -> Coverage {
        Coverage::Full
    }

    /// First trading date after the newest share split since `since`. Prices stored before it
    /// were adjusted to the old share count and must be loaded again.
    async fn split_since(&self, _native: &str, _since: i64) -> Result<Option<i64>> {
        Ok(None)
    }

    /// The listed symbol behind a variant of it, such as the one with extended hours.
    fn listed<'a>(&self, native: &'a str) -> &'a str {
        native
    }

    /// `None` for sources that need no keys.
    fn key_form(&self) -> Option<KeyForm> {
        None
    }

    /// Ticks when its keys were changed.
    fn key_changes(&self) -> Option<watch::Receiver<u64>> {
        None
    }

    /// Tries the given keys without saving them, or the saved ones when `None`.
    async fn test(&self, _keys: Option<&Secrets>) -> TestReport {
        TestReport::good("This source needs no keys.")
    }
}

/// Everything except weeks, which are always built from days.
const NATIVE: [Timeframe; 8] = [
    Timeframe::M1,
    Timeframe::M5,
    Timeframe::M15,
    Timeframe::M30,
    Timeframe::H1,
    Timeframe::H2,
    Timeframe::H4,
    Timeframe::D1,
];

/// Names that go into URLs with keys attached.
fn plain(native: &str) -> Result<()> {
    if plausible_native(native) && !native.contains('/') {
        Ok(())
    } else {
        Err(ProviderError::UnknownSymbol)
    }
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

/// Volumes are an extra, so the symbol list does not wait long for them.
async fn soon<T>(answer: impl Future<Output = Result<T>>) -> Result<T> {
    tokio::time::timeout(Duration::from_secs(4), answer)
        .await
        .unwrap_or_else(|_| Err(ProviderError::Unreachable("timed out".into())))
}

/// Like [`positive`], but nothing traded is an answer too.
fn amount(s: &str) -> Option<f64> {
    s.parse().ok().filter(|n: &f64| n.is_finite() && *n >= 0.0)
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
