//! Indicator descriptions, enough for the UI to build settings and plots without special cases.

use serde::Serialize;
use serde_json::{Map, Value};

use wickit_core::date::DAY;

use crate::{Error, Kernel, Market, Source, calendar::Days};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Pane {
    /// Drawn over the candles, on the price scale.
    Overlay,
    Separate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Group {
    Averages,
    Bands,
    Trend,
    Momentum,
    Volume,
    Volatility,
}

/// How to print a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// With the symbol's tick size.
    Price,
    /// Large numbers, shortened (12.3K).
    Volume,
    /// Two decimals.
    Number,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Plot {
    Line,
    /// Horizontal per period, with a break where the level changes.
    Step,
    Dots,
    Histogram,
    /// One straight line ending at the newest bar; take it from `segments`, not from the series.
    Segment,
    /// Not drawn. For the legend, alerts and calculations.
    Hidden,
}

/// How bars of a histogram choose between `color` and `color_down`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Coloring {
    Solid,
    /// `color_down` when the value is below the previous one.
    Change,
    /// By sign, and faded while the value moves towards zero.
    Sign,
    /// `color_down` when the candle closed below its open.
    Candle,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Output {
    pub id: &'static str,
    pub name: &'static str,
    pub plot: Plot,
    pub color: &'static str,
    pub color_down: &'static str,
    pub coloring: Coloring,
}

impl Output {
    pub const fn new(
        id: &'static str,
        name: &'static str,
        plot: Plot,
        color: &'static str,
    ) -> Self {
        Self {
            id,
            name,
            plot,
            color,
            color_down: color,
            coloring: Coloring::Solid,
        }
    }

    pub const fn colored(mut self, coloring: Coloring, down: &'static str) -> Self {
        self.coloring = coloring;
        self.color_down = down;
        self
    }
}

/// A horizontal reference line.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Level {
    pub value: f64,
    pub name: &'static str,
}

/// A shaded area between two outputs.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct Fill {
    pub a: &'static str,
    pub b: &'static str,
    /// Used where a >= b.
    pub color: &'static str,
    /// Used where a < b.
    pub color_down: &'static str,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Kind {
    Int {
        default: i64,
        min: i64,
        max: i64,
    },
    Float {
        default: f64,
        min: f64,
        max: f64,
        step: f64,
    },
    Bool {
        default: bool,
    },
    Source {
        default: Source,
    },
    Choice {
        default: &'static str,
        options: &'static [&'static str],
    },
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Param {
    pub id: &'static str,
    pub name: &'static str,
    #[serde(flatten)]
    pub kind: Kind,
}

/// Longest window. Keeps a mistyped length from eating the server's memory.
pub const MAX_LENGTH: i64 = 2000;

impl Param {
    pub const fn length(id: &'static str, name: &'static str, default: i64) -> Self {
        Self::int(id, name, default, 1, MAX_LENGTH)
    }

    pub const fn int(
        id: &'static str,
        name: &'static str,
        default: i64,
        min: i64,
        max: i64,
    ) -> Self {
        let kind = Kind::Int { default, min, max };
        Self { id, name, kind }
    }

    pub const fn float(
        id: &'static str,
        name: &'static str,
        default: f64,
        (min, max, step): (f64, f64, f64),
    ) -> Self {
        let kind = Kind::Float {
            default,
            min,
            max,
            step,
        };
        Self { id, name, kind }
    }

    pub const fn source(default: Source) -> Self {
        Self {
            id: "source",
            name: "Source",
            kind: Kind::Source { default },
        }
    }

    pub const fn choice(
        id: &'static str,
        name: &'static str,
        default: &'static str,
        options: &'static [&'static str],
    ) -> Self {
        let kind = Kind::Choice { default, options };
        Self { id, name, kind }
    }
}

/// A line of `Plot::Segment`, from `from` at `bars_back` bars before the newest to `to` at the newest.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Segment {
    pub output: &'static str,
    pub bars_back: usize,
    pub from: f64,
    pub to: f64,
}

/// Builds the lines from the newest outputs.
pub type SegmentsFn = fn(&Params, &[f64]) -> Vec<Segment>;

#[derive(Clone, Copy, Serialize)]
pub struct Meta {
    pub id: &'static str,
    pub name: &'static str,
    pub short: &'static str,
    pub group: Group,
    pub pane: Pane,
    pub format: Format,
    /// The value depends on volume, so label it when the feed's volume is partial.
    pub uses_volume: bool,
    /// The value accumulates from the first loaded bar, so its level depends on how much history is
    /// loaded; only its changes are comparable.
    pub cumulative: bool,
    pub params: &'static [Param],
    pub outputs: &'static [Output],
    pub levels: &'static [Level],
    pub fills: &'static [Fill],
    #[serde(skip)]
    pub build: fn(&Params) -> Box<dyn Kernel>,
    /// How many bars to shift each output when drawing (positive = into the future).
    #[serde(skip)]
    pub offsets: Option<fn(&Params) -> Vec<i32>>,
    #[serde(skip)]
    pub segments: Option<SegmentsFn>,
}

