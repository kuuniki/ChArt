//! The `ta.*` functions that need memory of their own. The rest is written in the language itself,
//! see `prelude.pine`.
//!
//! A `Site` belongs to one call in the code. `was` and `past` describe the bars before this one, so
//! running a bar again gives what running it once would have given.

use wickit_indicators::ta;

use crate::{
    names::Table,
    program::Price,
    run::{Site, St},
    time::{Span, Unit, turns},
    value::V,
};

const MOST: i64 = 10_000;

fn length(v: &V) -> usize {
    v.i().filter(|n| (1..=MOST).contains(n)).unwrap_or(0) as usize
}

/// `ta.highest(10)` leaves the source out.
fn source(st: &St, v: &V, other: Price) -> f64 {
    if v.given() {
        v.f()
    } else {
        st.price(other, 0).f()
    }
}

impl Site {
    /// Runs `f` over the last `n` values with `x` as the newest. Values that are missing do not count,
    /// unless `gaps`: then they take their place in the row.
    fn window(&mut self, x: f64, n: usize, gaps: bool, f: impl FnOnce(&[f64]) -> f64) -> f64 {
        self.touched = true;
        self.now = x;
        self.skip = x.is_nan() && !gaps;
        if !self.skip {
            self.past.push(x);
        }
        let len = self.past.len();
        let made = if n == 0 || len < n {
            f64::NAN
        } else {
            f(&self.past[len - n..])
        };
        if !self.skip {
            self.past.pop();
        }
        made
    }

    /// Exponential smoothing that starts from the average of the first `n` values.
    fn smooth(&mut self, x: f64, n: usize, alpha: f64) -> f64 {
        let [value, count, sum, ..] = self.was;
        self.touched = true;
        self.skip = true;
        self.is = self.was;
        if x.is_nan() || n == 0 {
            return if x.is_nan() { value } else { f64::NAN };
        }
        if value.is_nan() {
            let count = if count.is_nan() { 1.0 } else { count + 1.0 };
            let sum = if count == 1.0 { x } else { sum + x };
            let value = if count >= n as f64 {
                sum / n as f64
            } else {
                f64::NAN
            };
            self.is[..3].copy_from_slice(&[value, count, sum]);
        } else {
            self.is[0] = alpha * x + (1.0 - alpha) * value;
        }
        self.is[0]
    }

    /// The value one bar ago, while remembering this one.
    fn swap(&mut self, k: usize, x: f64) -> f64 {
        self.touched = true;
        self.skip = true;
        self.is[k] = x;
        self.was[k]
    }
}

fn site(st: &mut St, at: u32) -> &mut Site {
    &mut st.sites[at as usize]
}

fn best(w: &[f64], high: bool) -> f64 {
    let first = if high { f64::MIN } else { f64::MAX };
    let found = w
        .iter()
        .copied()
        .fold(first, if high { f64::max } else { f64::min });
    if found == first { f64::NAN } else { found }
}

fn extreme(st: &mut St, at: u32, a: &[V], high: bool) -> V {
    let x = source(st, &a[0], if high { Price::High } else { Price::Low });
    let n = length(&a[1]);
    site(st, at).window(x, n, false, |w| best(w, high)).into()
}

/// How far back the extreme is, as zero or a negative number. The newest of equals counts.
fn extreme_bars(st: &mut St, at: u32, a: &[V], high: bool) -> V {
    let x = source(st, &a[0], if high { Price::High } else { Price::Low });
    let n = length(&a[1]);
    let found = site(st, at).window(x, n, true, |w| {
        let top = best(w, high);
        w.iter()
            .rposition(|x| *x == top)
            .map_or(f64::NAN, |i| i as f64 - (w.len() - 1) as f64)
    });
    if found.is_nan() {
        V::Na
    } else {
        V::Int(found as i64)
    }
}

fn crosses(st: &mut St, at: u32, a: &[V], up: bool, down: bool) -> V {
    let (x, y) = (a[0].f(), a[1].f());
    let s = site(st, at);
    let (px, py) = (s.swap(0, x), s.swap(1, y));
    if [x, y, px, py].iter().any(|v| v.is_nan()) {
        return V::Bool(false);
    }
    // Through `binary`, so that rounding noise is no cross.
    let more =
        |x: f64, y: f64| crate::value::binary(crate::value::Op::More, &V::Num(x), &V::Num(y)).yes();
    V::Bool((up && more(x, y) && !more(px, py)) || (down && more(y, x) && !more(py, px)))
}

