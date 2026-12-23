//! Today's minutes of one symbol: full-market ones up to 15 minutes ago, IEX ones after that.
//! Pure; time comes in as an argument.

use std::collections::BTreeMap;

use wickit_core::{
    Bar, Calendar, Timeframe,
    date::{DAY, ny, ny_time},
};

use crate::providers::Coverage;

pub const MINUTE: i64 = 60;

/// Which parts of a minute bar a trade may change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    pub open_close: bool,
    pub high_low: bool,
    pub volume: bool,
}

/// Alpaca's table for minute bars (docs/market-data-faq, "How are bars aggregated?").
/// With several conditions the strictest one counts.
pub fn rule(conditions: &[String], tape: &str) -> Rule {
    let mut rule = Rule {
        open_close: true,
        high_low: true,
        volume: true,
    };
    for condition in conditions {
        let (price, volume) = match condition.trim() {
            // `B` is an average price on NYSE tapes, but a normal bunched trade on Nasdaq's.
            "B" => (tape == "C", true),
            "C" | "G" | "H" | "I" | "N" | "P" | "R" | "U" | "V" | "W" | "Z" | "4" | "7" => {
                (false, true)
            }
            "M" | "Q" | "9" => (false, false),
            _ => (true, true),
        };
        rule.open_close &= price;
        rule.high_low &= price;
        rule.volume &= volume;
    }
    rule
}

#[derive(Debug, Default)]
pub struct Book {
    sip: BTreeMap<i64, Bar>,
    iex: BTreeMap<i64, Bar>,
    /// Volume of odd lots that arrived before the first trade that sets a price.
    early: Option<(i64, f64)>,
    /// Minutes before this come from `sip`.
    full_through: i64,
    /// The last minute that Alpaca itself has summed up.
    official: i64,
    last_trade: i64,
    ready: bool,
}

/// 04:00 New York time on the trading date that `t` falls on.
pub fn day_start(t: i64) -> i64 {
    ny_time(ny(t).0, 4 * 3600)
}

impl Book {
    pub fn is_ready(&self) -> bool {
        self.ready
    }

    pub fn full_through(&self) -> i64 {
        self.full_through
    }

    /// First answer from REST. `iex` must hold finished minutes only; what the socket already
    /// delivered for later minutes stays.
    pub fn seed(&mut self, sip: Vec<Bar>, iex: Vec<Bar>, full_through: i64) {
        for bar in iex {
            self.official = self.official.max(bar.t);
            self.iex.insert(bar.t, bar);
        }
        self.advance(sip, full_through);
        self.ready = true;
    }

    /// Full-market minutes for everything up to `full_through` replace the IEX ones.
    pub fn advance(&mut self, sip: Vec<Bar>, full_through: i64) {
        self.sip.extend(sip.into_iter().map(|b| (b.t, b)));
        self.full_through = self.full_through.max(full_through);
        self.iex = self.iex.split_off(&self.full_through);
        self.sip.split_off(&self.full_through);
    }

    /// Drops everything before `t`.
    pub fn trim(&mut self, t: i64) {
        self.sip = self.sip.split_off(&t);
        self.iex = self.iex.split_off(&t);
    }

    /// Returns whether a bar changed.
    pub fn trade(&mut self, ms: i64, price: f64, size: f64, rule: Rule) -> bool {
        let t = ms.div_euclid(MINUTE * 1000) * MINUTE;
        // A straggler: Alpaca sends an updated bar for it.
        if t <= self.official || t < self.full_through || !(price > 0.0 && size >= 0.0) {
            return false;
        }
        let size = if rule.volume { size } else { 0.0 };
        if let Some(bar) = self.iex.get_mut(&t) {
            bar.v += size;
            if rule.high_low {
                bar.h = bar.h.max(price);
                bar.l = bar.l.min(price);
            }
            if rule.open_close && ms >= self.last_trade {
                bar.c = price;
                self.last_trade = ms;
            }
            return true;
        }
        let early = match self.early {
            Some((minute, v)) if minute == t => v,
            _ => 0.0,
        };
        if rule.open_close {
            self.iex
                .insert(t, Bar::new(t, price, price, price, price, early + size));
            self.last_trade = ms;
            self.early = None;
            true
        } else {
            self.early = Some((t, early + size));
            false
        }
    }

    /// A finished minute as summed up by Alpaca, or its correction.
    pub fn finished(&mut self, bar: Bar) -> bool {
        if bar.t < self.full_through || !bar.is_sane() {
            return false;
        }
        self.official = self.official.max(bar.t);
        self.iex.insert(bar.t, bar) != Some(bar)
    }

    pub fn minutes(&self) -> impl Iterator<Item = Bar> {
        self.sip.values().chain(self.iex.values()).copied()
    }
}

/// How much of the time from `from` to `to` is covered by full-market data.
pub fn coverage(from: i64, to: i64, full_through: i64) -> Coverage {
    if to <= full_through {
        Coverage::Full
    } else if from >= full_through {
        Coverage::IexOnly
    } else {
        Coverage::Mixed
    }
}

