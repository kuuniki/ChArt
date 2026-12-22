use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

const DAY: i64 = 86_400;
const WEEK: i64 = 7 * DAY;
/// 1970-01-01 was a Thursday, so the first Monday is four days after the epoch.
const FIRST_MONDAY: i64 = 4 * DAY;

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
    pub const ALL: [Timeframe; 9] = [
        Self::M1,
        Self::M5,
        Self::M15,
        Self::M30,
        Self::H1,
        Self::H2,
        Self::H4,
        Self::D1,
        Self::W1,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::M1 => "1m",
            Self::M5 => "5m",
            Self::M15 => "15m",
            Self::M30 => "30m",
            Self::H1 => "1h",
            Self::H2 => "2h",
            Self::H4 => "4h",
            Self::D1 => "1D",
            Self::W1 => "1W",
        }
    }

    pub const fn secs(self) -> i64 {
        match self {
            Self::M1 => 60,
            Self::M5 => 300,
            Self::M15 => 900,
            Self::M30 => 1_800,
            Self::H1 => 3_600,
            Self::H2 => 7_200,
            Self::H4 => 14_400,
            Self::D1 => DAY,
            Self::W1 => WEEK,
        }
    }

    /// Open time of the bar that contains `t`.
    pub const fn bucket(self, t: i64) -> i64 {
        let offset = match self {
            Self::W1 => FIRST_MONDAY,
            _ => 0,
        };
        t - (t - offset).rem_euclid(self.secs())
    }

    /// Open time of the bar after the one that contains `t`.
    pub const fn next_bucket(self, t: i64) -> i64 {
        self.bucket(t) + self.secs()
    }

    /// Smallest bar boundary that is not before `t`.
    pub const fn ceil(self, t: i64) -> i64 {
        let start = self.bucket(t);
        if start == t { t } else { start + self.secs() }
    }

    /// The native timeframe to build `self` from: itself when available, otherwise the largest
    /// that divides it. Weekly bars only ever come from daily ones.
    pub fn base(self, native: &[Timeframe]) -> Option<Timeframe> {
        if self == Self::W1 {
            return native.contains(&Self::D1).then_some(Self::D1);
        }
        native
            .iter()
            .copied()
            .filter(|n| *n <= self && self.secs() % n.secs() == 0)
            .max()
    }
}

impl fmt::Display for Timeframe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownTimeframe;

impl fmt::Display for UnknownTimeframe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("unknown timeframe")
    }
}

impl std::error::Error for UnknownTimeframe {}

impl FromStr for Timeframe {
    type Err = UnknownTimeframe;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|tf| tf.as_str() == s)
            .ok_or(UnknownTimeframe)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 2024-01-01 00:00 UTC was a Monday.
    const MONDAY: i64 = 1_704_067_200;

    #[test]
    fn weeks_start_on_monday() {
        let w = Timeframe::W1;
        assert_eq!(w.bucket(MONDAY), MONDAY);
        assert_eq!(w.bucket(MONDAY - 1), MONDAY - WEEK);
        assert_eq!(w.bucket(MONDAY + 6 * DAY + 86_399), MONDAY);
        assert_eq!(w.next_bucket(MONDAY + 3 * DAY), MONDAY + WEEK);
        assert_eq!(w.bucket(0), FIRST_MONDAY - WEEK);
    }

    #[test]
    fn plain_buckets_floor_to_their_size() {
        for tf in Timeframe::ALL.into_iter().filter(|t| *t != Timeframe::W1) {
            let start = MONDAY;
            assert_eq!(tf.bucket(start), start, "{tf}");
            assert_eq!(tf.bucket(start + tf.secs() - 1), start, "{tf}");
            assert_eq!(tf.bucket(start + tf.secs()), start + tf.secs(), "{tf}");
            assert_eq!(tf.bucket(-1), -tf.secs(), "{tf}");
        }
    }

    #[test]
    fn ceil_keeps_boundaries() {
        assert_eq!(Timeframe::H4.ceil(MONDAY), MONDAY);
        assert_eq!(Timeframe::H4.ceil(MONDAY + 1), MONDAY + 14_400);
        assert_eq!(Timeframe::W1.ceil(MONDAY + DAY), MONDAY + WEEK);
    }

    #[test]
    fn base_is_largest_divisor_and_weekly_is_daily() {
        use Timeframe::*;
        let coinbase = [M1, M5, M15, H1, D1];
        assert_eq!(M30.base(&coinbase), Some(M15));
        assert_eq!(H2.base(&coinbase), Some(H1));
        assert_eq!(H4.base(&coinbase), Some(H1));
        assert_eq!(D1.base(&coinbase), Some(D1));
        assert_eq!(W1.base(&coinbase), Some(D1));
        assert_eq!(W1.base(&[H4, W1]), None);
        assert_eq!(M1.base(&[M5]), None);
    }

    #[test]
    fn names_round_trip() {
        for tf in Timeframe::ALL {
            assert_eq!(tf.as_str().parse(), Ok(tf));
            assert_eq!(serde_json::to_string(&tf).unwrap(), format!("\"{tf}\""));
        }
        assert!("1d".parse::<Timeframe>().is_err());
        assert!("1M".parse::<Timeframe>().is_err());
    }
}
