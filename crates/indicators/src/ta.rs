//! Streaming building blocks that follow Pine's `ta.*` semantics.
//!
//! Every block has `step(value, new)`. `new = true` starts a bar, `new = false` replaces the value
//! of the current bar. A block keeps the state from before the current bar, so replacing a bar any
//! number of times gives exactly what a full recompute gives. For that to hold a kernel must step
//! ALL its blocks on EVERY call, with no early return.
//!
//! NaN means "no value". As documented for Pine, moving windows skip NaN inputs.

use crate::calendar::{Period, shift_day_open};

/// A value that depends on its own previous bar.
#[derive(Debug, Clone, Copy)]
pub struct Cell<T> {
    prev: T,
    cur: T,
}

impl<T: Copy> Cell<T> {
    pub const fn new(initial: T) -> Self {
        Self {
            prev: initial,
            cur: initial,
        }
    }

    /// The value at the end of the previous bar.
    pub fn begin(&mut self, new: bool) -> T {
        if new {
            self.prev = self.cur;
        }
        self.prev
    }

    pub fn set(&mut self, value: T) -> T {
        self.cur = value;
        value
    }

    /// Sets the current value and returns the previous bar's one (`x[1]`).
    pub fn swap(&mut self, value: T, new: bool) -> T {
        let prev = self.begin(new);
        self.cur = value;
        prev
    }
}

/// `x[1]`, NaN on the first bar.
pub fn prev() -> Cell<f64> {
    Cell::new(f64::NAN)
}

/// The last `n` values as one contiguous slice, oldest first. A mirrored ring: each value is stored
/// twice, `m` apart. The extra slot (m = n + 1) lets the current bar turn into NaN and back.
#[derive(Debug, Clone)]
pub struct Window {
    buf: Vec<f64>,
    n: usize,
    m: usize,
    pos: usize,
    committed: usize,
    filled: bool,
    keep_nan: bool,
}

impl Window {
    pub fn new(n: usize) -> Self {
        let n = n.max(1);
        Self {
            buf: vec![f64::NAN; 2 * (n + 1)],
            n,
            m: n + 1,
            pos: 0,
            committed: 0,
            filled: false,
            keep_nan: false,
        }
    }

    /// Counts NaN as a value, so positions are bars rather than values.
    pub fn by_bar(n: usize) -> Self {
        Self {
            keep_nan: true,
            ..Self::new(n)
        }
    }

    /// The window, or None while fewer than `n` values exist.
    pub fn step(&mut self, x: f64, new: bool) -> Option<&[f64]> {
        if new && self.filled {
            self.pos = (self.pos + 1) % self.m;
            self.committed = (self.committed + 1).min(self.n);
        }
        self.filled = self.keep_nan || !x.is_nan();
        if self.filled {
            self.buf[self.pos] = x;
            self.buf[self.pos + self.m] = x;
        }
        if self.committed + usize::from(self.filled) < self.n {
            return None;
        }
        let end = self.pos + self.m + usize::from(self.filled);
        Some(&self.buf[end - self.n..end])
    }

    fn map(&mut self, x: f64, new: bool, f: impl Fn(&[f64]) -> f64) -> f64 {
        self.step(x, new).map_or(f64::NAN, f)
    }

    pub fn sum(&mut self, x: f64, new: bool) -> f64 {
        self.map(x, new, |w| w.iter().sum())
    }

    /// `ta.sma`
    pub fn mean(&mut self, x: f64, new: bool) -> f64 {
        self.map(x, new, mean)
    }

    /// `ta.wma`
    pub fn weighted(&mut self, x: f64, new: bool) -> f64 {
        self.map(x, new, |w| {
            let n = w.len() as f64;
            let total: f64 = w.iter().zip(1..).map(|(x, i)| x * f64::from(i)).sum();
            total / (n * (n + 1.0) / 2.0)
        })
    }

    pub fn highest(&mut self, x: f64, new: bool) -> f64 {
        self.map(x, new, |w| w.iter().copied().fold(f64::MIN, f64::max))
    }

    pub fn lowest(&mut self, x: f64, new: bool) -> f64 {
        self.map(x, new, |w| w.iter().copied().fold(f64::MAX, f64::min))
    }
}

/// Whether `a` is above `b` by more than rounding noise at the size of `scale` (the price they come
/// from). 77.69 can come out as 77.68999999999505 when it is the difference of two prices; Pine
/// rounds both sides of a comparison to nine decimals for the same reason.
pub fn above(a: f64, b: f64, scale: f64) -> bool {
    a - b > 1e-12 * scale.abs()
}

pub fn mean(w: &[f64]) -> f64 {
    w.iter().sum::<f64>() / w.len() as f64
}