/// Bars of `tf` made from ascending minutes. `cal` decides which minutes count.
pub fn fold(
    cal: &Calendar,
    tf: Timeframe,
    minutes: impl IntoIterator<Item = Bar>,
    full_through: i64,
) -> Vec<(Bar, Coverage)> {
    let mut bars: Vec<Bar> = Vec::new();
    // Alpaca's daily bars count extended-hours volume but not its prices (condition T).
    let mut before_open = (i64::MIN, 0.0);
    for minute in minutes {
        let label = cal.bucket(tf, minute.t);
        let counts = cal.is_open(minute.t);
        match bars.last_mut() {
            Some(last) if last.t == label => {
                if counts {
                    last.absorb(&minute);
                } else if tf == Timeframe::D1 {
                    last.v += minute.v;
                }
            }
            _ if counts => {
                let early = if before_open.0 == label {
                    before_open.1
                } else {
                    0.0
                };
                bars.push(Bar {
                    t: label,
                    v: minute.v + early,
                    ..minute
                });
            }
            _ if tf == Timeframe::D1 => {
                if before_open.0 != label {
                    before_open = (label, 0.0);
                }
                before_open.1 += minute.v;
            }
            _ => {}
        }
    }
    bars.into_iter()
        .map(|bar| {
            let (from, to) = if tf == Timeframe::D1 {
                let day = bar.t / DAY;
                (ny_time(day, 4 * 3600), ny_time(day, 20 * 3600))
            } else {
                cal.span(tf, bar.t)
            };
            (bar, coverage(from, to, full_through))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use wickit_core::date::parse_ms;

    fn at(s: &str) -> i64 {
        parse_ms(s).unwrap() / 1000
    }

    fn regular() -> Calendar {
        Calendar::UsStocks {
            extended: false,
            days: Arc::default(),
        }
    }

    fn flat(t: i64, p: f64, v: f64) -> Bar {
        Bar::new(t, p, p, p, p, v)
    }

    const ALL: Rule = Rule {
        open_close: true,
        high_low: true,
        volume: true,
    };

    #[test]
    fn conditions() {
        let r = |c: &[&str], tape| rule(&c.iter().map(|s| s.to_string()).collect::<Vec<_>>(), tape);
        assert_eq!(r(&["@"], "C"), ALL);
        assert_eq!(r(&[" ", "F", "T"], "A"), ALL);
        assert_eq!(
            r(&["@", "I"], "C"),
            Rule {
                volume: true,
                open_close: false,
                high_low: false
            }
        );
        assert!(r(&["B"], "C").open_close && !r(&["B"], "A").open_close);
        assert!(!r(&["M"], "A").volume);
    }

    #[test]
    fn trades_build_a_minute_until_alpaca_sums_it_up() {
        let t = at("2026-03-10T15:00:00Z");
        let mut book = Book::default();
        book.seed(vec![], vec![], t - 900);
        let odd = Rule {
            open_close: false,
            high_low: false,
            volume: true,
        };
        // An odd lot alone makes no bar, but its volume is kept.
        assert!(!book.trade(t * 1000, 9.0, 5.0, odd));
        assert!(book.trade(t * 1000 + 10, 10.0, 100.0, ALL));
        assert!(book.trade(t * 1000 + 30, 12.0, 1.0, ALL));
        // Late and out of order: high and low move, the close does not.
        assert!(book.trade(t * 1000 + 20, 8.0, 1.0, ALL));
        assert_eq!(
            book.minutes().last(),
            Some(Bar::new(t, 10.0, 12.0, 8.0, 12.0, 107.0))
        );
        assert!(book.finished(Bar::new(t, 10.0, 12.0, 8.0, 11.0, 110.0)));
        assert!(!book.trade(t * 1000 + 50_000, 99.0, 1.0, ALL));
        assert_eq!(book.minutes().last().map(|b| (b.t, b.c)), Some((t, 11.0)));
    }

    #[test]
    fn full_market_minutes_replace_iex() {
        let t = at("2026-03-10T15:00:00Z");
        let mut book = Book::default();
        book.seed(
            vec![flat(t - 60, 10.0, 1000.0)],
            vec![flat(t, 11.0, 20.0), flat(t + 60, 12.0, 30.0)],
            t,
        );
        let h1 = |b: &Book| fold(&regular(), Timeframe::H1, b.minutes(), b.full_through());
        assert_eq!(h1(&book)[0].0.v, 1050.0);
        assert_eq!(h1(&book)[0].1, Coverage::Mixed);
        // IEX traded in the second minute, but so far only the first is available in full.
        book.advance(vec![flat(t, 11.5, 900.0)], t + 60);
        assert_eq!(h1(&book)[0].0.v, 1930.0);
        // Nothing overwrites a settled minute.
        assert!(!book.finished(flat(t, 11.0, 21.0)));
        let m1 = fold(
            &regular(),
            Timeframe::M1,
            book.minutes(),
            book.full_through(),
        );
        assert_eq!(
            m1.iter().map(|b| b.1).collect::<Vec<_>>(),
            [Coverage::Full, Coverage::Full, Coverage::IexOnly]
        );
    }

    #[test]
    fn daily_bars_count_extended_volume_but_not_its_prices() {
        let minutes = [
            flat(at("2026-03-10T12:00:00Z"), 50.0, 1.0),
            flat(at("2026-03-10T13:30:00Z"), 10.0, 2.0),
            flat(at("2026-03-10T19:59:00Z"), 11.0, 4.0),
            flat(at("2026-03-10T21:00:00Z"), 70.0, 8.0),
        ];
        let label = at("2026-03-10T00:00:00Z");
        let day = |full| fold(&regular(), Timeframe::D1, minutes, full);
        assert_eq!(
            day(at("2026-03-10T22:00:00Z")),
            [(
                Bar::new(label, 10.0, 11.0, 10.0, 11.0, 15.0),
                Coverage::Mixed
            )]
        );
        assert_eq!(day(at("2026-03-11T00:00:00Z"))[0].1, Coverage::Full);
        // Regular 30-minute bars ignore both ends.
        assert_eq!(fold(&regular(), Timeframe::M30, minutes, 0).len(), 2);
        // Nothing yet before the open.
        assert!(fold(&regular(), Timeframe::D1, minutes[..1].to_vec(), 0).is_empty());
    }
}
