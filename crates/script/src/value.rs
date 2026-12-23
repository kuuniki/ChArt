//! What a script computes with.

use std::sync::Arc;

/// `Void` is an argument that was not given; everywhere else it reads as `Na`.
#[derive(Debug, Clone, Default)]
pub enum V {
    #[default]
    Void,
    Na,
    Bool(bool),
    Int(i64),
    Num(f64),
    /// 0xRRGGBBAA
    Color(u32),
    Text(Arc<String>),
    /// A list, record or drawing in the heap.
    Ref(u32),
    Tuple(Arc<Vec<V>>),
    /// A member of an `enum`: which one, and which member.
    Item(u16, u16),
}

impl V {
    pub fn num(x: f64) -> Self {
        if x.is_nan() { Self::Na } else { Self::Num(x) }
    }

    pub fn text(s: impl Into<String>) -> Self {
        Self::Text(Arc::new(s.into()))
    }

    pub fn is_na(&self) -> bool {
        match self {
            Self::Void | Self::Na => true,
            Self::Num(x) => x.is_nan(),
            _ => false,
        }
    }

    pub const fn given(&self) -> bool {
        !matches!(self, Self::Void)
    }

    /// NaN when it is not a number.
    pub const fn f(&self) -> f64 {
        match self {
            Self::Num(x) => *x,
            Self::Int(n) => *n as f64,
            Self::Bool(b) => *b as u8 as f64,
            _ => f64::NAN,
        }
    }

    pub fn f_or(&self, other: f64) -> f64 {
        let x = self.f();
        if x.is_nan() { other } else { x }
    }

    /// Cut to a whole number, as `int()` does.
    pub fn i(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            Self::Num(x) if x.is_finite() => Some(*x as i64),
            Self::Bool(b) => Some(i64::from(*b)),
            _ => None,
        }
    }

    pub fn i_or(&self, other: i64) -> i64 {
        self.i().unwrap_or(other)
    }

    /// `na` and zero are false.
    pub fn yes(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Int(n) => *n != 0,
            Self::Num(x) => *x != 0.0 && !x.is_nan(),
            Self::Void | Self::Na => false,
            _ => true,
        }
    }

    /// A plain `true`, for settings that are a name or a switch.
    pub const fn yes_flag(&self) -> bool {
        matches!(self, Self::Bool(true))
    }

    pub fn yes_or(&self, other: bool) -> bool {
        if self.is_na() { other } else { self.yes() }
    }

    pub fn str(&self) -> &str {
        match self {
            Self::Text(s) => s,
            _ => "",
        }
    }

    /// As one number in an output column.
    pub fn packed(&self) -> f64 {
        match self {
            // Fully see-through is the same as nothing.
            Self::Color(c) if c & 0xff != 0 => f64::from(*c),
            _ => f64::NAN,
        }
    }
}

impl From<bool> for V {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}

impl From<f64> for V {
    fn from(x: f64) -> Self {
        Self::num(x)
    }
}

impl From<i64> for V {
    fn from(n: i64) -> Self {
        Self::Int(n)
    }
}

impl From<Option<i64>> for V {
    fn from(n: Option<i64>) -> Self {
        n.map_or(Self::Na, Self::Int)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    /// Two whole constants before version 6.
    Cut,
    Rem,
    Less,
    More,
    AtMost,
    AtLeast,
    Same,
    Differ,
}

impl Op {
    pub fn parse(sign: &str) -> Option<Self> {
        Some(match sign {
            "+" => Self::Add,
            "-" => Self::Sub,
            "*" => Self::Mul,
            "/" => Self::Div,
            "%" => Self::Rem,
            "<" => Self::Less,
            ">" => Self::More,
            "<=" => Self::AtMost,
            ">=" => Self::AtLeast,
            "==" => Self::Same,
            "!=" => Self::Differ,
            _ => return None,
        })
    }

