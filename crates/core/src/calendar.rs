//! Where bars start and end in markets that do not trade around the clock.
//!
//! A bar is identified by its label, the `t` on the wire:
//! * intraday bars: the instant they open;
//! * daily bars: 00:00 UTC of the trading date, so weeks and chart axes need no time zone;
//! * weekly bars: 00:00 UTC of that week's Monday.

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
};

use crate::{
    Bar, Timeframe,
    date::{self, DAY, day_of, last_weekday, nth_weekday, ny, ny_time, weekday},
};

const HOUR: i64 = 3600;
/// Forex days run from 17:00 to 17:00 New York time.
const FX_ROLL: i64 = 17 * HOUR;

/// Trading hours of one US stock market day, in seconds since New York midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hours {
    pub open: i64,
    pub close: i64,
    pub early: i64,
    pub late: i64,
}

impl Hours {
    const FULL: Self = Self {
        open: 9 * HOUR + 1800,
        close: 16 * HOUR,
        early: 4 * HOUR,
        late: 20 * HOUR,
    };
    const HALF: Self = Self {
        close: 13 * HOUR,
        late: 17 * HOUR,
        ..Self::FULL
    };
}

#[derive(Debug)]
struct Table {
    from: i64,
    to: i64,
    days: HashMap<i64, Hours>,
}

/// US stock market days. Computed from the exchange's holiday rules until the official calendar
/// is loaded, which also knows about days of mourning and storms.
#[derive(Debug, Default)]
pub struct UsDays(RwLock<Option<Table>>);

impl UsDays {
    /// Every trading day in `from..=to`; days in that range that are absent count as closed.
    pub fn load(&self, from: i64, to: i64, days: HashMap<i64, Hours>) {
        *self.0.write().unwrap() = Some(Table { from, to, days });
    }

    pub fn is_loaded(&self) -> bool {
        self.0.read().unwrap().is_some()
    }

    pub fn hours(&self, day: i64) -> Option<Hours> {
        if let Some(table) = &*self.0.read().unwrap()
            && (table.from..=table.to).contains(&day)
        {
            return table.days.get(&day).copied();
        }
        by_rule(day)
    }
}

/// The New York Stock Exchange's published holiday rules, from 2016 on.
fn by_rule(day: i64) -> Option<Hours> {
    let wd = weekday(day);
    if wd > 4 {
        return None;
    }
    let (y, m, d) = date::civil(day);
    let thanksgiving = nth_weekday(y, 11, 3, 4);
    let mut closed = vec![
        nth_weekday(y, 1, 0, 3),
        nth_weekday(y, 2, 0, 3),
        easter(y) - 2,
        last_weekday(y, 5, 0),
        nth_weekday(y, 9, 0, 1),
        thanksgiving,
        // Days of mourning for presidents Bush and Carter.
        day_of(2018, 12, 5),
        day_of(2025, 1, 9),
    ];
    // A holiday on a Sunday moves to Monday, one on a Saturday to Friday.
    let observed = |day: i64| match weekday(day) {
        5 => day - 1,
        6 => day + 1,
        _ => day,
    };
    closed.extend([observed(day_of(y, 7, 4)), observed(day_of(y, 12, 25))]);
    if y >= 2022 {
        closed.push(observed(day_of(y, 6, 19)));
    }
    let new_year = day_of(y, 1, 1);
    // A Saturday New Year is not moved into the old year.
    closed.push(if weekday(new_year) == 6 {
        new_year + 1
    } else {
        new_year
    });
    if closed.contains(&day) {
        return None;
    }
    let half = day == thanksgiving + 1 || (m, d) == (7, 3) || (m, d) == (12, 24);
    Some(if half { Hours::HALF } else { Hours::FULL })
}

/// Gregorian Easter Sunday (Meeus, Jones and Butcher).
fn easter(y: i64) -> i64 {
    let (a, b, c) = (y % 19, y / 100, y % 100);
    let h = (19 * a + b - b / 4 - (b - (b + 8) / 25 + 1) / 3 + 15) % 30;
    let l = (32 + 2 * (b % 4) + 2 * (c / 4) - h - c % 4) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    day_of(y, n / 31, n % 31 + 1)
}

#[derive(Debug, Clone)]
pub enum Calendar {
    /// Crypto: plain UTC buckets, always open.
    Utc,
    /// Intraday bars count from the 09:30 New York open, or from 04:00 with extended hours.
    UsStocks { extended: bool, days: Arc<UsDays> },
    /// Closed from Friday 17:00 to Sunday 17:00 New York time. 2 h and 4 h bars count from 17:00.
    Forex,
}

