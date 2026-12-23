//! Time zones, timeframes, sessions and dates. Scripts count time in milliseconds, bars in seconds.

use wickit_core::date::{self, DAY, civil, day_of, last_weekday, nth_weekday, weekday};
use wickit_indicators::{Market, calendar::Days, calendar::Period};

use crate::{names::Table, program::Price, run::St, value::V};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Second,
    Minute,
    Day,
    Week,
    Month,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub unit: Unit,
    pub n: i64,
}

impl Span {
    /// "15", "240", "D", "1D", "3M", "30S"
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim();
        let split = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        let n = if split == 0 {
            1
        } else {
            s[..split].parse().ok()?
        };
        let (unit, by) = match &s[split..] {
            "" if split > 0 => (Unit::Minute, 1),
            "S" => (Unit::Second, 1),
            "H" | "h" => (Unit::Minute, 60),
            "D" | "d" => (Unit::Day, 1),
            "W" | "w" => (Unit::Week, 1),
            "M" => (Unit::Month, 1),
            _ => return None,
        };
        (n > 0 && n < 100_000).then(|| Self::tidy(unit, n * by))
    }

    fn tidy(unit: Unit, n: i64) -> Self {
        if unit == Unit::Minute && n % 1440 == 0 {
            Self {
                unit: Unit::Day,
                n: n / 1440,
            }
        } else {
            Self { unit, n }
        }
    }

    pub const fn from_secs(secs: i64) -> Self {
        let (unit, n) = match secs {
            s if s < 60 => (Unit::Second, s),
            s if s < DAY => (Unit::Minute, s / 60),
            s if s < 7 * DAY => (Unit::Day, s / DAY),
            s if s < 28 * DAY => (Unit::Week, s / (7 * DAY)),
            s => (Unit::Month, (s + 15 * DAY) / (2_628_003)),
        };
        Self { unit, n }
    }

    pub const fn secs(self) -> i64 {
        self.n
            * match self.unit {
                Unit::Second => 1,
                Unit::Minute => 60,
                Unit::Day => DAY,
                Unit::Week => 7 * DAY,
                Unit::Month => 2_628_003,
            }
    }

    pub fn name(self, version: u8) -> String {
        let letter = match self.unit {
            Unit::Minute => return self.n.to_string(),
            Unit::Second => "S",
            Unit::Day => "D",
            Unit::Week => "W",
            Unit::Month => "M",
        };
        if self.n == 1 && version < 6 {
            letter.into()
        } else {
            format!("{}{letter}", self.n)
        }
    }

    pub const fn is_intraday(self) -> bool {
        matches!(self.unit, Unit::Second | Unit::Minute)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clock {
    pub market: Market,
    pub span: Span,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            market: Market::Always,
            span: Span::from_secs(3600),
        }
    }
}

const OPEN: i64 = 9 * 3600 + 1800;
const CLOSE: i64 = 16 * 3600;
const ROLL: i64 = 17 * 3600;

impl Clock {
    /// The trading day a bar belongs to.
    pub fn day(self, label: i64) -> i64 {
        if self.span.is_intraday() {
            let days = Days {
                market: self.market,
                open_hour: 0,
            };
            days.shift(label).div_euclid(DAY)
        } else {
            label.div_euclid(DAY)
        }
    }

    fn day_opens(self, day: i64) -> i64 {
        match self.market {
            Market::Always => day * DAY,
            Market::UsStocks => date::ny_time(day, OPEN),
            Market::Forex => date::ny_time(day - 1, ROLL),
        }
    }

    fn day_closes(self, day: i64) -> i64 {
        match self.market {
            Market::Always => (day + 1) * DAY,
            Market::UsStocks => date::ny_time(day, CLOSE),
            Market::Forex => date::ny_time(day, ROLL),
        }
    }

    /// The moment the bar begins. Labels of daily and longer bars are only dates.
    pub fn opens(self, label: i64) -> i64 {
        if self.span.is_intraday() {
            label
        } else {
            self.day_opens(label.div_euclid(DAY))
        }
    }

