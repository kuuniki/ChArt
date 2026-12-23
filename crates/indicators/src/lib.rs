//! Wickit's indicators: one implementation for the browser (WASM) and the server (alerts).
//!
//! ```
//! use wickit_indicators::{Bar, Instance};
//! let settings = serde_json::json!({ "length": 3 });
//! let mut sma = Instance::new("sma", settings.as_object().unwrap(), 3600).unwrap();
//! let bar = |i: i64| Bar { t: i * 3600, o: 1.0, h: 9.0, l: 1.0, c: i as f64, v: 1.0 };
//! let history: Vec<Bar> = (0..5).map(bar).collect();
//! assert_eq!(sma.compute(&history)[0][4], 3.0);
//! // The forming bar can be replaced any number of times; a later bar closes it.
//! assert_eq!(sma.update(&Bar { c: 7.0, ..bar(4) }), Some(&[4.0][..]));
//! assert_eq!(sma.update(&bar(5)), Some(&[5.0][..]));
//! assert_eq!(sma.update(&bar(4)), None); // older than the last bar: recompute instead
//! ```

mod averages;
mod bands;
pub mod calendar;
mod meta;
mod momentum;
mod palette;
mod series;
mod structure;
pub mod ta;
mod trend;
mod volume;

use std::{fmt, sync::Arc};

pub use calendar::Market;

use serde_json::{Map, Value, json};

pub use meta::{
    Cell, Coloring, Credit, Dash, Extend, Fill, Form, Format, Group, Ink, Kind, Level, Look,
    MAX_LENGTH, Mark, Meta, Output, Pane, Param, Params, Place, Plot, Results, Segment, Setting,
    Shape, Sign, Stroke, Trade, Words, rgba,
};
pub use series::{Bar, Source};

/// A plain sentence that can be shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

/// The calculation of one indicator. `new` starts a bar, otherwise the current bar is replaced.
/// Must write every output on every call, and step all of its `ta` blocks on every call.
pub trait Kernel: Send {
    fn step(&mut self, bar: &Bar, new: bool, out: &mut [f64]);

    /// What `Plot::Shape` outputs draw as of the newest bar, oldest first.
    fn shapes(&self) -> Vec<Shape> {
        Vec::new()
    }

    /// Told before a run: how many bars come at once, and what time it is.
    fn expect(&mut self, _bars: usize, _now: i64) {}

    /// The outputs of the bar before the newest one, if they changed when it was over.
    fn closed(&self) -> Option<&[f64]> {
        None
    }

    fn offsets(&self) -> Option<Vec<i32>> {
        None
    }

    fn looks(&self) -> Vec<Look> {
        Vec::new()
    }

    /// Why it stopped, in a sentence for the user.
    fn error(&self) -> Option<&str> {
        None
    }

    /// What it could not do as asked.
    fn notes(&self) -> Vec<String> {
        Vec::new()
    }

    /// Net profit as a part of the money it began with, and how many trades that took. Only strategies
    /// have it.
    fn score(&self) -> Option<(f64, usize)> {
        None
    }

    fn results(&self) -> Option<Results> {
        None
    }

    /// Texts for alerts that belong to the newest bar.
    fn said(&self) -> &[String] {
        &[]
    }
}

impl<F: FnMut(&Bar, bool, &mut [f64]) + Send> Kernel for F {
    fn step(&mut self, bar: &Bar, new: bool, out: &mut [f64]) {
        self(bar, new, out);
    }
}

/// Lets a closure be returned as a kernel without naming its argument types.
fn kernel(f: impl FnMut(&Bar, bool, &mut [f64]) + Send + 'static) -> Box<dyn Kernel> {
    Box::new(f)
}

/// All indicators, in menu order.
pub fn all() -> impl Iterator<Item = &'static Meta> {
    [
        averages::ALL,
        bands::ALL,
        trend::ALL,
        structure::ALL,
        momentum::ALL,
        volume::ALL,
    ]
    .into_iter()
    .flatten()
}

pub fn find(id: &str) -> Option<&'static Meta> {
    all().find(|m| m.id == id)
}

/// `{sources: [...], indicators: [Meta, ...]}`
pub fn registry() -> Value {
    json!({ "sources": Source::ALL, "indicators": all().collect::<Vec<_>>() })
}

/// Makes the kernel of an indicator from its settings.
pub type Build = Arc<dyn Fn(&Params) -> Box<dyn Kernel> + Send + Sync>;

/// One indicator on one series. Holds only its rolling state, not the series.
pub struct Instance {
    meta: &'static Meta,
    params: Params,
    build: Build,
    kernel: Box<dyn Kernel>,
    now: i64,
    /// Time of the newest bar, and of the newest one the kernel has seen.
    last_t: Option<i64>,
    seen_t: Option<i64>,
    out: Vec<f64>,
}

impl Instance {
    pub fn new(id: &str, settings: &Map<String, Value>, tf_secs: i64) -> Result<Self, Error> {
        let meta = find(id).ok_or_else(|| Error(format!("There is no indicator \"{id}\"")))?;
        let params = Params::new(meta, settings, tf_secs)?;
        Ok(Self::with(meta, params))
    }