/// The best price with `left` bars before it that are not better and `right` bars after it that are
/// worse, reported `right` bars late.
fn pivot(st: &mut St, at: u32, a: &[V], high: bool) -> V {
    let x = source(st, &a[0], if high { Price::High } else { Price::Low });
    let (left, right) = (
        a[1].i_or(0).clamp(0, MOST) as usize,
        a[2].i_or(0).clamp(0, MOST) as usize,
    );
    let made = site(st, at).window(x, left + right + 1, true, |w| {
        let top = w[left];
        let beaten = |x: f64, or_equal: bool| {
            let (x, top) = if high { (x, top) } else { (-x, -top) };
            x > top || (or_equal && x == top)
        };
        let stands = !top.is_nan()
            && !w[..left].iter().any(|x| beaten(*x, false))
            && !w[left + 1..].iter().any(|x| beaten(*x, true));
        if stands { top } else { f64::NAN }
    });
    made.into()
}

/// All values in a row went the same way.
fn runs(st: &mut St, at: u32, a: &[V], up: bool) -> V {
    let n = length(&a[1]);
    let made = site(st, at).window(a[0].f(), n + 1, true, |w| {
        let (last, before) = (w[n], &w[..n]);
        f64::from(u8::from(
            before
                .iter()
                .all(|x| if up { last > *x } else { last < *x }),
        ))
    });
    V::Bool(made == 1.0)
}

fn sorted(w: &[f64]) -> Vec<f64> {
    let mut all = w.to_vec();
    all.sort_by(f64::total_cmp);
    all
}

pub fn percentile_linear(sorted: &[f64], p: f64) -> f64 {
    let place = p / 100.0 * sorted.len() as f64 - 0.5;
    let low = place.floor().clamp(0.0, sorted.len() as f64 - 1.0);
    let high = (low + 1.0).min(sorted.len() as f64 - 1.0);
    let part = (place - low).clamp(0.0, 1.0);
    sorted[low as usize] + part * (sorted[high as usize] - sorted[low as usize])
}

pub fn percentile_nearest(sorted: &[f64], p: f64) -> f64 {
    let rank = (p / 100.0 * sorted.len() as f64)
        .ceil()
        .clamp(1.0, sorted.len() as f64);
    sorted[rank as usize - 1]
}

/// The most frequent value; the smallest of equals.
pub fn mode(sorted: &[f64]) -> f64 {
    let (mut best, mut most) = (f64::NAN, 0);
    for run in sorted.chunk_by(|a, b| a == b) {
        if run.len() > most {
            (best, most) = (run[0], run.len());
        }
    }
    best
}

pub fn variance(w: &[f64], biased: bool) -> f64 {
    let (_, dev) = ta::mean_stdev(w);
    let n = w.len() as f64;
    if biased {
        dev * dev
    } else {
        dev * dev * n / (n - 1.0)
    }
}

/// `ta.vwap(source, anchor, stdev_mult)`
fn vwap(st: &mut St, at: u32, a: &[V]) -> V {
    let x = source(st, &a[0], Price::Hlc3);
    let begins = if a[1].given() {
        a[1].yes()
    } else {
        turns(
            st,
            Span {
                unit: Unit::Day,
                n: 1,
            },
        )
    };
    let volume = st.bar().v;
    let s = site(st, at);
    let [sum, weight, square, ..] = s.was;
    let fresh = begins || weight.is_nan();
    let (sum, weight, square) = if fresh {
        (0.0, 0.0, 0.0)
    } else {
        (sum, weight, square)
    };
    s.touched = true;
    s.skip = true;
    if !x.is_nan() {
        s.is[..3].copy_from_slice(&[sum + x * volume, weight + volume, square + x * x * volume]);
    }
    let [sum, weight, square, ..] = s.is;
    let mean = sum / weight;
    if !a[2].given() {
        return if mean.is_finite() { mean.into() } else { V::Na };
    }
    let dev = (square / weight - mean * mean).max(0.0).sqrt() * a[2].f();
    V::Tuple(std::sync::Arc::new(
        [mean, mean + dev, mean - dev]
            .iter()
            .map(|x| V::num(*x))
            .collect(),
    ))
}

