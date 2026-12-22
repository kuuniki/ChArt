//! Civil dates, RFC 3339 and New York time. Days are counted from 1970-01-01.

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

pub const DAY: i64 = 86_400;

/// Unix milliseconds. Replaced in tests.
pub type Now = Arc<dyn Fn() -> i64 + Send + Sync>;

pub fn system() -> Now {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as i64)
    })
}

/// Howard Hinnant's algorithm.
pub fn civil(day: i64) -> (i64, i64, i64) {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let d = doy - (153 * mp + 2) / 5 + 1;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

pub fn day_of(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// 0 is Monday.
pub fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

/// The `n`th `weekday` of a month, counted from 1.
pub fn nth_weekday(y: i64, m: i64, wanted: i64, n: i64) -> i64 {
    let first = day_of(y, m, 1);
    first + (wanted - weekday(first)).rem_euclid(7) + 7 * (n - 1)
}

pub fn last_weekday(y: i64, m: i64, wanted: i64) -> i64 {
    let next = if m == 12 {
        day_of(y + 1, 1, 1)
    } else {
        day_of(y, m + 1, 1)
    };
    let last = next - 1;
    last - (weekday(last) - wanted).rem_euclid(7)
}

/// `2024-01-01`
pub fn iso_day(day: i64) -> String {
    let (y, m, d) = civil(day);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn parse_day(s: &str) -> Option<i64> {
    let mut parts = s.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| day_of(y, m, d))
}

/// `2024-01-01T00:00:00`, without a zone.
pub fn iso_plain(t: i64) -> String {
    let s = t.rem_euclid(DAY);
    format!(
        "{}T{:02}:{:02}:{:02}",
        iso_day(t.div_euclid(DAY)),
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

/// `2024-01-01T00:00:00Z`
pub fn iso(t: i64) -> String {
    iso_plain(t) + "Z"
}

/// Unix milliseconds of a UTC time with up to any number of fraction digits; the `Z` is optional.
pub fn parse_ms(s: &str) -> Option<i64> {
    let (date, time) = s.strip_suffix('Z').unwrap_or(s).split_once('T')?;
    let (hms, frac) = time.split_once('.').unwrap_or((time, ""));
    let mut parts = hms.splitn(3, ':').map(|p| p.parse::<i64>().ok());
    let (h, m, sec) = (parts.next()??, parts.next()??, parts.next()??);
    if !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let ms = frac
        .bytes()
        .chain(*b"000")
        .take(3)
        .fold(0, |n, b| n * 10 + i64::from(b - b'0'));
    Some((parse_day(date)? * DAY + h * 3600 + m * 60 + sec) * 1000 + ms)
}

/// New York's offset from UTC in seconds at `t`: -5 h, or -4 h in summer.
pub fn ny_offset(t: i64) -> i64 {
    let (y, ..) = civil(t.div_euclid(DAY));
    // The rules changed in 2007; OANDA's history starts in 2005.
    let (begin, end) = if y >= 2007 {
        (nth_weekday(y, 3, 6, 2), nth_weekday(y, 11, 6, 1))
    } else {
        (nth_weekday(y, 4, 6, 1), last_weekday(y, 10, 6))
    };
    // 02:00 standard time and 02:00 daylight time.
    if t >= begin * DAY + 7 * 3600 && t < end * DAY + 6 * 3600 {
        -4 * 3600
    } else {
        -5 * 3600
    }
}

/// New York's date and seconds since its midnight.
pub fn ny(t: i64) -> (i64, i64) {
    let local = t + ny_offset(t);
    (local.div_euclid(DAY), local.rem_euclid(DAY))
}

/// The instant when New York's clock shows `secs` past midnight on `day`.
pub fn ny_time(day: i64, secs: i64) -> i64 {
    let local = day * DAY + secs;
    let t = local + 5 * 3600;
    if ny_offset(t - 3600) == -4 * 3600 { t - 3600 } else { t }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> i64 {
        parse_ms(s).unwrap() / 1000
    }

    #[test]
    fn dates_round_trip() {
        for day in [-1, 0, 11_016, 19_723, 20_819] {
            let (y, m, d) = civil(day);
            assert_eq!(day_of(y, m, d), day);
            assert_eq!(parse_day(&iso_day(day)), Some(day));
        }
        assert_eq!(iso(1_704_067_200), "2024-01-01T00:00:00Z");
        assert_eq!(weekday(day_of(2024, 1, 1)), 0);
        assert_eq!(
            parse_ms("2016-09-20T15:05:47.960449532Z"),
            Some(1_474_383_947_960)
        );
        assert_eq!(parse_ms("2022-04-06T13:18:00"), Some(1_649_251_080_000));
        assert_eq!(parse_ms("nonsense"), None);
    }

    #[test]
    fn new_york_changes_its_clocks() {
        // 2026: 8 March and 1 November.
        assert_eq!(ny_offset(at("2026-03-08T06:59:59Z")), -18_000);
        assert_eq!(ny_offset(at("2026-03-08T07:00:00Z")), -14_400);
        assert_eq!(ny_offset(at("2026-11-01T05:59:59Z")), -14_400);
        assert_eq!(ny_offset(at("2026-11-01T06:00:00Z")), -18_000);
        // The older rule: 2 April and 29 October 2006.
        assert_eq!(ny_offset(at("2006-03-20T12:00:00Z")), -18_000);
        assert_eq!(ny_offset(at("2006-04-02T07:00:00Z")), -14_400);
        assert_eq!(ny_offset(at("2006-10-29T06:00:00Z")), -18_000);
        let open = 9 * 3600 + 1800;
        assert_eq!(
            ny_time(day_of(2026, 3, 6), open),
            at("2026-03-06T14:30:00Z")
        );
        assert_eq!(
            ny_time(day_of(2026, 3, 9), open),
            at("2026-03-09T13:30:00Z")
        );
        assert_eq!(ny(at("2026-03-10T02:00:00Z")), (day_of(2026, 3, 9), 79_200));
    }
}