    /// For bars that follow the trading days of a certain market.
    pub fn on_market(
        id: &str,
        settings: &Map<String, Value>,
        tf_secs: i64,
        market: Market,
    ) -> Result<Self, Error> {
        let made = Self::new(id, settings, tf_secs)?;
        let mut params = made.params;
        params.market = market;
        Ok(Self::with(made.meta, params))
    }

    fn with(meta: &'static Meta, params: Params) -> Self {
        Self::made(meta, params, Arc::new(meta.build))
    }

    /// For an indicator that is not in the registry.
    pub fn made(meta: &'static Meta, params: Params, build: Build) -> Self {
        Self {
            kernel: build(&params),
            build,
            now: i64::MAX,
            out: vec![f64::NAN; meta.outputs.len()],
            last_t: None,
            seen_t: None,
            meta,
            params,
        }
    }

    pub fn meta(&self) -> &'static Meta {
        self.meta
    }

    /// Outputs of the newest bar, in the order of `Meta::outputs`. NaN means no value.
    pub fn last(&self) -> &[f64] {
        &self.out
    }

    /// The time, for indicators that treat a bar differently once it is over. Without it every bar
    /// counts as over.
    pub fn set_now(&mut self, now: i64) {
        self.now = now;
        self.kernel.expect(0, now);
    }

    /// Forgets everything and runs over `bars` (ascending). One column per output.
    pub fn compute(&mut self, bars: &[Bar]) -> Vec<Vec<f64>> {
        self.begin(bars);
        let mut cols = vec![Vec::with_capacity(bars.len()); self.out.len()];
        for b in bars {
            for (col, x) in cols.iter_mut().zip(self.step(b)) {
                col.push(*x);
            }
        }
        cols
    }

    /// Forgets everything. The caller gives each of these bars to `update` next, oldest first.
    pub fn begin(&mut self, bars: &[Bar]) {
        self.reset();
        let whole = bars.iter().filter(|b| b.is_whole()).count();
        self.kernel.expect(whole, self.now);
    }

    /// Replaces the newest bar when `bar.t` equals its time, or starts a new bar when it is later.
    /// None when it is older: the caller must `compute` again.
    pub fn update(&mut self, bar: &Bar) -> Option<&[f64]> {
        match self.last_t {
            Some(t) if bar.t < t => None,
            _ => Some(self.step(bar)),
        }
    }

    pub fn reset(&mut self) {
        self.kernel = (self.build)(&self.params);
        self.last_t = None;
        self.seen_t = None;
        self.out.fill(f64::NAN);
    }

    fn step(&mut self, bar: &Bar) -> &[f64] {
        let started = self.last_t.replace(bar.t) == Some(bar.t);
        // One missing price would poison every running total after it. Such a bar has no value, and the
        // next one carries on from the last good bar.
        if !bar.is_whole() {
            if !started {
                self.out.fill(f64::NAN);
            }
            return &self.out;
        }
        let new = self.seen_t.replace(bar.t) != Some(bar.t);
        let bar = Bar {
            v: if bar.v.is_finite() { bar.v } else { 0.0 },
            ..*bar
        };
        self.kernel.step(&bar, new, &mut self.out);
        for x in &mut self.out {
            // Division by zero has no value in Pine either. One NaN pattern keeps WASM and native equal.
            if !x.is_finite() {
                *x = f64::NAN;
            }
        }
        &self.out
    }

    /// Bars to shift each output by when drawing (positive = into the future).
    pub fn offsets(&self) -> Vec<i32> {
        match self.meta.offsets {
            Some(f) => f(&self.params),
            None => self
                .kernel
                .offsets()
                .unwrap_or_else(|| vec![0; self.out.len()]),
        }
    }

    pub fn shapes(&self) -> Vec<Shape> {
        self.kernel.shapes()
    }

    /// See the methods of `Kernel` with the same names.
    pub fn closed(&self) -> Option<&[f64]> {
        self.kernel.closed()
    }

    pub fn looks(&self) -> Vec<Look> {
        self.kernel.looks()
    }

    pub fn error(&self) -> Option<&str> {
        self.kernel.error()
    }

    pub fn notes(&self) -> Vec<String> {
        self.kernel.notes()
    }

    pub fn score(&self) -> Option<(f64, usize)> {
        self.kernel.score()
    }

    pub fn results(&self) -> Option<Results> {
        self.kernel.results()
    }

    pub fn said(&self) -> &[String] {
        self.kernel.said()
    }

    /// Bars that must come before the first one that counts. Averages look back for ever, so they
    /// need a run-up of several lengths.
    pub fn run_up(&self) -> usize {
        self.params.run_up()
    }

    /// Straight lines ending at the newest bar, for outputs with `Plot::Segment`.
    pub fn segments(&self) -> Vec<Segment> {
        match self.meta.segments {
            Some(f) if self.out.iter().all(|x| x.is_finite()) => f(&self.params, &self.out),
            _ => Vec::new(),
        }
    }
}