    pub fn closes(self, label: i64) -> i64 {
        if self.span.is_intraday() {
            let end = label + self.span.secs();
            let close = self.day_closes(self.day(label));
            return if close > label { end.min(close) } else { end };
        }
        self.bucket_closes(self.span, label.div_euclid(DAY))
    }

    /// Start of the longer bar that holds this one: a moment for intraday spans, a day number otherwise.
    pub fn bucket(self, span: Span, label: i64) -> i64 {
        let day = self.day(label);
        match span.unit {
            Unit::Second | Unit::Minute => {
                let mut anchor = self.day_opens(day);
                if self.market == Market::UsStocks && label < anchor {
                    anchor = date::ny_time(day, 4 * 3600);
                }
                label - (label - anchor).rem_euclid(span.secs())
            }
            Unit::Day => day - day.rem_euclid(span.n),
            Unit::Week => Period::Week.start(day * DAY) / DAY,
            Unit::Month => {
                let (y, m, _) = civil(day);
                let month = y * 12 + m - 1;
                let first = month - month.rem_euclid(span.n);
                day_of(first.div_euclid(12), first.rem_euclid(12) + 1, 1)
            }
        }
    }

    pub fn bucket_opens(self, span: Span, bucket: i64) -> i64 {
        if span.is_intraday() {
            bucket
        } else {
            self.day_opens(bucket)
        }
    }

    /// When the last trade of the longer bar is due. Holidays are not known here.
    pub fn bucket_closes(self, span: Span, bucket: i64) -> i64 {
        let last = match span.unit {
            Unit::Second | Unit::Minute => {
                let end = bucket + span.secs();
                let day = Self { span, ..self }.day(bucket);
                let close = self.day_closes(day);
                return if close > bucket { end.min(close) } else { end };
            }
            Unit::Day => bucket + span.n - 1,
            Unit::Week => bucket + 6,
            Unit::Month => {
                let (y, m, _) = civil(bucket);
                let next = y * 12 + m - 1 + span.n;
                day_of(next.div_euclid(12), next.rem_euclid(12) + 1, 1) - 1
            }
        };
        let last = match self.market {
            Market::Always => last,
            _ => last - (weekday(last) - 4).max(0),
        };
        self.day_closes(last)
    }

    /// The label that the chart would give the longer bar.
    pub fn bucket_label(span: Span, bucket: i64) -> i64 {
        if span.is_intraday() {
            bucket
        } else {
            bucket * DAY
        }
    }

    pub const fn zone(self) -> &'static str {
        match self.market {
            Market::Always => "Etc/UTC",
            _ => "America/New_York",
        }
    }
}

#[derive(Clone, Copy)]
enum Summer {
    No,
    America,
    Europe,
    Australia,
    NewZealand,
}