impl Calendar {
    /// Label of the `tf` bar that contains the instant `t`.
    pub fn bucket(&self, tf: Timeframe, t: i64) -> i64 {
        let day = match self {
            Self::Utc => return tf.bucket(t),
            Self::UsStocks { .. } => ny(t).0,
            Self::Forex => (t + date::ny_offset(t) + DAY - FX_ROLL).div_euclid(DAY),
        };
        if tf >= Timeframe::D1 {
            return tf.bucket(day * DAY);
        }
        let anchor = match self {
            Self::UsStocks { extended, days } => {
                let hours = days.hours(day).unwrap_or(Hours::FULL);
                ny_time(day, if *extended { hours.early } else { hours.open })
            }
            _ => ny_time(day - 1, FX_ROLL),
        };
        t - (t - anchor).rem_euclid(tf.secs())
    }

    /// Label of the `tf` bar that the `base` bar labelled `label` belongs to.
    pub fn rebucket(&self, base: Timeframe, tf: Timeframe, label: i64) -> i64 {
        if base == tf {
            label
        } else if base >= Timeframe::D1 {
            tf.bucket(label)
        } else {
            self.bucket(tf, label)
        }
    }

    /// The instants when the bar labelled `label` opens and closes.
    pub fn span(&self, tf: Timeframe, label: i64) -> (i64, i64) {
        let day = label.div_euclid(DAY);
        match (self, tf) {
            (Self::Utc, _) => (label, label + tf.secs()),
            (_, Timeframe::W1) => {
                let mut open_days = (day..day + 7).filter(|d| self.day_span(*d).is_some());
                match (open_days.next(), open_days.next_back()) {
                    (Some(first), last) => (
                        self.day_or_default(first).0,
                        self.day_or_default(last.unwrap_or(first)).1,
                    ),
                    _ => (self.day_or_default(day).0, self.day_or_default(day + 4).1),
                }
            }
            (_, Timeframe::D1) => self.day_or_default(day),
            _ => {
                let end = label + tf.secs();
                let close = self
                    .day_or_default(self.bucket(Timeframe::D1, label) / DAY)
                    .1;
                (label, if close > label { end.min(close) } else { end })
            }
        }
    }

    /// Label of the first bar after the one labelled `label`, for countdowns and empty chart space.
    pub fn next(&self, tf: Timeframe, label: i64) -> i64 {
        if matches!(self, Self::Utc) || tf == Timeframe::W1 {
            return label + tf.secs();
        }
        let (_, close) = self.span(tf, label);
        if tf < Timeframe::D1 && self.is_open(close) {
            return close;
        }
        let day = self.rebucket(tf, Timeframe::D1, label) / DAY;
        // Bounded, although no market has ever been closed this long.
        let mut days = (day + 1..day + 30).filter_map(|d| Some((d, self.day_span(d)?.0)));
        match days.next() {
            Some((day, _)) if tf == Timeframe::D1 => day * DAY,
            Some((_, open)) => open,
            None => label + tf.secs(),
        }
    }

    pub fn is_open(&self, t: i64) -> bool {
        self.overlaps(t, t + 1)
    }

    /// Whether the market is open at any time in `from..to`.
    pub fn overlaps(&self, from: i64, to: i64) -> bool {
        if matches!(self, Self::Utc) {
            return from < to;
        }
        let first = self.bucket(Timeframe::D1, from) / DAY;
        let last = self.bucket(Timeframe::D1, to - 1) / DAY;
        (first..=last).any(|day| {
            self.day_span(day)
                .is_some_and(|(open, close)| from < close && open < to)
        })
    }

    /// Opening and closing instant of a trading date, `None` when it is not one.
    fn day_span(&self, day: i64) -> Option<(i64, i64)> {
        match self {
            Self::Utc => Some((day * DAY, day * DAY + DAY)),
            Self::UsStocks { extended, days } => days.hours(day).map(|h| {
                let (open, close) = if *extended {
                    (h.early, h.late)
                } else {
                    (h.open, h.close)
                };
                (ny_time(day, open), ny_time(day, close))
            }),
            Self::Forex => {
                (weekday(day) < 5).then(|| (ny_time(day - 1, FX_ROLL), ny_time(day, FX_ROLL)))
            }
        }
    }

    fn day_or_default(&self, day: i64) -> (i64, i64) {
        self.day_span(day).unwrap_or_else(|| match self {
            Self::Forex => (ny_time(day - 1, FX_ROLL), ny_time(day, FX_ROLL)),
            _ => (
                ny_time(day, Hours::FULL.open),
                ny_time(day, Hours::FULL.close),
            ),
        })
    }

    /// Smallest `tf` label that is not before the label `t`.
    pub fn ceil(&self, tf: Timeframe, t: i64) -> i64 {
        if matches!(self, Self::Utc) || tf >= Timeframe::D1 {
            return tf.ceil(t);
        }
        let start = self.bucket(tf, t);
        if start == t { t } else { start + tf.secs() }
    }