/// Mean and population standard deviation (`ta.stdev` with its default `biased = true`).
pub fn mean_stdev(w: &[f64]) -> (f64, f64) {
    let m = mean(w);
    // Rounding in the mean must not give a flat series a tiny non-zero deviation.
    if w.iter().all(|x| *x == w[0]) {
        return (w[0], 0.0);
    }
    let var = w.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / w.len() as f64;
    (m, var.sqrt())
}

/// Least squares over x = 0..n: (value at the oldest bar, slope per bar).
pub fn linreg(w: &[f64]) -> (f64, f64) {
    let n = w.len() as f64;
    let (mx, my) = ((n - 1.0) / 2.0, mean(w));
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (i, y) in w.iter().enumerate() {
        let dx = i as f64 - mx;
        sxy += dx * (y - my);
        sxx += dx * dx;
    }
    let slope = if sxx == 0.0 { 0.0 } else { sxy / sxx };
    (my - slope * mx, slope)
}

/// The value `n` bars ago.
#[derive(Debug, Clone)]
pub struct Lag(Window);

impl Lag {
    pub fn new(n: usize) -> Self {
        Self(Window::by_bar(n + 1))
    }

    pub fn step(&mut self, x: f64, new: bool) -> f64 {
        self.0.map(x, new, |w| w[0])
    }
}

/// Exponential smoothing seeded with the simple average of the first `length` values.
#[derive(Debug, Clone)]
pub struct Smooth {
    alpha: f64,
    value: Cell<f64>,
    seed: Window,
}

impl Smooth {
    /// `ta.ema`
    pub fn ema(length: usize) -> Self {
        Self::with(2.0 / (length as f64 + 1.0), length)
    }

    /// `ta.rma` (Wilder)
    pub fn rma(length: usize) -> Self {
        Self::with(1.0 / length as f64, length)
    }

    fn with(alpha: f64, length: usize) -> Self {
        Self {
            alpha,
            value: prev(),
            seed: Window::new(length),
        }
    }

    pub fn step(&mut self, x: f64, new: bool) -> f64 {
        let before = self.value.begin(new);
        let next = if before.is_nan() {
            self.seed.mean(x, new)
        } else if x.is_nan() {
            before
        } else {
            self.alpha * x + (1.0 - self.alpha) * before
        };
        self.value.set(next)
    }
}

/// `ta.vwma`
#[derive(Debug, Clone)]
pub struct Vwma {
    pv: Window,
    v: Window,
}

impl Vwma {
    pub fn new(length: usize) -> Self {
        Self {
            pv: Window::new(length),
            v: Window::new(length),
        }
    }

    pub fn step(&mut self, x: f64, volume: f64, new: bool) -> f64 {
        let v = if x.is_nan() { f64::NAN } else { volume };
        self.pv.mean(x * volume, new) / self.v.mean(v, new)
    }
}

/// Moving average chosen by the user.
#[derive(Debug, Clone)]
pub enum Ma {
    Sma(Window),
    Smooth(Smooth),
    Wma(Window),
    Vwma(Vwma),
}

impl Ma {
    pub const NAMES: &'static [&'static str] = &["SMA", "EMA", "RMA", "WMA", "VWMA"];

    pub fn new(name: &str, length: usize) -> Self {
        match name {
            "EMA" => Self::Smooth(Smooth::ema(length)),
            "RMA" => Self::Smooth(Smooth::rma(length)),
            "WMA" => Self::Wma(Window::new(length)),
            "VWMA" => Self::Vwma(Vwma::new(length)),
            _ => Self::Sma(Window::new(length)),
        }
    }

    pub fn step(&mut self, x: f64, volume: f64, new: bool) -> f64 {
        match self {
            Self::Sma(w) => w.mean(x, new),
            Self::Smooth(s) => s.step(x, new),
            Self::Wma(w) => w.weighted(x, new),
            Self::Vwma(w) => w.step(x, volume, new),
        }
    }
}

/// `ta.tr`. On the first bar: high - low (`handle_na = true`) or NaN.
#[derive(Debug, Clone)]
pub struct TrueRange {
    close: Cell<f64>,
    handle_na: bool,
}

impl TrueRange {
    pub fn new(handle_na: bool) -> Self {
        Self {
            close: prev(),
            handle_na,
        }
    }

    pub fn step(&mut self, b: &crate::Bar, new: bool) -> f64 {
        let c = self.close.swap(b.c, new);
        if c.is_nan() {
            return if self.handle_na { b.h - b.l } else { f64::NAN };
        }
        (b.h - b.l).max((b.h - c).abs()).max((b.l - c).abs())
    }
}

/// `ta.atr`
#[derive(Debug, Clone)]
pub struct Atr {
    tr: TrueRange,
    rma: Smooth,
}

impl Atr {
    pub fn new(length: usize) -> Self {
        Self {
            tr: TrueRange::new(true),
            rma: Smooth::rma(length),
        }
    }