/// Hours from UTC in winter, and which rule moves the clocks.
fn zone(name: &str) -> Option<(f64, Summer)> {
    use Summer::{America, Australia, Europe, NewZealand, No};
    let city = name.rsplit('/').next().unwrap_or(name);
    Some(match city {
        "New_York" | "Toronto" | "Detroit" | "EST5EDT" | "Montreal" => (-5.0, America),
        "Chicago" | "CST6CDT" | "Winnipeg" => (-6.0, America),
        "Denver" | "MST7MDT" => (-7.0, America),
        "Los_Angeles" | "Vancouver" | "PST8PDT" => (-8.0, America),
        "Halifax" => (-4.0, America),
        "Phoenix" => (-7.0, No),
        "Honolulu" => (-10.0, No),
        "Mexico_City" => (-6.0, No),
        "Bogota" | "Lima" | "EST" => (-5.0, No),
        "Caracas" | "Santiago" => (-4.0, No),
        "Sao_Paulo" | "Buenos_Aires" => (-3.0, No),
        "London" | "Dublin" | "Lisbon" => (0.0, Europe),
        "Reykjavik" | "UTC" | "GMT" | "Zulu" | "Greenwich" => (0.0, No),
        "Berlin" | "Paris" | "Madrid" | "Rome" | "Zurich" | "Amsterdam" | "Brussels" | "Vienna"
        | "Stockholm" | "Oslo" | "Copenhagen" | "Warsaw" | "Prague" | "Budapest" | "Belgrade"
        | "Luxembourg" | "CET" => (1.0, Europe),
        "Athens" | "Helsinki" | "Kiev" | "Kyiv" | "Bucharest" | "Riga" | "Tallinn" | "Vilnius"
        | "Sofia" | "EET" => (2.0, Europe),
        "Johannesburg" => (2.0, No),
        "Lagos" => (1.0, No),
        "Moscow" | "Istanbul" | "Riyadh" | "Kuwait" | "Qatar" | "Bahrain" | "Nairobi" => (3.0, No),
        "Tehran" => (3.5, No),
        "Dubai" => (4.0, No),
        "Karachi" | "Tashkent" => (5.0, No),
        "Kolkata" | "Calcutta" | "Colombo" => (5.5, No),
        "Dhaka" | "Almaty" => (6.0, No),
        "Bangkok" | "Jakarta" | "Ho_Chi_Minh" => (7.0, No),
        "Shanghai" | "Hong_Kong" | "Singapore" | "Taipei" | "Manila" | "Perth" | "Kuala_Lumpur" => {
            (8.0, No)
        }
        "Tokyo" | "Seoul" => (9.0, No),
        "Brisbane" => (10.0, No),
        "Adelaide" => (9.5, Australia),
        "Sydney" | "Melbourne" | "ACT" | "Canberra" | "Hobart" => (10.0, Australia),
        "Auckland" => (12.0, NewZealand),
        _ => {
            // UTC+2, GMT-5, GMT+05:30, GMT+0530
            let rest = name
                .strip_prefix("UTC")
                .or_else(|| name.strip_prefix("GMT"))?;
            let sign = match rest.chars().next()? {
                '+' => 1.0,
                '-' => -1.0,
                _ => return None,
            };
            let digits: String = rest.chars().filter(char::is_ascii_digit).collect();
            let (h, m) = if digits.len() > 2 {
                digits.split_at(digits.len() - 2)
            } else {
                (&*digits, "0")
            };
            let hours = h.parse::<f64>().ok()? + m.parse::<f64>().ok()? / 60.0;
            (sign * hours, No)
        }
    })
}

/// Seconds to add to UTC at the moment `t`.
fn offset((hours, rule): (f64, Summer), t: i64) -> i64 {
    let winter = (hours * 3600.0) as i64;
    let year = civil((t + winter).div_euclid(DAY)).0;
    let summer = match rule {
        Summer::No => false,
        Summer::America => {
            let from = nth_weekday(year, 3, 6, 2) * DAY + 2 * 3600 - winter;
            let to = nth_weekday(year, 11, 6, 1) * DAY + 3600 - winter;
            (from..to).contains(&t)
        }
        Summer::Europe => {
            let from = last_weekday(year, 3, 6) * DAY + 3600;
            let to = last_weekday(year, 10, 6) * DAY + 3600;
            (from..to).contains(&t)
        }
        Summer::Australia | Summer::NewZealand => {
            let back = nth_weekday(year, 4, 6, 1) * DAY + 2 * 3600 - winter;
            let on = if matches!(rule, Summer::Australia) {
                nth_weekday(year, 10, 6, 1)
            } else {
                last_weekday(year, 9, 6)
            };
            t < back || t >= on * DAY + 2 * 3600 - winter
        }
    };
    winter + if summer { 3600 } else { 0 }
}

/// The clock on the wall at `t` seconds, as if it were UTC.
fn wall(t: i64, name: &str, home: &str) -> i64 {
    let zone = zone(name)
        .or_else(|| zone(home))
        .unwrap_or((0.0, Summer::No));
    t + offset(zone, t)
}

fn unwall(local: i64, name: &str, home: &str) -> i64 {
    let zone = zone(name)
        .or_else(|| zone(home))
        .unwrap_or((0.0, Summer::No));
    let guess = local - offset(zone, local);
    local - offset(zone, guess)
}

