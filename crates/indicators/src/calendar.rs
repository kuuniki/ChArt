//! Periods used by anchored indicators.

use serde::Deserialize;
use wickit_core::date::{self, DAY};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl Period {
    /// Unix start of the period that holds `t`. Weeks start on Monday.
    pub fn start(self, t: i64) -> i64 {
        let day = t.div_euclid(DAY);
        let first = match self {
            Self::Day => day,
            // 1970-01-01 was a Thursday, so day 4 was a Monday.
            Self::Week => day - (day - 4).rem_euclid(7),
            Self::Month | Self::Quarter | Self::Year => {
                let (y, m, _) = date::civil(day);
                let m = match self {
                    Self::Month => m,
                    Self::Quarter => (m - 1) / 3 * 3 + 1,
                    _ => 1,
                };
                date::day_of(y, m, 1)
            }
        };
        first * DAY
    }
}

/// Which market's days the bars follow.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Market {
    /// Around the clock, in UTC days or from the hour the user chose.
    #[default]
    Always,
    /// New York dates.
    UsStocks,
    /// Days run from 17:00 to 17:00 New York time and carry the date they end on.
    Forex,
}

/// Turns bar times into trading days.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Days {
    pub market: Market,
    pub open_hour: i64,
}

impl Days {
    /// Moves `t` so that its trading day starts at midnight.
    pub fn shift(self, t: i64) -> i64 {
        match self.market {
            Market::Always => shift_day_open(t, self.open_hour),
            Market::Forex => t + date::ny_offset(t) + 7 * 3600,
            Market::UsStocks => {
                let (day, time) = date::ny(t);
                // The first bar of a day opens at 09:30, or at 04:00 with extended hours.
                let first = time == 9 * 3600 + 1800 || time == 4 * 3600;
                day * DAY + if first { 0 } else { time }
            }
        }
    }
}

/// Opens at noon or later belong to the next calendar day.
fn shift_day_open(t: i64, hour: i64) -> i64 {
    if hour < 12 {
        t - hour * 3600
    } else {
        t + (24 - hour) * 3600
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn period_starts() {
        let t = 1_709_210_096; // Thu 2024-02-29 12:34:56
        assert_eq!(Period::Day.start(t), 1_709_164_800);
        assert_eq!(Period::Week.start(t), 1_708_905_600); // Mon 02-26
        assert_eq!(Period::Month.start(t), 1_706_745_600); // 02-01
        assert_eq!(Period::Quarter.start(t), 1_704_067_200); // 01-01
        assert_eq!(Period::Year.start(t), 1_704_067_200);
        assert_eq!(Period::Year.start(-1), -365 * DAY);
    }

    #[test]
    fn starts_are_consistent_over_a_century() {
        for p in [Period::Week, Period::Month, Period::Quarter, Period::Year] {
            for d in 0..36_525 {
                let s = p.start(d * DAY);
                assert!(s <= d * DAY && p.start(s) == s);
                assert!(p.start(s - 1) < s);
            }
        }
    }

    #[test]
    fn a_chosen_opening_hour_moves_the_day() {
        let sunday_22 = 1_704_060_000; // Sun 2023-12-31 22:00
        let monday = 1_704_067_200;
        assert_eq!(Period::Week.start(shift_day_open(sunday_22, 22)), monday);
        assert_eq!(shift_day_open(monday + 5 * 3600, 5), monday);
    }

    #[test]
    fn markets_have_their_own_days() {
        let days = |market| Days {
            market,
            open_hour: 0,
        };
        let at = |s: &str| date::parse_ms(s).unwrap() / 1000;
        let day = |s: &str| at(&format!("{s}T00:00:00Z"));
        // The clocks change on 8 March 2026.
        let fx = days(Market::Forex);
        assert_eq!(fx.shift(at("2026-03-05T22:00:00Z")), day("2026-03-06"));
        assert_eq!(fx.shift(at("2026-03-08T21:00:00Z")), day("2026-03-09"));
        let us = days(Market::UsStocks);
        assert_eq!(us.shift(at("2026-03-06T14:30:00Z")), day("2026-03-06"));
        assert_eq!(us.shift(at("2026-03-09T13:30:00Z")), day("2026-03-09"));
        assert_eq!(us.shift(at("2026-03-09T08:00:00Z")), day("2026-03-09"));
        // Late extended hours fall on the next UTC date.
        let late = us.shift(at("2026-03-07T00:55:00Z"));
        assert_eq!(Period::Day.start(late), day("2026-03-06"));
    }
}