    pub const fn compares(self) -> bool {
        matches!(
            self,
            Self::Less | Self::More | Self::AtMost | Self::AtLeast | Self::Same | Self::Differ
        )
    }
}

/// Numbers are compared as if rounded to nine decimals, or 0.1 + 0.2 would not equal 0.3.
fn order(a: f64, b: f64) -> std::cmp::Ordering {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let gap = a - b;
    if gap.abs() < 1e-9 && (a * 1e9).round() == (b * 1e9).round() {
        Equal
    } else if gap > 0.0 {
        Greater
    } else {
        Less
    }
}

fn compare(op: Op, a: f64, b: f64) -> bool {
    if a.is_nan() || b.is_nan() {
        return false;
    }
    let found = order(a, b);
    match op {
        Op::Less => found.is_lt(),
        Op::More => found.is_gt(),
        Op::AtMost => found.is_le(),
        Op::AtLeast => found.is_ge(),
        Op::Same => found.is_eq(),
        _ => found.is_ne(),
    }
}

/// TradingView does not make longer texts either.
const LONGEST: usize = 40_960;

pub fn binary(op: Op, a: &V, b: &V) -> V {
    match (a, b) {
        (V::Num(x), V::Num(y)) => floats(op, *x, *y),
        (V::Int(x), V::Int(y)) => whole(op, *x, *y),
        (V::Num(x), V::Int(y)) => floats(op, *x, *y as f64),
        (V::Int(x), V::Num(y)) => floats(op, *x as f64, *y),
        (V::Text(x), V::Text(y)) => match op {
            Op::Add if x.len() + y.len() <= LONGEST => V::text(format!("{x}{y}")),
            Op::Same => V::Bool(x == y),
            Op::Differ => V::Bool(x != y),
            _ => V::Na,
        },
        // A missing text joins as "NaN", which is what TradingView shows too.
        (V::Text(x), y) if op == Op::Add && y.is_na() => V::text(format!("{x}NaN")),
        (x, V::Text(y)) if op == Op::Add && x.is_na() => V::text(format!("NaN{y}")),
        (V::Bool(_), _) | (_, V::Bool(_)) => match (op, a, b) {
            (Op::Same, V::Bool(x), V::Bool(y)) => V::Bool(x == y),
            (Op::Differ, V::Bool(x), V::Bool(y)) => V::Bool(x != y),
            _ if a.is_na() || b.is_na() => nothing(op),
            _ => floats(op, a.f(), b.f()),
        },
        _ if a.is_na() || b.is_na() => nothing(op),
        _ => {
            let same = match (a, b) {
                (V::Color(x), V::Color(y)) | (V::Ref(x), V::Ref(y)) => x == y,
                (V::Item(x, i), V::Item(y, j)) => x == y && i == j,
                _ => false,
            };
            match op {
                Op::Same => V::Bool(same),
                Op::Differ => V::Bool(!same),
                _ => V::Na,
            }
        }
    }
}

const fn nothing(op: Op) -> V {
    if op.compares() { V::Bool(false) } else { V::Na }
}

fn floats(op: Op, x: f64, y: f64) -> V {
    let made = match op {
        Op::Add => x + y,
        Op::Sub => x - y,
        Op::Mul => x * y,
        Op::Div => x / y,
        Op::Cut => (x / y).trunc(),
        Op::Rem => x % y,
        _ => return V::Bool(compare(op, x, y)),
    };
    // Dividing by zero has no result.
    if made.is_finite() {
        V::Num(made)
    } else {
        V::Na
    }
}

fn whole(op: Op, x: i64, y: i64) -> V {
    match op {
        Op::Add => V::Int(x.wrapping_add(y)),
        Op::Sub => V::Int(x.wrapping_sub(y)),
        Op::Mul => V::Int(x.wrapping_mul(y)),
        Op::Cut | Op::Rem if y == 0 => V::Na,
        Op::Cut => V::Int(x.wrapping_div(y)),
        Op::Rem => V::Int(x.wrapping_rem(y)),
        Op::Div => floats(Op::Div, x as f64, y as f64),
        Op::Less => V::Bool(x < y),
        Op::More => V::Bool(x > y),
        Op::AtMost => V::Bool(x <= y),
        Op::AtLeast => V::Bool(x >= y),
        Op::Same => V::Bool(x == y),
        Op::Differ => V::Bool(x != y),
    }
}

pub fn negative(v: &V) -> V {
    match v {
        V::Int(n) => V::Int(n.wrapping_neg()),
        V::Num(x) => V::Num(-x),
        _ => V::Na,
    }
}

/// Whether two values are the same thing, `na` included. For searching in lists.
pub fn equal(a: &V, b: &V) -> bool {
    (a.is_na() && b.is_na()) || matches!(binary(Op::Same, a, b), V::Bool(true))
}

/// Order for sorting; `na` comes last.
pub fn rank(a: &V, b: &V) -> std::cmp::Ordering {
    match (a, b) {
        (V::Text(x), V::Text(y)) => x.cmp(y),
        _ => match (a.is_na(), b.is_na()) {
            (true, true) => std::cmp::Ordering::Equal,
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            _ => a.f().total_cmp(&b.f()),
        },
    }
}

/// A color with transparency 0 (solid) to 100 (invisible).
pub fn with_transparency(color: u32, transparency: f64) -> u32 {
    let alpha = (255.0 * (100.0 - transparency.clamp(0.0, 100.0)) / 100.0).round();
    color & 0xffff_ff00 | alpha as u32
}

pub fn transparency(color: u32) -> f64 {
    (100.0 - f64::from(color & 0xff) * 100.0 / 255.0).round()
}

/// As CSS writes it.
pub fn hex(color: u32) -> String {
    if color & 0xff == 0xff {
        format!("#{:06x}", color >> 8)
    } else {
        format!("#{color:08x}")
    }
}