/// "0930-1600:23456", several with commas between them. Days count from Sunday = 1.
pub fn in_session(session: &str, local: i64) -> bool {
    let (day, minute) = (local.div_euclid(DAY), local.rem_euclid(DAY) / 60);
    if session.trim() == "24x7" || session.trim().is_empty() {
        return true;
    }
    let mut all_days = "1234567";
    let mut ranges = session;
    if let Some((r, d)) = session.split_once(':') {
        (ranges, all_days) = (r, d);
    }
    ranges.split(',').any(|r| {
        let Some((from, to)) = r.trim().split_once('-') else {
            return false;
        };
        let at = |s: &str| s.trim().parse::<i64>().ok().map(|n| n / 100 * 60 + n % 100);
        let (Some(from), Some(to)) = (at(from), at(to)) else {
            return false;
        };
        let to = if to == 0 { 1440 } else { to };
        // A session over midnight belongs to the day it ends on.
        let (inside, day) = if from < to {
            ((from..to).contains(&minute), day)
        } else if minute >= from {
            (true, day + 1)
        } else {
            (minute < to, day)
        };
        let digit = (weekday(day) + 1) % 7 + 1;
        inside && all_days.contains(char::from(b'0' + digit as u8))
    })
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// "2020-02-19", "20 Feb 2020 14:00 +0000", "Feb 01 2020 22:10:05", ISO 8601. In seconds.
fn parse_date(s: &str, home: &str) -> Option<i64> {
    let text = s.replace(['T', ','], " ");
    let (mut y, mut m, mut d) = (None, None, None);
    let (mut clock, mut shift) = (0, None);
    for part in text.split_whitespace() {
        let word = part.to_lowercase();
        if let Some(i) = MONTHS
            .iter()
            .position(|n| word.len() >= 3 && n.to_lowercase().starts_with(&word))
        {
            m = Some(i as i64 + 1);
        } else if part.contains(':') {
            // The offset may be glued to the time.
            let cut = part.find(['+', '-', 'Z']).unwrap_or(part.len());
            let mut hms = part[..cut]
                .split(':')
                .map(|x| x.split('.').next().unwrap_or("").parse::<i64>().ok());
            clock = hms.next()?? * 3600 + hms.next()?? * 60 + hms.next().flatten().unwrap_or(0);
            if cut < part.len() {
                shift = Some(zone(&format!("UTC{}", part[cut..].replace('Z', "+0")))?);
            }
        } else if part.starts_with(['+', '-']) {
            shift = Some(zone(&format!("UTC{part}"))?);
        } else if let Some(z) = zone(part) {
            shift = Some(z);
        } else if part.contains('-') || part.contains('/') {
            let mut n = part.split(['-', '/']).map(|x| x.parse::<i64>().ok());
            (y, m, d) = (Some(n.next()??), Some(n.next()??), Some(n.next()??));
        } else {
            let n: i64 = part.parse().ok()?;
            if n > 31 || d.is_some() {
                y = Some(n)
            } else {
                d = Some(n)
            }
        }
    }
    let local = day_of(y?, m?, d.unwrap_or(1)) * DAY + clock;
    Some(match shift {
        Some(z) => local - offset(z, local),
        None => unwall(local, "", home),
    })
}

/// Java's date patterns, as `str.format_time` takes them.
fn show_time(ms: i64, pattern: &str, name: &str, home: &str) -> String {
    let t = ms.div_euclid(1000);
    let local = wall(t, name, home);
    let shift = local - t;
    let day = local.div_euclid(DAY);
    let s = local.rem_euclid(DAY);
    let (y, m, d) = civil(day);
    let mut out = String::new();
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            let from = i + 1;
            i = chars[from..]
                .iter()
                .position(|c| *c == '\'')
                .map_or(chars.len(), |n| from + n);
            out.extend(&chars[from..i.min(chars.len())]);
            if i == from {
                out.push('\'');
            }
            i += 1;
            continue;
        }
        let n = chars[i..].iter().take_while(|x| **x == c).count();
        i += n;
        let pad = |x: i64| format!("{x:0n$}");
        match c {
            'y' | 'Y' if n == 2 => out += &format!("{:02}", y % 100),
            'y' | 'Y' => out += &y.to_string(),
            'M' | 'L' if n > 3 => out += MONTHS[m as usize - 1],
            'M' | 'L' if n == 3 => out += &MONTHS[m as usize - 1][..3],
            'M' | 'L' => out += &pad(m),
            'd' => out += &pad(d),
            'E' if n > 3 => out += WEEKDAYS[weekday(day) as usize],
            'E' => out += &WEEKDAYS[weekday(day) as usize][..3],
            'H' => out += &pad(s / 3600),
            'h' => out += &pad((s / 3600 + 11) % 12 + 1),
            'm' => out += &pad(s / 60 % 60),
            's' => out += &pad(s % 60),
            'S' => out += &pad(ms.rem_euclid(1000)),
            'a' => out += if s < DAY / 2 { "AM" } else { "PM" },
            'Z' | 'X' | 'x' => {
                let (sign, a) = (if shift < 0 { '-' } else { '+' }, shift.abs());
                let colon = if n >= 3 || (c != 'Z' && n > 1) {
                    ":"
                } else {
                    ""
                };
                out += &format!("{sign}{:02}{colon}{:02}", a / 3600, a / 60 % 60);
            }
            'z' => {
                let hours = shift as f64 / 3600.0;
                out += &if shift == 0 {
                    "UTC".into()
                } else {
                    format!("UTC{hours:+}")
                };
            }
            _ => out.extend(std::iter::repeat_n(c, n)),
        }
    }
    out
}