    pub fn step(&mut self, b: &crate::Bar, new: bool) -> f64 {
        let tr = self.tr.step(b, new);
        self.rma.step(tr, new)
    }
}

/// `ta.rsi`
#[derive(Debug, Clone)]
pub struct Rsi {
    last: Cell<f64>,
    up: Smooth,
    down: Smooth,
}

impl Rsi {
    pub fn new(length: usize) -> Self {
        Self {
            last: prev(),
            up: Smooth::rma(length),
            down: Smooth::rma(length),
        }
    }

    pub fn step(&mut self, x: f64, new: bool) -> f64 {
        let d = x - self.last.swap(x, new);
        // f64::max would turn NaN into 0 and seed the averages one bar early.
        let (gain, loss) = if d.is_nan() {
            (d, d)
        } else {
            (d.max(0.0), (-d).max(0.0))
        };
        let up = self.up.step(gain, new);
        let down = self.down.step(loss, new);
        if up.is_nan() || down.is_nan() {
            f64::NAN
        } else if down == 0.0 {
            100.0
        } else if up == 0.0 {
            0.0
        } else {
            100.0 - 100.0 / (1.0 + up / down)
        }
    }
}

/// `ta.stoch`: where `x` sits in the high-low range of the last `length` bars, 0 to 100.
#[derive(Debug, Clone)]
pub struct Stoch {
    high: Window,
    low: Window,
}

impl Stoch {
    pub fn new(length: usize) -> Self {
        Self {
            high: Window::new(length),
            low: Window::new(length),
        }
    }

    pub fn step(&mut self, x: f64, high: f64, low: f64, new: bool) -> f64 {
        let h = self.high.highest(high, new);
        let l = self.low.lowest(low, new);
        if !above(h, l, h.abs().max(l.abs())) {
            f64::NAN
        } else {
            100.0 * (x - l) / (h - l)
        }
    }
}

/// Highest high and lowest low.
#[derive(Debug, Clone)]
pub struct Donchian {
    high: Window,
    low: Window,
}

impl Donchian {
    pub fn new(length: usize) -> Self {
        Self {
            high: Window::new(length),
            low: Window::new(length),
        }
    }

    /// (upper, lower)
    pub fn step(&mut self, b: &crate::Bar, new: bool) -> (f64, f64) {
        (self.high.highest(b.h, new), self.low.lowest(b.l, new))
    }

    pub fn mid(&mut self, b: &crate::Bar, new: bool) -> f64 {
        let (h, l) = self.step(b, new);
        (h + l) / 2.0
    }
}

/// Finds the bars that open a new calendar period (UTC, or from the given opening hour).
#[derive(Debug, Clone)]
pub struct Anchor {
    period: Period,
    open_hour: i64,
    state: Cell<Option<(i64, bool)>>,
}

impl Anchor {
    pub fn new(period: Period, open_hour: i64) -> Self {
        Self {
            period,
            open_hour,
            state: Cell::new(None),
        }
    }

    /// (this bar opens a period, the period is loaded from its start). The first loaded period
    /// usually began before the first bar, and a figure from part of a period would be wrong.
    pub fn step(&mut self, t: i64, new: bool) -> (bool, bool) {
        let t = shift_day_open(t, self.open_hour);
        let start = self.period.start(t);
        let before = self.state.begin(new);
        let whole = match before {
            Some((s, whole)) if s == start => whole,
            Some(_) => true,
            None => t == start,
        };
        self.state.set(Some((start, whole)));
        (before.is_none_or(|(s, _)| s != start), whole)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_survives_nan_revisions() {
        let mut w = Window::new(2);
        assert_eq!(w.step(1.0, true), None);
        assert_eq!(w.step(2.0, true), Some(&[1.0, 2.0][..]));
        assert_eq!(w.step(3.0, true), Some(&[2.0, 3.0][..]));
        assert_eq!(w.step(f64::NAN, false), Some(&[1.0, 2.0][..]));
        assert_eq!(w.step(4.0, false), Some(&[2.0, 4.0][..]));
        assert_eq!(w.step(f64::NAN, true), Some(&[2.0, 4.0][..]));
        assert_eq!(w.step(5.0, true), Some(&[4.0, 5.0][..]));
    }

    #[test]
    fn ema_example_from_the_help_centre() {
        let mut e = Smooth::ema(3);
        let got: Vec<f64> = [5.0, 6.0, 7.0, 8.0, 9.0].map(|x| e.step(x, true)).to_vec();
        assert!(got[0].is_nan() && got[1].is_nan());
        assert_eq!(&got[2..], [6.0, 7.0, 8.0]);
    }

    #[test]
    fn flat_series_has_no_deviation() {
        assert_eq!(mean_stdev(&[0.1; 7]), (0.1, 0.0));
        assert_eq!(
            mean_stdev(&[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]),
            (5.0, 2.0)
        );
    }
}