/// Wilder's parabolic stop. State: the stop, the extreme, the speed, and 1 for up or -1 for down.
fn sar(st: &mut St, at: u32, a: &[V]) -> V {
    let (start, by, most) = (a[0].f(), a[1].f(), a[2].f());
    let i = st.at();
    let bar = *st.bar();
    let (one, two) = (
        i.checked_sub(1).map(|i| st.bars[i]),
        i.checked_sub(2).map(|i| st.bars[i]),
    );
    let s = site(st, at);
    s.touched = true;
    s.skip = true;
    let Some(one) = one else {
        return V::Na;
    };
    let [stop, mut extreme, mut speed, mut way, ..] = s.was;
    let mut first = false;
    let mut next = if way.is_nan() {
        first = true;
        way = if bar.c > one.c { 1.0 } else { -1.0 };
        extreme = if way > 0.0 { bar.h } else { bar.l };
        speed = start;
        if way > 0.0 { one.l } else { one.h }
    } else {
        stop
    };
    next += speed * (extreme - next);
    if way > 0.0 && next > bar.l {
        (first, way) = (true, -1.0);
        next = bar.h.max(extreme);
        (extreme, speed) = (bar.l, start);
    } else if way < 0.0 && next < bar.h {
        (first, way) = (true, 1.0);
        next = bar.l.min(extreme);
        (extreme, speed) = (bar.h, start);
    }
    if !first {
        let better = if way > 0.0 {
            bar.h > extreme
        } else {
            bar.l < extreme
        };
        if better {
            extreme = if way > 0.0 { bar.h } else { bar.l };
            speed = (speed + by).min(most);
        }
    }
    // The stop never enters the range of the last two bars.
    for b in [Some(one), two].into_iter().flatten() {
        next = if way > 0.0 {
            next.min(b.l)
        } else {
            next.max(b.h)
        };
    }
    s.is[..4].copy_from_slice(&[next, extreme, speed, way]);
    next.into()
}

