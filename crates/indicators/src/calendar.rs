//! UTC periods used by anchored indicators.

const DAY: i64 = 86_400;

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
                let (y, m) = year_month(day);
                let m = match self {
                    Self::Month => m,
                    Self::Quarter => (m - 1) / 3 * 3 + 1,
                    _ => 1,
                };
                days_from_civil(y, m)
            }
        };
        first * DAY
    }
}

/// Moves `t` so that a trading day opening at `hour` UTC starts at midnight. Opens at noon or later
/// belong to the next calendar day (forex opens at 21:00 or 22:00 on the evening before).
pub fn shift_day_open(t: i64, hour: i64) -> i64 {
    if hour < 12 {
        t - hour * 3600
    } else {
        t + (24 - hour) * 3600
    }
}

/// Gregorian year and month of a day number (Howard Hinnant's era algorithm).
fn year_month(day: i64) -> (i64, i64) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m)
}

/// Day number of the first of the month.
fn days_from_civil(y: i64, m: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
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
    fn forex_day_opens_the_evening_before() {
        let sunday_22 = 1_704_060_000; // Sun 2023-12-31 22:00
        let monday = 1_704_067_200;
        assert_eq!(Period::Week.start(shift_day_open(sunday_22, 22)), monday);
        assert_eq!(shift_day_open(monday + 5 * 3600, 5), monday);
    }
}