/// For `str.format("{0,date,yyyy}", time)`.
pub fn show(st: &St, v: &V, pattern: &str) -> String {
    v.i().map_or_else(
        || "NaN".into(),
        |ms| show_time(ms, pattern, "UTC", st.env.clock.zone()),
    )
}

/// One part of the date. The time defaults to the bar, the zone to the exchange.
fn part(st: &St, a: &[V], pick: impl Fn(i64, i64) -> i64) -> V {
    let ms = if a[0].given() {
        a[0].i()
    } else {
        st.price(Price::Time, 0).i()
    };
    let Some(ms) = ms else {
        return V::Na;
    };
    let local = wall(ms.div_euclid(1000), a[1].str(), st.env.clock.zone());
    V::Int(pick(local.div_euclid(DAY), local.rem_euclid(DAY)))
}

/// The ISO week.
fn week(day: i64) -> i64 {
    let thursday = day - weekday(day) + 3;
    let (y, ..) = civil(thursday);
    (thursday - day_of(y, 1, 1)) / 7 + 1
}

fn span_of(st: &St, v: &V) -> Option<Span> {
    if v.str().is_empty() {
        Some(st.env.clock.span)
    } else {
        Span::parse(v.str())
    }
}

/// `time(timeframe, session, timezone, bars_back)` and its twin for the close.
fn bar_time(st: &mut St, a: &[V], close: bool) -> V {
    let clock = st.env.clock;
    let Some(span) = span_of(st, &a[0]) else {
        return V::Na;
    };
    // The second argument may be the number of bars already.
    let (session, zone, back) = if matches!(a[1], V::Int(_) | V::Num(_)) {
        ("", "", &a[1])
    } else {
        (a[1].str(), a[2].str(), &a[3])
    };
    let back = back.i_or(0);
    let n = st.bars.len() as i64;
    if back >= n {
        return V::Na;
    }
    let label = if back < 0 {
        st.bar().t - back * span.secs()
    } else {
        st.bars[(n - 1 - back) as usize].t
    };
    let local = wall(clock.opens(label), zone, clock.zone());
    if !session.is_empty() && !in_session(session, local) {
        return V::Na;
    }
    let bucket = clock.bucket(span, label);
    let t = if span == clock.span {
        if close {
            clock.closes(label)
        } else {
            clock.opens(label)
        }
    } else if close {
        clock.bucket_closes(span, bucket)
    } else {
        clock.bucket_opens(span, bucket)
    };
    V::Int(t * 1000)
}

/// Whether this bar begins a new bar of the longer timeframe.
pub fn turns(st: &St, span: Span) -> bool {
    let clock = st.env.clock;
    let n = st.bars.len();
    n < 2 || clock.bucket(span, st.bars[n - 1].t) != clock.bucket(span, st.bars[n - 2].t)
}

