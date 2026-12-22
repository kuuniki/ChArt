use wickline_indicators::Bar;

/// Small deterministic generator (SplitMix64).
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    /// A candle around `price`, on a coarse tick so ties, flat bars and empty bars happen.
    pub fn bar(&mut self, t: i64, price: f64) -> Bar {
        let tick = |x: f64| (x * 2.0).round() / 2.0;
        let flat = self.below(8) == 0;
        let mut p = || {
            if flat {
                tick(price)
            } else {
                tick(price + self.unit() * 4.0 - 2.0)
            }
        };
        let (o, a, b, c) = (p(), p(), p(), p());
        let h = o.max(a).max(b).max(c);
        let l = o.min(a).min(b).min(c);
        let v = if self.below(8) == 0 {
            0.0
        } else {
            tick(self.unit() * 50.0)
        };
        Bar { t, o, h, l, c, v }
    }
}

/// `n` bars of `tf` seconds with gaps and flat stretches, starting mid-week on 2024-02-28 07:00 UTC.
pub fn bars(rng: &mut Rng, n: usize, tf: i64) -> Vec<Bar> {
    let (mut t, mut price) = (1_709_103_600 / tf * tf, 100.0);
    (0..n)
        .map(|i| {
            t += tf * if rng.below(40) == 0 { 7 } else { 1 };
            if !(60..90).contains(&(i % 200)) {
                price = (price + rng.unit() * 3.0 - 1.5).max(20.0);
                rng.bar(t, price)
            } else {
                let p = price.round();
                Bar {
                    t,
                    o: p,
                    h: p,
                    l: p,
                    c: p,
                    v: 0.0,
                }
            }
        })
        .collect()
}
