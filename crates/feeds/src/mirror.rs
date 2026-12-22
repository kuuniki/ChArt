//! Copies of types that live in `wickline-core` and `wickline-server::providers`.
//!
//! This module exists only because those crates are not merged here yet. On merge, delete it and
//! re-export the originals under the same names. The three lines marked `ADDED` do not exist in
//! the server yet and have to be added there.

use std::{collections::BTreeSet, fmt, time::Duration};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};

/// One candle. `t` is the open time in unix seconds, UTC.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    pub t: i64,
    pub o: f64,
    pub h: f64,
    pub l: f64,
    pub c: f64,
    pub v: f64,
}

impl Bar {
    pub const fn new(t: i64, o: f64, h: f64, l: f64, c: f64, v: f64) -> Self {
        Self { t, o, h, l, c, v }
    }

    /// Extends this bar with a later one, keeping `t` and `o`.
    pub fn absorb(&mut self, later: &Bar) {
        self.h = self.h.max(later.h);
        self.l = self.l.min(later.l);
        self.c = later.c;
        self.v += later.v;
    }

    pub fn is_sane(&self) -> bool {
        [self.o, self.h, self.l, self.c]
            .iter()
            .all(|p| p.is_finite() && *p > 0.0)
            && self.v.is_finite()
            && self.v >= 0.0
            && self.l <= self.o.min(self.c)
            && self.h >= self.o.max(self.c)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Timeframe {
    #[serde(rename = "1m")]
    M1,
    #[serde(rename = "5m")]
    M5,
    #[serde(rename = "15m")]
    M15,
    #[serde(rename = "30m")]
    M30,
    #[serde(rename = "1h")]
    H1,
    #[serde(rename = "2h")]
    H2,
    #[serde(rename = "4h")]
    H4,
    #[serde(rename = "1D")]
    D1,
    #[serde(rename = "1W")]
    W1,
}

impl Timeframe {
    pub const fn secs(self) -> i64 {
        match self {
            Self::M1 => 60,
            Self::M5 => 300,
            Self::M15 => 900,
            Self::M30 => 1_800,
            Self::H1 => 3_600,
            Self::H2 => 7_200,
            Self::H4 => 14_400,
            Self::D1 => 86_400,
            Self::W1 => 604_800,
        }
    }

    /// Open time of the UTC bar that contains `t`; weeks start on Monday.
    pub const fn bucket(self, t: i64) -> i64 {
        let offset = match self {
            Self::W1 => 4 * 86_400,
            _ => 0,
        };
        t - (t - offset).rem_euclid(self.secs())
    }
}

#[derive(Debug, Clone)]
pub struct ProviderInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub notes: &'static str,
    pub native: &'static [Timeframe],
    /// Bars one upstream request returns. Asking for fewer saves nothing.
    pub page: usize,
    /// True when history reaches back to the listing.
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
    Subscribed {
        native: String,
        tf: Option<Timeframe>,
    },
    Status {
        state: State,
    },
    /// ADDED. Bars of `native` that end at or before `time` (unix seconds) hold full-market
    /// volume; later ones are IEX only.
    FullThrough { native: String, time: i64 },
    /// ADDED. A sentence for the user: about one symbol, or about the whole feed when `None`.
    Notice {
        native: Option<String>,
        message: String,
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
    /// ADDED. Keys are missing, wrong or not allowed to do this. The text is meant for the user.
    Denied(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable(why) => write!(f, "unreachable: {why}"),
            Self::Busy => f.write_str("rate limited"),
            Self::UnknownSymbol => f.write_str("unknown symbol"),
            Self::Unexpected(why) => write!(f, "unexpected answer: {why}"),
            Self::Denied(why) => f.write_str(why),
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
    /// Fewer than `limit` bars means nothing older can be had from here.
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

/// Exponential with full jitter in the upper half, so many clients do not return in step.
#[derive(Debug, Clone)]
pub struct Backoff {
    first: Duration,
    max: Duration,
    failures: u32,
}

impl Backoff {
    pub fn new(first: Duration, max: Duration) -> Self {
        Self {
            first,
            max,
            failures: 0,
        }
    }

    pub fn reset(&mut self) {
        self.failures = 0;
    }

    /// True once retrying has gone on long enough to call the feed down.
    pub fn is_down(&self) -> bool {
        self.failures >= 3
    }

    pub fn next(&mut self) -> Duration {
        let full = self
            .first
            .saturating_mul(1 << self.failures.min(16))
            .min(self.max);
        self.failures += 1;
        full.mul_f64(0.5 + fastrand::f64() / 2.0)
    }
}