pub const TABLE: Table = &[
    ("ta.sma(source,length):f", |st, at, a| {
        site(st, at)
            .window(a[0].f(), length(&a[1]), false, ta::mean)
            .into()
    }),
    ("ta.ema(source,length):f", |st, at, a| {
        let n = length(&a[1]);
        site(st, at)
            .smooth(a[0].f(), n, 2.0 / (n as f64 + 1.0))
            .into()
    }),
    ("ta.rma(source,length):f", |st, at, a| {
        let n = length(&a[1]);
        site(st, at).smooth(a[0].f(), n, 1.0 / n as f64).into()
    }),
    ("ta.wma(source,length):f", |st, at, a| {
        let made = site(st, at).window(a[0].f(), length(&a[1]), false, |w| {
            let n = w.len() as f64;
            let total: f64 = w.iter().zip(1..).map(|(x, i)| x * f64::from(i)).sum();
            total / (n * (n + 1.0) / 2.0)
        });
        made.into()
    }),
    ("math.sum(source,length):f", |st, at, a| {
        site(st, at)
            .window(a[0].f(), length(&a[1]), false, |w| w.iter().sum())
            .into()
    }),
    ("ta.highest(length):f", |st, at, a| {
        extreme(st, at, &[V::Void, a[0].clone()], true)
    }),
    ("ta.highest(source,length):f", |st, at, a| {
        extreme(st, at, a, true)
    }),
    ("ta.lowest(length):f", |st, at, a| {
        extreme(st, at, &[V::Void, a[0].clone()], false)
    }),
    ("ta.lowest(source,length):f", |st, at, a| {
        extreme(st, at, a, false)
    }),
    ("ta.highestbars(length):i", |st, at, a| {
        extreme_bars(st, at, &[V::Void, a[0].clone()], true)
    }),
    ("ta.highestbars(source,length):i", |st, at, a| {
        extreme_bars(st, at, a, true)
    }),
    ("ta.lowestbars(length):i", |st, at, a| {
        extreme_bars(st, at, &[V::Void, a[0].clone()], false)
    }),
    ("ta.lowestbars(source,length):i", |st, at, a| {
        extreme_bars(st, at, a, false)
    }),
    ("ta.max(source):f", |st, at, a| {
        let s = site(st, at);
        let x = a[0].f().max(s.was[0]);
        s.swap(0, x);
        x.into()
    }),
    ("ta.min(source):f", |st, at, a| {
        let s = site(st, at);
        let x = a[0].f().min(s.was[0]);
        s.swap(0, x);
        x.into()
    }),
    ("ta.cum(source):f", |st, at, a| {
        let s = site(st, at);
        let x = s.was[0].max(f64::MIN) * f64::from(u8::from(!s.was[0].is_nan()));
        let x = x + a[0].f_or(0.0);
        s.swap(0, x);
        x.into()
    }),
    ("ta.stdev(source,length,biased?):f", |st, at, a| {
        let biased = a[2].yes_or(true);
        site(st, at)
            .window(a[0].f(), length(&a[1]), false, |w| {
                variance(w, biased).sqrt()
            })
            .into()
    }),
    ("ta.variance(source,length,biased?):f", |st, at, a| {
        let biased = a[2].yes_or(true);
        site(st, at)
            .window(a[0].f(), length(&a[1]), false, |w| variance(w, biased))
            .into()
    }),
    ("ta.dev(source,length):f", |st, at, a| {
        let made = site(st, at).window(a[0].f(), length(&a[1]), false, |w| {
            let m = ta::mean(w);
            w.iter().map(|x| (x - m).abs()).sum::<f64>() / w.len() as f64
        });
        made.into()
    }),
    ("ta.linreg(source,length,offset):f", |st, at, a| {
        let back = a[2].f_or(0.0);
        let made = site(st, at).window(a[0].f(), length(&a[1]), true, |w| {
            let (first, slope) = ta::linreg(w);
            first + slope * (w.len() as f64 - 1.0 - back)
        });
        made.into()
    }),
    ("ta.median(source,length):f", |st, at, a| {
        site(st, at)
            .window(a[0].f(), length(&a[1]), false, |w| {
                percentile_linear(&sorted(w), 50.0)
            })
            .into()
    }),
    ("ta.mode(source,length):f", |st, at, a| {
        site(st, at)
            .window(a[0].f(), length(&a[1]), false, |w| mode(&sorted(w)))
            .into()
    }),
    ("ta.range(source,length):f", |st, at, a| {
        site(st, at)
            .window(a[0].f(), length(&a[1]), false, |w| {
                best(w, true) - best(w, false)
            })
            .into()
    }),
    (
        "ta.percentile_linear_interpolation(source,length,percentage):f",
        |st, at, a| {
            let p = a[2].f();
            site(st, at)
                .window(a[0].f(), length(&a[1]), false, |w| {
                    percentile_linear(&sorted(w), p)
                })
                .into()
        },
    ),
    (
        "ta.percentile_nearest_rank(source,length,percentage):f",
        |st, at, a| {
            let p = a[2].f();
            site(st, at)
                .window(a[0].f(), length(&a[1]), false, |w| {
                    percentile_nearest(&sorted(w), p)
                })
                .into()
        },
    ),
    ("ta.percentrank(source,length):f", |st, at, a| {
        let n = length(&a[1]);
        let made = site(st, at).window(a[0].f(), n + 1, false, |w| {
            let last = w[n];
            100.0 * w[..n].iter().filter(|x| **x <= last).count() as f64 / n as f64
        });
        made.into()
    }),
    ("ta.correlation(source1,source2,length):f", |st, at, a| {
        // Both series share one row: x, y, x, y.
        let n = length(&a[2]);
        let (x, y) = (a[0].f(), a[1].f());
        let s = site(st, at);
        s.touched = true;
        s.skip = true;
        // Two numbers per bar do not fit the usual row, so this one is written here.
        if s.was[0].is_nan() {
            s.was[0] = 0.0;
        }
        let kept = s.was[0] as usize * 2;
        s.past.truncate(kept);
        s.past.extend([x, y]);
        s.is[0] = s.was[0] + 1.0;
        let len = s.past.len();
        if n == 0 || len < 2 * n {
            return V::Na;
        }
        let w = &s.past[len - 2 * n..];
        let mean = |k: usize| w.iter().skip(k).step_by(2).sum::<f64>() / n as f64;
        let (mx, my) = (mean(0), mean(1));
        let (mut xy, mut xx, mut yy) = (0.0, 0.0, 0.0);
        for p in w.as_chunks::<2>().0 {
            let (dx, dy) = (p[0] - mx, p[1] - my);
            xy += dx * dy;
            xx += dx * dx;
            yy += dy * dy;
        }
        let made = xy / (xx * yy).sqrt();
        if made.is_finite() { made.into() } else { V::Na }
    }),
    ("ta.change(source:b):b", |st, at, a| {
        let x = a[0].f();
        let was = site(st, at).swap(0, x);
        V::Bool(!was.is_nan() && was != x)
    }),
    ("ta.change(source,length?):f", |st, at, a| {
        let n = if a[1].given() { length(&a[1]) } else { 1 };
        let x = a[0].f();
        let made = site(st, at).window(x, n + 1, true, |w| x - w[0]);
        if matches!(a[0], V::Int(_)) && !made.is_nan() {
            V::Int(made as i64)
        } else {
            made.into()
        }
    }),
    ("ta.crossover(source1,source2):b", |st, at, a| {
        crosses(st, at, a, true, false)
    }),
    ("ta.crossunder(source1,source2):b", |st, at, a| {
        crosses(st, at, a, false, true)
    }),
    ("ta.cross(source1,source2):b", |st, at, a| {
        crosses(st, at, a, true, true)
    }),
    ("ta.rising(source,length):b", |st, at, a| {
        runs(st, at, a, true)
    }),
    ("ta.falling(source,length):b", |st, at, a| {
        runs(st, at, a, false)
    }),
    ("ta.barssince(condition):i", |st, at, a| {
        let s = site(st, at);
        let n = if a[0].yes() { 0.0 } else { s.was[0] + 1.0 };
        s.swap(0, n);
        if n.is_nan() { V::Na } else { V::Int(n as i64) }
    }),
    (
        "ta.valuewhen(condition,source,occurrence):=1",
        |st, at, a| {
            let back = a[2].i_or(0).clamp(0, 5000) as usize;
            let s = site(st, at);
            s.touched = true;
            s.skip = !a[0].yes();
            s.now = a[1].f();
            let len = s.past.len();
            let x = if s.skip {
                len.checked_sub(back + 1).map_or(f64::NAN, |i| s.past[i])
            } else if back == 0 {
                s.now
            } else {
                len.checked_sub(back).map_or(f64::NAN, |i| s.past[i])
            };
            match a[1] {
                _ if x.is_nan() => V::Na,
                V::Int(_) => V::Int(x as i64),
                V::Bool(_) => V::Bool(x != 0.0),
                V::Color(_) => V::Color(x as u32),
                _ => x.into(),
            }
        },
    ),
    ("fixnan(source):=0", |st, at, a| {
        let s = site(st, at);
        let x = match &a[0] {
            V::Color(c) => f64::from(*c),
            v => v.f(),
        };
        let x = if x.is_nan() { s.was[0] } else { x };
        s.swap(0, x);
        match a[0] {
            V::Color(_) => a[0].clone(),
            V::Int(_) => a[0].clone(),
            _ => x.into(),
        }
    }),
    ("ta.pivothigh(leftbars,rightbars):f", |st, at, a| {
        pivot(st, at, &[V::Void, a[0].clone(), a[1].clone()], true)
    }),
    ("ta.pivothigh(source,leftbars,rightbars):f", |st, at, a| {
        pivot(st, at, a, true)
    }),
    ("ta.pivotlow(leftbars,rightbars):f", |st, at, a| {
        pivot(st, at, &[V::Void, a[0].clone(), a[1].clone()], false)
    }),
    ("ta.pivotlow(source,leftbars,rightbars):f", |st, at, a| {
        pivot(st, at, a, false)
    }),
    ("ta.vwap(source?,anchor?):f", |st, at, a| {
        vwap(st, at, &[a[0].clone(), a[1].clone(), V::Void])
    }),
    ("ta.vwap(source,anchor,stdev_mult):*", vwap),
    ("ta.sar(start,inc,max):f", sar),
    ("ta.swma(source):f", |st, at, a| {
        site(st, at)
            .window(a[0].f(), 4, true, |w| {
                (w[0] + 2.0 * w[1] + 2.0 * w[2] + w[3]) / 6.0
            })
            .into()
    }),
    (
        "ta.alma(series,length,offset,sigma,floor?):f",
        |st, at, a| {
            let (offset, sigma) = (a[2].f(), a[3].f());
            let round = a[4].yes_or(false);
            let made = site(st, at).window(a[0].f(), length(&a[1]), true, |w| {
                let n = w.len() as f64;
                let m = offset * (n - 1.0);
                let m = if round { m.floor() } else { m };
                let s = n / sigma;
                let (mut total, mut weights) = (0.0, 0.0);
                for (i, x) in w.iter().enumerate() {
                    let weight = libm::exp(-(i as f64 - m) * (i as f64 - m) / (2.0 * s * s));
                    total += x * weight;
                    weights += weight;
                }
                total / weights
            });
            made.into()
        },
    ),
];
