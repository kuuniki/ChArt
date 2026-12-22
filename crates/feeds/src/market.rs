//! What these providers offer on top of [`Provider`].

use async_trait::async_trait;
use serde::Serialize;

use crate::{
    calendar::Calendar,
    mirror::{Bar, Provider, ProviderError, Result, Timeframe},
    vault::{Field, Secrets},
};

/// What the volume of a bar counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Coverage {
    /// Every US exchange.
    Full,
    /// Full up to 15 minutes ago, IEX after that.
    Mixed,
    /// One exchange with about 2.5 % of the market's volume.
    IexOnly,
    /// Price changes, not traded amounts.
    Ticks,
}

impl Coverage {
    /// `None` when there is nothing to warn about.
    pub const fn label(self) -> Option<&'static str> {
        match self {
            Self::Full => None,
            Self::Mixed => Some("Last 15 minutes IEX only, partial volume"),
            Self::IexOnly => Some("IEX only, partial volume"),
            Self::Ticks => Some("Tick volume"),
        }
    }
}

/// Neighbouring bars with the same coverage. `from` and `to` are bar labels, both included.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Span {
    pub from: i64,
    pub to: i64,
    pub coverage: Coverage,
    pub label: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct History {
    pub bars: Vec<Bar>,
    pub spans: Vec<Span>,
}

impl History {
    pub fn new(tagged: impl IntoIterator<Item = (Bar, Coverage)>) -> Self {
        let mut out = Self::default();
        for (bar, coverage) in tagged {
            match out.spans.last_mut() {
                Some(span) if span.coverage == coverage => span.to = bar.t,
                _ => out.spans.push(Span {
                    from: bar.t,
                    to: bar.t,
                    coverage,
                    label: coverage.label(),
                }),
            }
            out.bars.push(bar);
        }
        out
    }
}

/// The result of pressing "Test connection", in words for the user.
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

    pub(crate) fn from_error(service: &str, e: &ProviderError) -> Self {
        Self::bad(match e {
            ProviderError::Denied(why) => why.clone(),
            ProviderError::Unreachable(why) => {
                format!("{service} cannot be reached ({why}). Check the internet connection.")
            }
            ProviderError::Busy => {
                format!("{service} says there were too many requests. Try again in a minute.")
            }
            ProviderError::UnknownSymbol => format!("{service} did not know the test symbol."),
            ProviderError::Unexpected(why) => {
                format!("{service} gave an answer this app does not understand ({why}).")
            }
        })
    }
}

#[async_trait]
pub trait MarketFeed: Provider {
    /// Bar boundaries and opening hours of a symbol.
    fn calendar(&self, native: &str) -> Calendar;

    /// Bars labelled before this will not change any more and may be stored.
    fn settled_before(&self, native: &str, tf: Timeframe) -> i64;

    /// Like [`Provider::history`], with what each bar's volume counts.
    async fn history_tagged(
        &self,
        native: &str,
        tf: Timeframe,
        before: Option<i64>,
        limit: usize,
    ) -> Result<History>;

    /// First trading date (00:00 UTC) after the newest split since `since`. Prices stored before
    /// that date were adjusted to the old share count: delete them and load them again.
    async fn split_since(&self, _native: &str, _since: i64) -> Result<Option<i64>> {
        Ok(None)
    }

    /// The Settings form.
    fn fields(&self) -> &'static [Field];

    /// Tries the given keys without saving them, or the saved ones when `None`.
    async fn test(&self, keys: Option<&Secrets>) -> TestReport;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_join_equal_neighbours() {
        let bar = |t| Bar::new(t, 1.0, 1.0, 1.0, 1.0, 1.0);
        let h = History::new([
            (bar(1), Coverage::Full),
            (bar(2), Coverage::Full),
            (bar(3), Coverage::Mixed),
            (bar(4), Coverage::IexOnly),
        ]);
        assert_eq!(h.bars.len(), 4);
        assert_eq!((h.spans[0].from, h.spans[0].to), (1, 2));
        assert_eq!(h.spans[0].label, None);
        assert_eq!(h.spans[2].label, Some("IEX only, partial volume"));
    }
}
