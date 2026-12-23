use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Serialize};

/// A chart series. `tf` is the wire string (`15m`, `4h`, `1D`); this crate never interprets it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SeriesKey {
    pub symbol: String,
    pub tf: String,
}

impl SeriesKey {
    pub fn new(symbol: impl Into<String>, tf: impl Into<String>) -> Self {
        Self {
            symbol: symbol.into(),
            tf: tf.into(),
        }
    }
}

/// A bar as the engine needs it. `t` is the open time and `closes_at` the end of its bucket,
/// both unix seconds. `closed` means final: no more trades can change it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Candle {
    pub t: i64,
    pub closes_at: i64,
    pub o: f64,
    pub h: f64,
    pub l: f64,
    pub c: f64,
    pub v: f64,
    pub closed: bool,
}

impl Candle {
    pub(crate) fn is_sane(&self) -> bool {
        [self.o, self.h, self.l, self.c, self.v]
            .iter()
            .all(|x| x.is_finite())
            && self.l <= self.o.min(self.c)
            && self.h >= self.o.max(self.c)
            && self.closes_at > self.t
    }

    pub(crate) fn field(&self, field: PriceField) -> f64 {
        match field {
            PriceField::Open => self.o,
            PriceField::High => self.h,
            PriceField::Low => self.l,
            PriceField::Close => self.c,
            PriceField::Volume => self.v,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PriceField {
    Open,
    High,
    Low,
    #[default]
    Close,
    Volume,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ParamValue {
    Bool(bool),
    Number(f64),
    Text(String),
}

/// One output line of one indicator with exact settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IndicatorRef {
    pub id: String,
    #[serde(default)]
    pub params: BTreeMap<String, ParamValue>,
    pub output: String,
    /// What the chart calls it, such as `RSI 14`, for texts.
    #[serde(default)]
    pub label: String,
}

/// A line that was drawn on the symbol. It is looked up by id, so the alert follows the line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawingRef {
    pub id: String,
    #[serde(default)]
    pub label: String,
    /// The chart had a log scale, where a straight line grows by a fixed factor per bar.
    #[serde(default)]
    pub log: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Operand {
    Price {
        #[serde(default)]
        field: PriceField,
    },
    Level {
        value: f64,
    },
    Indicator(IndicatorRef),
    Drawing(DrawingRef),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    Any,
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Op {
    Above,
    Below,
    /// `left` is a signal, and the bar has it. `right` says nothing and is 0.
    Appears,
}

/// `left` crosses, or is strictly above / below, `right`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Condition {
    Cross {
        direction: Direction,
        left: Operand,
        right: Operand,
    },
    Compare {
        op: Op,
        left: Operand,
        right: Operand,
    },
}

impl Condition {
    /// The drawn lines it depends on.
    pub fn drawings(&self) -> impl Iterator<Item = &DrawingRef> {
        let (left, right) = self.operands();
        [left, right].into_iter().filter_map(|o| match o {
            Operand::Drawing(d) => Some(d),
            _ => None,
        })
    }

    pub fn operands(&self) -> (&Operand, &Operand) {
        match self {
            Self::Cross { left, right, .. } | Self::Compare { left, right, .. } => (left, right),
        }
    }

    pub fn operands_mut(&mut self) -> [&mut Operand; 2] {
        match self {
            Self::Cross { left, right, .. } | Self::Compare { left, right, .. } => [left, right],
        }
    }

    /// The indicators it depends on.
    pub fn indicators(&self) -> impl Iterator<Item = &IndicatorRef> {
        let (left, right) = self.operands();
        [left, right].into_iter().filter_map(|o| match o {
            Operand::Indicator(r) => Some(r),
            _ => None,
        })
    }

    /// The signal that it waits for.
    pub fn signal(&self) -> Option<&IndicatorRef> {
        match self {
            Self::Compare {
                op: Op::Appears,
                left: Operand::Indicator(r),
                ..
            } => Some(r),
            _ => None,
        }
    }
}

/// `BarClose` compares final bars like Pine's `ta.crossover` with "once per bar close".
/// `Intrabar` reacts as soon as the price gets there, even if the bar closes back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Check {
    BarClose,
    Intrabar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Repeat {
    Once,
    OncePerBar,
    Every { cooldown_secs: i64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Alert {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// The symbol as people write it, such as `BTC/USD`, for texts.
    #[serde(default)]
    pub ticker: String,
    /// The smallest price step of the symbol, for texts. The server fills it in.
    #[serde(default)]
    pub tick: Option<f64>,
    #[serde(flatten)]
    pub series: SeriesKey,
    pub condition: Condition,
    pub check: Check,
    pub repeat: Repeat,
    /// Unix seconds. Nothing that happens at or after this moment fires.
    #[serde(default)]
    pub expires_at: Option<i64>,
    /// Template, see [`crate::PLACEHOLDERS`]. Empty means a sentence built from the condition.
    #[serde(default)]
    pub message: String,
}

/// What an indicator has to say about one bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reading {
    Value(f64),
    /// Pine's `na`: warm-up, or no line on this bar. Counts as "condition not met".
    Na,
    /// The value exists but cannot be computed right now (history still loading). The bar is
    /// not consumed; the engine asks for it again.
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidAlert(pub &'static str);

impl fmt::Display for InvalidAlert {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for InvalidAlert {}

pub const MIN_COOLDOWN: i64 = 10;
const MAX_COOLDOWN: i64 = 30 * 86_400;

impl Alert {
    /// Rejects rules that could never work, with a sentence fit for the UI.
    pub fn validate(&self) -> Result<(), InvalidAlert> {
        let fail = |why| Err(InvalidAlert(why));
        if self.id.is_empty() || self.id.len() > 64 {
            return fail("The alert id must have 1 to 64 characters.");
        }
        if self.series.symbol.is_empty() || self.series.symbol.len() > 100 {
            return fail("Choose a symbol for this alert.");
        }
        if self.series.tf.is_empty() || self.series.tf.len() > 8 {
            return fail("Choose a timeframe for this alert.");
        }
        if self.name.chars().count() > 100 {
            return fail("The alert name can have at most 100 characters.");
        }
        if self.message.chars().count() > 1000 {
            return fail("The message can have at most 1000 characters.");
        }
        if let Repeat::Every { cooldown_secs } = self.repeat
            && !(MIN_COOLDOWN..=MAX_COOLDOWN).contains(&cooldown_secs)
        {
            return fail("The wait between alerts must be between 10 seconds and 30 days.");
        }
        if self.ticker.len() > 40 {
            return fail("The name of the symbol is too long.");
        }
        let (left, right) = self.condition.operands();
        let still = |o: &Operand| matches!(o, Operand::Level { .. } | Operand::Drawing(_));
        if still(left) && still(right) {
            return fail("Compare a price or an indicator, not two fixed levels.");
        }
        if left == right {
            return fail("Compare two different things.");
        }
        if let Condition::Compare {
            op: Op::Appears, ..
        } = self.condition
            && (self.condition.signal().is_none() || *right != Operand::Level { value: 0.0 })
        {
            return fail("Choose a signal of an indicator.");
        }
        for operand in [left, right] {
            match operand {
                Operand::Level { value } if !value.is_finite() => {
                    return fail("The level must be a number.");
                }
                Operand::Indicator(r) => {
                    let sane = |s: &str| !s.is_empty() && s.len() <= 64;
                    if !sane(&r.id) || !sane(&r.output) || r.label.len() > 100 {
                        return fail("Choose an indicator and one of its lines.");
                    }
                    if r.params.len() > 500 {
                        return fail("The indicator has too many settings.");
                    }
                    let bad = |(k, v): (&String, &ParamValue)| {
                        k.len() > 64
                            || match v {
                                ParamValue::Number(n) => !n.is_finite(),
                                ParamValue::Text(s) => s.len() > 2000,
                                ParamValue::Bool(_) => false,
                            }
                    };
                    if r.params.iter().any(bad) {
                        return fail("An indicator setting is not valid.");
                    }
                }
                Operand::Drawing(d)
                    if d.id.is_empty() || d.id.len() > 64 || d.label.len() > 100 =>
                {
                    return fail("Choose a line for this alert.");
                }
                _ => {}
            }
        }
        Ok(())
    }
}