fn stamp(st: &St, zone: &str, a: &[V]) -> V {
    let n = |i: usize, other: i64| a.get(i).map_or(other, |v| v.i_or(other));
    let Some(y) = a.first().and_then(V::i) else {
        return V::Na;
    };
    let month = y * 12 + n(1, 1) - 1;
    let day = day_of(month.div_euclid(12), month.rem_euclid(12) + 1, 1) + n(2, 1) - 1;
    let local = day * DAY + n(3, 0) * 3600 + n(4, 0) * 60 + n(5, 0);
    V::Int(unwall(local, zone, st.env.clock.zone()) * 1000)
}

pub const TABLE: Table = &[
    ("year(time?,timezone?):i", |st, _, a| {
        part(st, a, |d, _| civil(d).0)
    }),
    ("month(time?,timezone?):i", |st, _, a| {
        part(st, a, |d, _| civil(d).1)
    }),
    ("dayofmonth(time?,timezone?):i", |st, _, a| {
        part(st, a, |d, _| civil(d).2)
    }),
    ("dayofweek(time?,timezone?):i", |st, _, a| {
        part(st, a, |d, _| (weekday(d) + 1) % 7 + 1)
    }),
    ("weekofyear(time?,timezone?):i", |st, _, a| {
        part(st, a, |d, _| week(d))
    }),
    ("hour(time?,timezone?):i", |st, _, a| {
        part(st, a, |_, s| s / 3600)
    }),
    ("minute(time?,timezone?):i", |st, _, a| {
        part(st, a, |_, s| s / 60 % 60)
    }),
    ("second(time?,timezone?):i", |st, _, a| {
        part(st, a, |_, s| s % 60)
    }),
    (
        "time(timeframe:s,session?,timezone?,bars_back?,timeframe_bars_back?):i",
        |st, _, a| bar_time(st, a, false),
    ),
    (
        "time_close(timeframe:s,session?,timezone?,bars_back?,timeframe_bars_back?):i",
        |st, _, a| bar_time(st, a, true),
    ),
    ("timestamp(dateString:s):i", |st, _, a| {
        parse_date(a[0].str(), st.env.clock.zone())
            .map(|t| t * 1000)
            .into()
    }),
    (
        "timestamp(timezone:s,year,month,day,hour?,minute?,second?):i",
        |st, _, a| stamp(st, a[0].str(), &a[1..]),
    ),
    (
        "timestamp(year,month,day,hour?,minute?,second?):i",
        |st, _, a| stamp(st, "", a),
    ),
    ("timenow():i", |st, _, _| {
        V::Int(
            if st.now == i64::MAX {
                st.env.clock.closes(st.bar().t)
            } else {
                st.now
            } * 1000,
        )
    }),
    ("time_tradingday():i", |st, _, _| {
        V::Int(st.env.clock.day(st.bar().t) * DAY * 1000)
    }),
    ("last_bar_time():i", |st, _, _| {
        let ahead = (st.last - st.at()) as i64 * st.env.clock.span.secs();
        V::Int((st.env.clock.opens(st.bar().t) + ahead) * 1000)
    }),
    ("last_bar_index():i", |st, _, _| V::Int(st.last as i64)),
    ("str.format_time(time,format?,timezone?):s", |st, _, a| {
        let pattern = if a[1].given() {
            a[1].str()
        } else {
            "yyyy-MM-dd'T'HH:mm:ssZ"
        };
        a[0].i().map_or(V::Na, |ms| {
            V::text(show_time(ms, pattern, a[2].str(), st.env.clock.zone()))
        })
    }),
    ("timeframe.change(timeframe:s):b", |st, _, a| {
        V::Bool(span_of(st, &a[0]).is_some_and(|s| turns(st, s)))
    }),
    ("timeframe.in_seconds(timeframe?):i", |st, _, a| {
        span_of(st, &a[0]).map(Span::secs).into()
    }),
    ("timeframe.from_seconds(seconds):s", |st, _, a| {
        a[0].i().map_or(V::Na, |s| {
            V::text(Span::from_secs(s.max(1)).name(st.prog.version))
        })
    }),
    ("timeframe.period():s", |st, _, _| {
        V::text(st.env.clock.span.name(st.prog.version))
    }),
    ("timeframe.main_period():s", |st, _, _| {
        V::text(st.env.clock.span.name(st.prog.version))
    }),
    ("timeframe.multiplier():i", |st, _, _| {
        V::Int(st.env.clock.span.n)
    }),
    ("timeframe.isintraday():b", |st, _, _| {
        st.env.clock.span.is_intraday().into()
    }),
    ("timeframe.isdwm():b", |st, _, _| {
        (!st.env.clock.span.is_intraday()).into()
    }),
    ("timeframe.isminutes():b", |st, _, _| {
        (st.env.clock.span.unit == Unit::Minute).into()
    }),
    ("timeframe.isseconds():b", |st, _, _| {
        (st.env.clock.span.unit == Unit::Second).into()
    }),
    ("timeframe.isticks():b", |_, _, _| V::Bool(false)),
    ("timeframe.isdaily():b", |st, _, _| {
        (st.env.clock.span.unit == Unit::Day).into()
    }),
    ("timeframe.isweekly():b", |st, _, _| {
        (st.env.clock.span.unit == Unit::Week).into()
    }),
    ("timeframe.ismonthly():b", |st, _, _| {
        (st.env.clock.span.unit == Unit::Month).into()
    }),
    ("session.ismarket():b", |st, _, _| V::Bool(regular(st))),
    ("session.ispremarket():b", |st, _, _| {
        V::Bool(!regular(st) && ny_seconds(st) < OPEN)
    }),
    ("session.ispostmarket():b", |st, _, _| {
        V::Bool(!regular(st) && ny_seconds(st) >= OPEN)
    }),
    ("session.isfirstbar():b", |st, _, _| {
        V::Bool(turns(
            st,
            Span {
                unit: Unit::Day,
                n: 1,
            },
        ))
    }),
    ("session.isfirstbar_regular():b", |st, _, _| {
        V::Bool(
            turns(
                st,
                Span {
                    unit: Unit::Day,
                    n: 1,
                },
            ) || (st.env.clock.market == Market::UsStocks && ny_seconds(st) == OPEN),
        )
    }),
    ("session.islastbar():b", |st, _, _| V::Bool(day_ends(st))),
    ("session.islastbar_regular():b", |st, _, _| {
        V::Bool(day_ends(st))
    }),
];