    /// Folds ascending `base` bars into `tf` bars. A bar whose first parts are missing from the
    /// input comes out partial; the caller decides whether to keep it.
    pub fn aggregate(&self, base: Timeframe, tf: Timeframe, bars: &[Bar]) -> Vec<Bar> {
        let mut out: Vec<Bar> = Vec::new();
        for bar in bars {
            let label = self.rebucket(base, tf, bar.t);
            match out.last_mut() {
                Some(last) if last.t == label => last.absorb(bar),
                _ => out.push(Bar { t: label, ..*bar }),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Timeframe::*;

    fn at(s: &str) -> i64 {
        date::parse_ms(s).unwrap() / 1000
    }

    fn day(s: &str) -> i64 {
        date::parse_day(s).unwrap()
    }

    fn stocks(extended: bool) -> Calendar {
        Calendar::UsStocks {
            extended,
            days: Arc::default(),
        }
    }

    #[test]
    fn holidays_and_half_days() {
        // The exchange's published lists for 2024 to 2026.
        for closed in [
            "2024-01-01",
            "2024-01-15",
            "2024-02-19",
            "2024-03-29",
            "2024-05-27",
            "2024-06-19",
            "2024-07-04",
            "2024-09-02",
            "2024-11-28",
            "2024-12-25",
            "2025-01-09",
            "2025-04-18",
            "2026-04-03",
            "2026-06-19",
            "2026-07-03",
            "2026-11-26",
            "2026-12-25",
            "2021-12-24",
            "2022-12-26",
            "2023-01-02",
        ] {
            assert_eq!(by_rule(day(closed)), None, "{closed}");
        }
        for half in [
            "2024-07-03",
            "2024-11-29",
            "2024-12-24",
            "2025-07-03",
            "2025-11-28",
            "2025-12-24",
            "2026-11-27",
            "2026-12-24",
            "2023-07-03",
        ] {
            assert_eq!(by_rule(day(half)), Some(Hours::HALF), "{half}");
        }
        for full in ["2021-12-31", "2026-07-02", "2026-12-23", "2020-06-19"] {
            assert_eq!(by_rule(day(full)), Some(Hours::FULL), "{full}");
        }
    }

    #[test]
    fn official_calendar_wins() {
        let days = UsDays::default();
        let (a, b) = (day("2026-12-21"), day("2026-12-24"));
        days.load(a, b, HashMap::from([(a, Hours::HALF)]));
        assert_eq!(days.hours(a), Some(Hours::HALF));
        assert_eq!(days.hours(a + 1), None);
        assert_eq!(days.hours(b + 7), Some(Hours::FULL));
    }

    #[test]
    fn stock_hours_count_from_the_open_across_dst() {
        let cal = stocks(false);
        for (t, h1, h4) in [
            // Winter, then the first Monday of summer time.
            (
                "2026-03-06T17:10:00Z",
                "2026-03-06T16:30:00Z",
                "2026-03-06T14:30:00Z",
            ),
            (
                "2026-03-09T17:40:00Z",
                "2026-03-09T17:30:00Z",
                "2026-03-09T17:30:00Z",
            ),
        ] {
            assert_eq!(cal.bucket(H1, at(t)), at(h1), "{t}");
            assert_eq!(cal.bucket(H4, at(t)), at(h4), "{t}");
        }
        // The last bars of the day are short.
        let last = at("2026-03-09T19:30:00Z");
        assert_eq!(cal.span(H1, last), (last, at("2026-03-09T20:00:00Z")));
        assert_eq!(cal.next(H1, last), at("2026-03-10T13:30:00Z"));
        // Friday to Monday.
        assert_eq!(
            cal.next(M15, at("2026-03-06T20:45:00Z")),
            at("2026-03-09T13:30:00Z")
        );
        // A half day ends at 13:00.
        let half = at("2026-12-24T17:30:00Z");
        assert_eq!(cal.span(H1, half).1, at("2026-12-24T18:00:00Z"));
        assert!(!cal.is_open(at("2026-12-24T18:00:00Z")));
        assert_eq!(cal.next(H1, half), at("2026-12-28T14:30:00Z"));
    }

    #[test]
    fn extended_hours_count_from_four() {
        let cal = stocks(true);
        let t = at("2026-03-09T13:35:00Z");
        assert_eq!(cal.bucket(H1, t), at("2026-03-09T13:00:00Z"));
        assert_eq!(cal.bucket(H4, t), at("2026-03-09T12:00:00Z"));
        assert!(cal.is_open(at("2026-03-09T08:00:00Z")));
        assert!(!cal.is_open(at("2026-03-09T07:59:59Z")));
        assert!(!cal.is_open(at("2026-03-10T00:00:00Z")));
    }

    #[test]
    fn stock_days_and_weeks_are_dates() {
        let cal = stocks(false);
        let monday = day("2026-03-09") * DAY;
        assert_eq!(cal.bucket(D1, at("2026-03-10T00:30:00Z")), monday);
        assert_eq!(cal.bucket(W1, at("2026-03-13T19:00:00Z")), monday);
        assert_eq!(cal.rebucket(D1, W1, monday + 4 * DAY), monday);
        assert_eq!(
            cal.span(W1, monday),
            (at("2026-03-09T13:30:00Z"), at("2026-03-13T20:00:00Z"))
        );
        // Good Friday 2026 is 3 April.
        assert_eq!(
            cal.next(D1, day("2026-04-02") * DAY),
            day("2026-04-06") * DAY
        );
    }

    #[test]
    fn forex_days_start_at_seventeen() {
        let cal = Calendar::Forex;
        let monday = day("2026-03-09") * DAY;
        // Sunday 17:00 New York belongs to Monday. Clocks changed that morning.
        let open = at("2026-03-08T21:00:00Z");
        assert_eq!(cal.bucket(D1, open), monday);
        assert_eq!(cal.span(D1, monday), (open, open + DAY));
        assert_eq!(cal.bucket(H4, open + 5 * HOUR), open + 4 * HOUR);
        assert_eq!(cal.bucket(W1, open), monday);
        assert!(!cal.is_open(open - 1));
        assert!(cal.is_open(at("2026-03-06T21:59:59Z")));
        assert!(!cal.is_open(at("2026-03-06T22:00:00Z")));
        assert_eq!(cal.next(H4, at("2026-03-06T18:00:00Z")), open);
        assert_eq!(cal.bucket(H1, open + 90), open);
    }

    #[test]
    fn half_hours_fold_into_session_hours() {
        let open = at("2026-03-09T13:30:00Z");
        let bars: Vec<Bar> = (0..13)
            .map(|i| {
                let p = 10.0 + i as f64;
                Bar::new(open + i * 1800, p, p + 1.0, p - 1.0, p, 1.0)
            })
            .collect();
        let out = stocks(false).aggregate(M30, H4, &bars);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0], Bar::new(open, 10.0, 18.0, 9.0, 17.0, 8.0));
        assert_eq!((out[1].t, out[1].v), (open + 4 * HOUR, 5.0));
    }

    fn fold(base: Timeframe, tf: Timeframe, bars: &[Bar]) -> Vec<Bar> {
        Calendar::Utc.aggregate(base, tf, bars)
    }

    const MONDAY: i64 = 1_704_067_200;

    #[test]
    fn folds_hours_into_four_hours() {
        let bars: Vec<Bar> = (0..6)
            .map(|i| {
                let p = 100.0 + i as f64;
                Bar::new(MONDAY + i * 3600, p, p + 2.0, p - 3.0, p + 1.0, 1.5)
            })
            .collect();
        let out = fold(H1, H4, &bars);
        assert_eq!(
            out,
            vec![
                Bar::new(MONDAY, 100.0, 105.0, 97.0, 104.0, 6.0),
                Bar::new(MONDAY + 14_400, 104.0, 107.0, 101.0, 106.0, 3.0),
            ]
        );
    }

    #[test]
    fn weekly_splits_between_sunday_and_monday() {
        let day = 86_400;
        let bars: Vec<Bar> = (-2..2)
            .map(|i| Bar::from_trade(MONDAY + i * day, 10.0 + i as f64, 1.0))
            .collect();
        let out = fold(D1, W1, &bars);
        assert_eq!(out.len(), 2);
        assert_eq!((out[0].t, out[0].o, out[0].c), (MONDAY - 7 * day, 8.0, 9.0));
        assert_eq!((out[1].t, out[1].o, out[1].c), (MONDAY, 10.0, 11.0));
    }

    #[test]
    fn missing_bars_inside_a_bucket_are_fine() {
        let bars = [
            Bar::from_trade(MONDAY + 3600, 5.0, 1.0),
            Bar::from_trade(MONDAY + 3 * 3600, 6.0, 1.0),
            Bar::from_trade(MONDAY + 9 * 3600, 7.0, 1.0),
        ];
        let out = fold(H1, H4, &bars);
        assert_eq!(
            out.iter().map(|b| b.t).collect::<Vec<_>>(),
            [MONDAY, MONDAY + 28_800]
        );
        assert!(fold(H1, H4, &[]).is_empty());
    }

    #[test]
    fn same_timeframe_is_identity() {
        let bars = [Bar::new(MONDAY, 1.0, 2.0, 0.5, 1.5, 3.0)];
        assert_eq!(fold(D1, D1, &bars), bars);
    }
}
