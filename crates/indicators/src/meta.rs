//! Indicator descriptions, enough for the UI to build settings and plots without special cases.

use serde::Serialize;
use serde_json::{Map, Value};

use wickit_core::{Timeframe, date::DAY};

use crate::{Error, Kernel, Market, Source, calendar::Days};

/// What came of the orders of a strategy, all in its own currency.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Results {
    pub capital: f64,
    /// Profit of what is closed, after fees.
    pub net: f64,
    pub gains: f64,
    pub losses: f64,
    pub won: i64,
    pub lost: i64,
    pub fees: f64,
    /// The deepest fall from a peak of the account, and that as a part of the peak.
    pub drawdown: f64,
    pub drawdown_part: f64,
    /// What buying on the first bar and holding would have made, as a part of its price.
    pub hold: f64,
    /// Bars it ran over, and when the first of them began.
    pub bars: usize,
    pub from: i64,
    /// Closed, oldest first.
    pub trades: Vec<Trade>,
    pub open: Vec<Trade>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Trade {
    pub long: bool,
    pub qty: f64,
    pub entry: f64,
    pub start: i64,
    /// For an open trade, the newest price and bar.
    pub exit: f64,
    pub end: i64,
    pub profit: f64,
    /// Profit as a part of what was paid.
    pub part: f64,
    pub name: String,
    pub exit_name: String,
}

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
    /// Scripts that were brought in from TradingView.
    Script,
    Averages,
    Bands,
    Trend,
    /// Where price turned, broke out or left a gap.
    Structure,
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
    /// A sign at every bar that has a value, see `Output::mark`. Alerts call it a signal.
    Mark,
    /// Colours the candles: above zero, below zero, or not at all.
    Candles,
    /// The same for the ground behind them.
    Background,
    /// Boxes, lines and words that come and go; take them from `Kernel::shapes`.
    Shape,
    /// Not drawn. For the legend, alerts and calculations.
    Hidden,
    /// A line that stops where values are missing.
    Breaks,
    Area,
    /// Like dots, but small crosses.
    Crosses,
    /// A histogram without gaps between the bars.
    Columns,
    /// A line across the whole chart at the newest value.
    Level,
    /// Candles of its own; this output is the close, see `Output::candle`.
    Ohlc,
    /// Not drawn. Alerts can wait for it.
    Alert,
    /// Colors for another output. Nobody else needs to know about it.
    Tint,
}