fn ny_seconds(st: &St) -> i64 {
    date::ny(st.bar().t).1
}

fn regular(st: &St) -> bool {
    st.env.clock.market != Market::UsStocks
        || !st.env.clock.span.is_intraday()
        || (OPEN..CLOSE).contains(&ny_seconds(st))
}

fn day_ends(st: &St) -> bool {
    let clock = st.env.clock;
    let label = st.bar().t;
    clock.closes(label) >= clock.day_closes(clock.day(label))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> i64 {
        date::parse_ms(s).unwrap() / 1000
    }

    #[test]
    fn timeframes_read_and_print() {
        for (text, secs) in [
            ("15", 900),
            ("240", 14_400),
            ("D", DAY),
            ("1D", DAY),
            ("W", 7 * DAY),
            ("1440", DAY),
        ] {
            assert_eq!(Span::parse(text).unwrap().secs(), secs, "{text}");
        }
        assert_eq!(Span::parse("").map(Span::secs), None);
        assert_eq!(Span::parse("abc"), None);
        assert_eq!(Span::parse("3M").unwrap().name(6), "3M");
        assert_eq!(Span::from_secs(DAY).name(5), "D");
        assert_eq!(Span::from_secs(DAY).name(6), "1D");
        assert_eq!(
            Span::from_secs(Span::parse("12M").unwrap().secs()).name(6),
            "12M"
        );
    }

    #[test]
    fn clocks_change_where_they_should() {
        let hour = |zone: &str, t: &str| wall(at(t), zone, "").rem_euclid(DAY) / 3600;
        assert_eq!(hour("America/New_York", "2026-03-08T06:59:00Z"), 1);
        assert_eq!(hour("America/New_York", "2026-03-08T07:00:00Z"), 3);
        assert_eq!(hour("America/Chicago", "2026-07-01T12:00:00Z"), 7);
        assert_eq!(hour("Europe/London", "2026-07-01T12:00:00Z"), 13);
        assert_eq!(hour("Europe/Berlin", "2026-12-01T12:00:00Z"), 13);
        assert_eq!(hour("Australia/Sydney", "2026-01-01T12:00:00Z"), 23);
        assert_eq!(hour("Australia/Sydney", "2026-07-01T12:00:00Z"), 22);
        assert_eq!(hour("UTC-3", "2026-07-01T12:00:00Z"), 9);
        assert_eq!(wall(0, "GMT+5:30", ""), 19_800);
    }

    #[test]
    fn sessions_know_days_and_midnight() {
        let monday = |h: i64, m: i64| day_of(2026, 12, 21) * DAY + h * 3600 + m * 60;
        assert!(in_session("0930-1600", monday(9, 30)));
        assert!(!in_session("0930-1600", monday(16, 0)));
        assert!(in_session("0930-1600:2", monday(10, 0)));
        assert!(!in_session("0930-1600:17", monday(10, 0)));
        // Monday evening belongs to Tuesday.
        assert!(in_session("1800-1700:3", monday(19, 0)));
        assert!(!in_session("1800-1700:2", monday(19, 0)));
        assert!(in_session("0000-0000", monday(23, 59)));
        assert!(in_session("0900-1000,1500-1600", monday(15, 20)));
    }

    #[test]
    fn dates_in_every_spelling() {
        let day = at("2020-02-20T14:00:00Z");
        for s in [
            "20 Feb 2020 14:00 +0000",
            "2020-02-20T14:00:00Z",
            "Feb 20 2020 14:00:00",
            "2020-02-20T16:00+02:00",
        ] {
            assert_eq!(parse_date(s, "Etc/UTC"), Some(day), "{s}");
        }
        assert_eq!(
            parse_date("2020-02-20", "Etc/UTC"),
            Some(at("2020-02-20T00:00:00Z"))
        );
        assert_eq!(
            parse_date("2020-02-20", "America/New_York"),
            Some(at("2020-02-20T05:00:00Z"))
        );
        assert_eq!(
            show_time(day * 1000, "yyyy-MM-dd HH:mm", "", "Etc/UTC"),
            "2020-02-20 14:00"
        );
        assert_eq!(
            show_time(day * 1000, "EEE, MMM d 'at' h:mm a", "", "Etc/UTC"),
            "Thu, Feb 20 at 2:00 PM"
        );
        assert_eq!(
            show_time(0, "yyyy-MM-dd'T'HH:mm:ssZ", "UTC-5", ""),
            "1969-12-31T19:00:00-0500"
        );
    }

    #[test]
    fn longer_bars_begin_and_end_with_their_market() {
        let clock = |market, secs| Clock {
            market,
            span: Span::from_secs(secs),
        };
        let us = clock(Market::UsStocks, 900);
        let day = Span::parse("D").unwrap();
        let friday = at("2026-03-06T20:45:00Z");
        assert_eq!(us.closes(friday), at("2026-03-06T21:00:00Z"));
        assert_eq!(us.bucket(day, friday), day_of(2026, 3, 6));
        assert_eq!(us.bucket_closes(day, day_of(2026, 3, 6)), us.closes(friday));
        let week = Span::parse("W").unwrap();
        assert_eq!(us.bucket(week, friday), day_of(2026, 3, 2));
        assert_eq!(
            us.bucket_closes(week, day_of(2026, 3, 2)),
            us.closes(friday)
        );
        assert_eq!(
            us.bucket(Span::parse("60").unwrap(), at("2026-03-06T15:15:00Z")),
            at("2026-03-06T14:30:00Z")
        );
        let utc = clock(Market::Always, 3600);
        let month = Span::parse("M").unwrap();
        assert_eq!(
            utc.bucket(month, at("2026-02-14T05:00:00Z")),
            day_of(2026, 2, 1)
        );
        assert_eq!(
            utc.bucket_closes(month, day_of(2026, 2, 1)),
            at("2026-03-01T00:00:00Z")
        );
        let fx = clock(Market::Forex, 14_400);
        assert_eq!(
            fx.bucket(day, at("2026-03-05T22:00:00Z")),
            day_of(2026, 3, 6)
        );
        assert_eq!(
            clock(Market::Forex, DAY).opens(day_of(2026, 3, 6) * DAY),
            at("2026-03-05T22:00:00Z")
        );
    }
}
