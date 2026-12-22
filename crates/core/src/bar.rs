use serde::{Serialize, Serializer, ser::SerializeTuple};

use crate::Timeframe;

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

    /// A bar holding a single trade.
    pub const fn from_trade(t: i64, price: f64, size: f64) -> Self {
        Self::new(t, price, price, price, price, size)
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

/// On the wire a bar is `[t,o,h,l,c,v]`. Volume is rounded because summing leaves float noise.
impl Serialize for Bar {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut t = s.serialize_tuple(6)?;
        t.serialize_element(&self.t)?;
        t.serialize_element(&self.o)?;
        t.serialize_element(&self.h)?;
        t.serialize_element(&self.l)?;
        t.serialize_element(&self.c)?;
        t.serialize_element(&((self.v * 1e8).round() / 1e8))?;
        t.end()
    }
}

/// Folds ascending bars into `tf` buckets. A bucket whose first bars are missing from the input
/// comes out partial; the caller decides whether to keep it.
pub fn aggregate(bars: &[Bar], tf: Timeframe) -> Vec<Bar> {
    let mut out: Vec<Bar> = Vec::new();
    for bar in bars {
        let start = tf.bucket(bar.t);
        match out.last_mut() {
            Some(last) if last.t == start => last.absorb(bar),
            _ => out.push(Bar { t: start, ..*bar }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONDAY: i64 = 1_704_067_200;

    #[test]
    fn folds_hours_into_four_hours() {
        let bars: Vec<Bar> = (0..6)
            .map(|i| {
                let p = 100.0 + i as f64;
                Bar::new(MONDAY + i * 3600, p, p + 2.0, p - 3.0, p + 1.0, 1.5)
            })
            .collect();
        let out = aggregate(&bars, Timeframe::H4);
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
        let out = aggregate(&bars, Timeframe::W1);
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
        let out = aggregate(&bars, Timeframe::H4);
        assert_eq!(
            out.iter().map(|b| b.t).collect::<Vec<_>>(),
            [MONDAY, MONDAY + 28_800]
        );
        assert!(aggregate(&[], Timeframe::H4).is_empty());
    }

    #[test]
    fn same_timeframe_is_identity() {
        let bars = [Bar::new(MONDAY, 1.0, 2.0, 0.5, 1.5, 3.0)];
        assert_eq!(aggregate(&bars, Timeframe::D1), bars);
    }

    #[test]
    fn wire_format_is_an_array_with_clean_volume() {
        let bar = Bar::new(60, 1.0, 2.5, 0.5, 2.0, 0.1 + 0.2);
        assert_eq!(
            serde_json::to_string(&bar).unwrap(),
            "[60,1.0,2.5,0.5,2.0,0.3]"
        );
    }

    #[test]
    fn sanity_check() {
        assert!(Bar::new(0, 1.0, 2.0, 0.5, 1.5, 0.0).is_sane());
        assert!(!Bar::new(0, 1.0, 0.9, 0.5, 1.5, 0.0).is_sane());
        assert!(!Bar::new(0, f64::NAN, 2.0, 0.5, 1.5, 0.0).is_sane());
        assert!(!Bar::new(0, 0.0, 2.0, 0.0, 1.5, 0.0).is_sane());
    }
}
