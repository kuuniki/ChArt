use serde::{Serialize, Serializer, ser::SerializeTuple};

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

#[cfg(test)]
mod tests {
    use super::*;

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