/// What stands at a bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Sign {
    /// A small triangle that points up or down.
    Up,
    Down,
    Dot,
    Cross,
    Diamond,
    /// A word in a box, such as "Buy". Without room for words it is a triangle.
    Label,
    ArrowUp,
    ArrowDown,
    Square,
    Flag,
    /// The plus is `Cross`, this is the other one.
    X,
    /// The first line of the text is the sign itself.
    Char,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Above,
    Below,
    /// At the output's value.
    Value,
    /// At the edges of the pane.
    Top,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Mark {
    pub sign: Sign,
    pub place: Place,
    pub text: &'static str,
    /// 1 to 5; 0 follows the space between the bars.
    pub size: u8,
    /// Of the text, when it is not that of the output.
    pub ink: Option<&'static str>,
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
    /// The value is the color itself, as 0xRRGGBBAA.
    Packed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Dash {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Output {
    pub id: &'static str,
    pub name: &'static str,
    pub plot: Plot,
    pub color: &'static str,
    pub color_down: &'static str,
    pub coloring: Coloring,
    /// Only for `Plot::Mark`.
    pub mark: Option<Mark>,
    /// `color_down` where the output with this id is below zero.
    pub by: Option<&'static str>,
    /// The output with a packed color for every bar, instead of `color`.
    pub tint: Option<&'static str>,
    /// Not shown until it is switched on. Alerts can use it all the same.
    pub off: bool,
    /// Of lines, in pixels; 0 leaves it to the page.
    pub width: u8,
    pub dash: Dash,
    /// Where a histogram or an area stands on.
    pub base: f64,
    /// Belongs over the candles although the indicator has a pane of its own.
    pub main: bool,
    /// The outputs with open, high and low, for `Plot::Ohlc`.
    pub candle: Option<[&'static str; 3]>,
    /// What an alert says.
    pub message: &'static str,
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
            mark: None,
            by: None,
            tint: None,
            off: false,
            width: 0,
            dash: Dash::Solid,
            base: 0.0,
            main: false,
            candle: None,
            message: "",
        }
    }

    /// A signal: a sign above or below the bar where it happens.
    pub const fn signal(
        id: &'static str,
        name: &'static str,
        color: &'static str,
        sign: Sign,
        place: Place,
    ) -> Self {
        let text = name;
        let mark = Some(Mark {
            sign,
            place,
            text,
            size: 0,
            ink: None,
        });
        Self {
            mark,
            ..Self::new(id, name, Plot::Mark, color)
        }
    }

    /// Two colours, chosen by whether the output `by` is above or below zero.
    pub const fn by(mut self, by: &'static str, down: &'static str) -> Self {
        self.by = Some(by);
        self.color_down = down;
        self
    }

    pub const fn off(mut self) -> Self {
        self.off = true;
        self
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
    /// The output with a packed color for every bar.
    pub tint: Option<&'static str>,
    /// Outputs for a color that changes with the price: upper price, lower price, and their colors.
    pub gradient: Option<[&'static str; 4]>,
}

impl Fill {
    pub const fn new(
        a: &'static str,
        b: &'static str,
        color: &'static str,
        down: &'static str,
    ) -> Self {
        Self {
            a,
            b,
            color,
            color_down: down,
            tint: None,
            gradient: None,
        }
    }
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
    /// `#rrggbb` or `#rrggbbaa`
    Color {
        default: &'static str,
    },
    Text {
        default: &'static str,
        /// With line breaks.
        long: bool,
    },
    /// In TradingView's spelling: "60", "1D". Empty means that of the chart.
    Span {
        default: &'static str,
    },
    /// A moment, in milliseconds.
    Time {
        default: i64,
    },
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Param {
    pub id: &'static str,
    pub name: &'static str,
    #[serde(flatten)]
    pub kind: Kind,
    /// A heading over this setting and those that follow with the same one.
    #[serde(skip_serializing_if = "str::is_empty")]
    pub group: &'static str,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub tip: &'static str,
}

/// Longest window. Keeps a mistyped length from eating the server's memory.
pub const MAX_LENGTH: i64 = 2000;

impl Param {
    pub const fn new(id: &'static str, name: &'static str, kind: Kind) -> Self {
        Self {
            id,
            name,
            kind,
            group: "",
            tip: "",
        }
    }

    pub const fn switch(id: &'static str, name: &'static str, default: bool) -> Self {
        Self::new(id, name, Kind::Bool { default })
    }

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
        Self::new(id, name, kind)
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
        Self::new(id, name, kind)
    }

    pub const fn source(default: Source) -> Self {
        Self::new("source", "Source", Kind::Source { default })
    }

    pub const fn choice(
        id: &'static str,
        name: &'static str,
        default: &'static str,
        options: &'static [&'static str],
    ) -> Self {
        let kind = Kind::Choice { default, options };
        Self::new(id, name, kind)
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

/// Something with a place of its own on the chart. `x` counts bars from the first one that was
/// computed; it may lie between two bars or in the future.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Shape {
    /// Its color where none is given, and the switch that hides it.
    pub output: &'static str,
    /// Belongs over the candles although the indicator has a pane of its own.
    pub main: bool,
    #[serde(flatten)]
    pub form: Form,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "form", rename_all = "lowercase")]
pub enum Form {
    Line {
        /// x, y, x, y
        at: [f64; 4],
        stroke: Stroke,
        extend: Extend,
        /// Arrow heads at the first and the second end.
        heads: [bool; 2],
        words: Option<Words>,
    },
    Box {
        /// left, top, right, bottom
        at: [f64; 4],
        stroke: Option<Stroke>,
        fill: Option<Ink>,
        extend: Extend,
        words: Option<Words>,
    },
    Label {
        x: f64,
        /// Only read for `Place::Value`.
        y: f64,
        place: Place,
        /// TradingView's name for the look: `label_up`, `circle`, `none`.
        style: String,
        ink: Option<Ink>,
        words: Words,
        tip: String,
    },
    /// The area between two lines, each as x, y, x, y.
    Between {
        a: [f64; 4],
        b: [f64; 4],
        extend: Extend,
        ink: Ink,
    },
    Path {
        points: Vec<[f64; 2]>,
        stroke: Option<Stroke>,
        fill: Option<Ink>,
        curved: bool,
        closed: bool,
    },
    Table {
        /// `top_right`
        place: String,
        fill: Option<Ink>,
        frame: Option<Stroke>,
        lines: Option<Stroke>,
        /// Row by row.
        rows: Vec<Vec<Cell>>,
    },
}

/// 0xRRGGBBAA, or that of the output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Ink {
    #[default]
    Own,
    Rgba(u32),
}

impl Serialize for Ink {
    /// `true` for the output's own color, because `null` already says that there is none.
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Own => s.serialize_bool(true),
            Self::Rgba(c) => s.serialize_u32(*c),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
pub struct Stroke {
    pub ink: Ink,
    pub width: f64,
    pub dash: Dash,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Extend {
    #[default]
    None,
    Left,
    Right,
    Both,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Words {
    pub text: String,
    pub ink: Ink,
    /// In pixels; 0 finds one that fits.
    pub size: f64,
    /// -1 left or top, 0 middle, 1 right or bottom
    pub across: i8,
    pub down: i8,
    /// New lines wherever the box ends.
    pub wrap: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Cell {
    pub words: Words,
    pub fill: Option<Ink>,
    /// How many columns and rows it takes. 0 when another cell lies over it.
    pub span: [u16; 2],
    /// Least size, in percent of the pane.
    pub width: f64,
    pub height: f64,
    pub tip: String,
}

/// Something about an output that is only known after running: `width`, `color`, `text`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Look {
    pub output: &'static str,
    pub what: &'static str,
    pub value: Value,
}

/// Who wrote a script, as its licence asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Credit {
    pub author: &'static str,
    pub link: &'static str,
    pub licence: &'static str,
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
    /// It says how much and not which way, so its pane stays the right way up on a flipped chart.
    pub upright: bool,
    pub params: &'static [Param],
    pub outputs: &'static [Output],
    pub levels: &'static [Level],
    pub fills: &'static [Fill],
    pub credit: Option<Credit>,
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
        upright: false,
        params: &[],
        outputs: &[],
        levels: &[],
        fills: &[],
        credit: None,
        build: |_| unreachable!("indicator without a kernel"),
        offsets: None,
        segments: None,
    };
}

/// Checked parameter values, in the order of `Meta::params`.
#[derive(Debug, Clone)]
pub struct Params {
    params: &'static [Param],
    values: Vec<(&'static str, Setting)>,
    /// Bar length in seconds, for settings that follow the chart's timeframe.
    pub tf_secs: i64,
    pub market: Market,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Setting {
    Int(i64),
    Float(f64),
    Bool(bool),
    Source(Source),
    Choice(&'static str),
    Color(u32),
    Text(String),
}

impl Params {
    /// `given` maps parameter ids to JSON values; anything left out takes its default.
    pub fn new(
        meta: &'static Meta,
        given: &Map<String, Value>,
        tf_secs: i64,
    ) -> Result<Self, Error> {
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
            params: meta.params,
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

    /// See `Instance::run_up`. The page has the same rule in `barsNeeded`.
    pub(crate) fn run_up(&self) -> usize {
        let mut most = 0;
        let mut ratio = 1;
        for (id, value) in &self.values {
            match value {
                Setting::Int(n) if *id != "open_hour" => most = most.max(*n),
                Setting::Choice(_) if *id == "timeframe" => {
                    ratio = (self.timeframe().secs() / self.tf_secs).max(1);
                }
                _ => {}
            }
        }
        usize::try_from(4 * most.max(0) * ratio).unwrap_or(0)
    }

    /// All of them, in the order of `Meta::params`.
    pub fn settings(&self) -> impl Iterator<Item = &Setting> {
        self.values.iter().map(|(_, v)| v)
    }

    fn get(&self, id: &str) -> &Setting {
        let found = self.values.iter().find(|(k, _)| *k == id);
        &found
            .unwrap_or_else(|| panic!("undeclared parameter {id}"))
            .1
    }

    pub fn int(&self, id: &str) -> i64 {
        match self.get(id) {
            Setting::Int(v) => *v,
            _ => panic!("parameter {id} is not a whole number"),
        }
    }

    pub fn len(&self, id: &str) -> usize {
        self.int(id).max(1) as usize
    }

    pub fn float(&self, id: &str) -> f64 {
        match self.get(id) {
            Setting::Float(v) => *v,
            _ => panic!("parameter {id} is not a number"),
        }
    }

    pub fn bool(&self, id: &str) -> bool {
        match self.get(id) {
            Setting::Bool(v) => *v,
            _ => panic!("parameter {id} is not a switch"),
        }
    }

    /// The setting `timeframe`: a longer timeframe that the chart's own bars are folded into.
    pub fn timeframe(&self) -> Timeframe {
        self.choice("timeframe")
            .parse()
            .expect("the options are timeframes")
    }

    pub fn source(&self) -> Source {
        match self.get("source") {
            Setting::Source(v) => *v,
            _ => panic!("source is not a source"),
        }
    }

    /// Which of the options is chosen, counted from zero.
    pub fn index(&self, id: &str) -> usize {
        let chosen = self.choice(id);
        let param = self.params.iter().find(|p| p.id == id);
        match param.map(|p| p.kind) {
            Some(Kind::Choice { options, .. }) => {
                options.iter().position(|o| *o == chosen).unwrap_or(0)
            }
            _ => 0,
        }
    }

    pub fn choice(&self, id: &str) -> &'static str {
        match self.get(id) {
            Setting::Choice(v) => v,
            _ => panic!("parameter {id} is not a choice"),
        }
    }
}

/// `#rrggbb` or `#rrggbbaa` as 0xRRGGBBAA.
pub fn rgba(s: &str) -> Option<u32> {
    let hex = s.strip_prefix('#')?;
    if !hex.is_ascii() {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    match hex.len() {
        6 => Some(n << 8 | 0xff),
        8 => Some(n),
        _ => None,
    }
}

/// Longest text a setting may hold.
const LONGEST_TEXT: usize = 4000;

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
        Kind::Color { default } => {
            let c = v.map_or(Some(default), Value::as_str).and_then(rgba);
            Setting::Color(c.ok_or_else(|| bad("a color such as #2962ff".into()))?)
        }
        Kind::Text { default, .. } | Kind::Span { default } => {
            let s = v
                .map_or(Some(default), Value::as_str)
                .filter(|s| s.len() <= LONGEST_TEXT.max(default.len()));
            Setting::Text(s.ok_or_else(|| bad("a text".into()))?.into())
        }
        Kind::Time { default } => {
            let t = v.map_or(Some(default), |v| {
                v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))
            });
            Setting::Int(t.ok_or_else(|| bad("a date".into()))?)
        }
    })
}