impl Meta {
    pub const BASE: Meta = Meta {
        id: "",
        name: "",
        short: "",
        group: Group::Momentum,
        pane: Pane::Separate,
        format: Format::Number,
        uses_volume: false,
        cumulative: false,
        params: &[],
        outputs: &[],
        levels: &[],
        fills: &[],
        build: |_| unreachable!("indicator without a kernel"),
        offsets: None,
        segments: None,
    };
}

/// Checked parameter values, in the order of `Meta::params`.
#[derive(Debug, Clone, PartialEq)]
pub struct Params {
    values: Vec<(&'static str, Setting)>,
    /// Bar length in seconds, for settings that follow the chart's timeframe.
    pub tf_secs: i64,
    pub market: Market,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Setting {
    Int(i64),
    Float(f64),
    Bool(bool),
    Source(Source),
    Choice(&'static str),
}

impl Params {
    /// `given` maps parameter ids to JSON values; anything left out takes its default.
    pub fn new(meta: &Meta, given: &Map<String, Value>, tf_secs: i64) -> Result<Self, Error> {
        if let Some(key) = given
            .keys()
            .find(|k| !meta.params.iter().any(|p| p.id == k.as_str()))
        {
            return Err(Error(format!("{} has no setting \"{key}\"", meta.name)));
        }
        if tf_secs <= 0 {
            return Err(Error("The bar length must be positive".into()));
        }
        let values = meta
            .params
            .iter()
            .map(|p| Ok((p.id, check(p, given.get(p.id))?)))
            .collect::<Result<_, Error>>()?;
        Ok(Self {
            values,
            tf_secs,
            market: Market::Always,
        })
    }

    /// Where trading days begin, for an indicator with the setting `open_hour`.
    pub fn days(&self) -> Days {
        // Daily and longer bars already carry their date.
        let intraday = self.tf_secs < DAY;
        Days {
            market: if intraday {
                self.market
            } else {
                Market::Always
            },
            open_hour: if intraday || self.market == Market::Always {
                self.int("open_hour")
            } else {
                0
            },
        }
    }

    fn get(&self, id: &str) -> Setting {
        let found = self.values.iter().find(|(k, _)| *k == id);
        found
            .unwrap_or_else(|| panic!("undeclared parameter {id}"))
            .1
    }

    pub fn int(&self, id: &str) -> i64 {
        match self.get(id) {
            Setting::Int(v) => v,
            _ => panic!("parameter {id} is not a whole number"),
        }
    }

    pub fn len(&self, id: &str) -> usize {
        self.int(id).max(1) as usize
    }

    pub fn float(&self, id: &str) -> f64 {
        match self.get(id) {
            Setting::Float(v) => v,
            _ => panic!("parameter {id} is not a number"),
        }
    }

    pub fn bool(&self, id: &str) -> bool {
        match self.get(id) {
            Setting::Bool(v) => v,
            _ => panic!("parameter {id} is not a switch"),
        }
    }

    pub fn source(&self) -> Source {
        match self.get("source") {
            Setting::Source(v) => v,
            _ => panic!("source is not a source"),
        }
    }

    pub fn choice(&self, id: &str) -> &'static str {
        match self.get(id) {
            Setting::Choice(v) => v,
            _ => panic!("parameter {id} is not a choice"),
        }
    }
}

fn check(p: &Param, v: Option<&Value>) -> Result<Setting, Error> {
    let bad = |want: String| Error(format!("{} must be {want}", p.name));
    Ok(match p.kind {
        Kind::Int { default, min, max } => {
            let n = match v {
                None => Some(default),
                // Browsers may send 20 as 20.0.
                Some(v) => v
                    .as_i64()
                    .or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)),
            };
            let n = n.filter(|n| (min..=max).contains(n));
            Setting::Int(n.ok_or_else(|| bad(format!("a whole number from {min} to {max}")))?)
        }
        Kind::Float {
            default, min, max, ..
        } => {
            let n = v.map_or(Some(default), Value::as_f64);
            let n = n.filter(|n| (min..=max).contains(n));
            Setting::Float(n.ok_or_else(|| bad(format!("a number from {min} to {max}")))?)
        }
        Kind::Bool { default } => {
            let b = v.map_or(Some(default), Value::as_bool);
            Setting::Bool(b.ok_or_else(|| bad("true or false".into()))?)
        }
        Kind::Source { default } => {
            let s = v.map_or(Some(default), |v| v.as_str().and_then(Source::parse));
            Setting::Source(s.ok_or_else(|| bad("a price such as close or hlc3".into()))?)
        }
        Kind::Choice { default, options } => {
            let s = match v {
                None => Some(default),
                Some(v) => options.iter().copied().find(|o| Some(*o) == v.as_str()),
            };
            Setting::Choice(s.ok_or_else(|| bad(format!("one of {}", options.join(", "))))?)
        }
    })
}
