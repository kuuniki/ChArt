//! What the compiler knows about a value before the script runs. It guides the choice between
//! functions with the same name; where it knows nothing, the machine finds out while running.

use crate::heap::{BOX, BUILT_IN, FILL, FIRST_OWN, LABEL, LINE, POINT, POLY, TABLE};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ty {
    Any,
    /// `na` without a type.
    Na,
    Void,
    Bool,
    Int,
    Float,
    Str,
    Color,
    /// A drawing or a type of the script.
    Rec(u32),
    Enum(u16),
    List(Box<Ty>),
    Dict(Box<Ty>, Box<Ty>),
    Grid(Box<Ty>),
    Tuple(Vec<Ty>),
    /// What `plot()` gives: the number of its output.
    Plot(u32),
}

impl Ty {
    pub const fn is_number(&self) -> bool {
        matches!(self, Self::Int | Self::Float)
    }

    const fn is_open(&self) -> bool {
        matches!(self, Self::Any | Self::Na)
    }

    /// The type of something that is one or the other.
    pub fn join(&self, other: &Self) -> Self {
        match (self, other) {
            (a, b) if a == b => a.clone(),
            (Self::Na, x) | (x, Self::Na) => x.clone(),
            (Self::Int, Self::Float) | (Self::Float, Self::Int) => Self::Float,
            (Self::List(a), Self::List(b)) => Self::List(Box::new(a.join(b))),
            (Self::Tuple(a), Self::Tuple(b)) if a.len() == b.len() => {
                Self::Tuple(a.iter().zip(b).map(|(a, b)| a.join(b)).collect())
            }
            _ => Self::Any,
        }
    }

    /// How well a value of type `given` fits where this one is wanted; 0 is not at all.
    pub fn takes(&self, given: &Self) -> u8 {
        match (self, given) {
            (a, b) if a == b => 4,
            (Self::Any | Self::Void, _) => 2,
            (_, b) if b.is_open() => 1,
            (Self::Float, Self::Int) => 3,
            (Self::Int, Self::Float) => 1,
            (Self::List(a), Self::List(b)) | (Self::Grid(a), Self::Grid(b)) => a.takes(b),
            (Self::Dict(a, x), Self::Dict(b, y)) => a.takes(b).min(x.takes(y)),
            _ => 0,
        }
    }

    /// The same for a hint of a built-in function.
    pub fn hinted(&self, hint: &str) -> u8 {
        if self.is_open() {
            return 1;
        }
        // Old versions take a number for a yes.
        if hint == "b" && self.is_number() {
            return 1;
        }
        let fits = match hint {
            "s" => *self == Self::Str,
            "b" => *self == Self::Bool,
            "c" => *self == Self::Color,
            "f" | "i" => self.is_number(),
            name => {
                matches!(self, Self::Rec(id) if *id < FIRST_OWN && BUILT_IN[*id as usize].0 == name)
            }
        };
        if fits { 4 } else { 0 }
    }

    /// The first thing inside a list or matrix, or the key of a map.
    fn inside(&self) -> Self {
        match self {
            Self::List(x) | Self::Grid(x) | Self::Dict(x, _) => (**x).clone(),
            _ => Self::Any,
        }
    }

    /// What a built-in function gives, from its signature.
    pub fn result(sign: &str, args: &[Self]) -> Self {
        let first = args.first().unwrap_or(&Self::Any);
        match sign {
            "f" => Self::Float,
            "i" => Self::Int,
            "b" => Self::Bool,
            "s" => Self::Str,
            "c" => Self::Color,
            "v" => Self::Void,
            "=0" => first.clone(),
            "=1" => args.get(1).cloned().unwrap_or(Self::Any),
            "+" => {
                let values = args.iter().filter(|t| **t != Self::Void);
                values.fold(Self::Na, |a, b| a.join(b))
            }
            "e0" => first.inside(),
            "m0" => Self::List(Box::new(first.inside())),
            "m1" => match first {
                Self::Dict(_, v) => (**v).clone(),
                _ => Self::Any,
            },
            s if s.starts_with('[') => {
                Self::List(Box::new(Self::result(s.trim_matches(['[', ']']), args)))
            }
            s if s.starts_with('{') => {
                Self::Grid(Box::new(Self::result(s.trim_matches(['{', '}']), args)))
            }
            s => Self::built_in(s).unwrap_or(Self::Any),
        }
    }

    /// `int`, `float`, `line`, `chart.point`
    pub fn built_in(name: &str) -> Option<Self> {
        Some(match name {
            "int" | "integer" => Self::Int,
            "float" => Self::Float,
            "bool" => Self::Bool,
            "string" => Self::Str,
            "color" => Self::Color,
            "chart.point" => Self::Rec(POINT),
            "line" => Self::Rec(LINE),
            "label" => Self::Rec(LABEL),
            "box" => Self::Rec(BOX),
            "table" => Self::Rec(TABLE),
            "linefill" => Self::Rec(FILL),
            "polyline" => Self::Rec(POLY),
            _ => return None,
        })
    }

    /// The namespace with the functions for it.
    pub const fn space(&self) -> Option<&'static str> {
        Some(match self {
            Self::List(_) => "array",
            Self::Dict(..) => "map",
            Self::Grid(_) => "matrix",
            Self::Str => "str",
            Self::Rec(id) if *id < FIRST_OWN => BUILT_IN[*id as usize].0,
            _ => return None,
        })
    }

    /// For messages.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Int => "int",
            Self::Float => "float",
            Self::Str => "string",
            Self::Color => "color",
            Self::Enum(_) => "enum",
            Self::Tuple(_) => "tuple",
            Self::Plot(_) => "plot",
            Self::Rec(id) if *id >= FIRST_OWN => "object",
            _ => match self.space() {
                Some(space) => space,
                None => "value",
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_follow_their_arguments() {
        let list = Ty::List(Box::new(Ty::Int));
        assert_eq!(Ty::result("e0", std::slice::from_ref(&list)), Ty::Int);
        assert_eq!(Ty::result("[=0]", &[Ty::Str]), Ty::List(Box::new(Ty::Str)));
        assert_eq!(Ty::result("+", &[Ty::Int, Ty::Void, Ty::Float]), Ty::Float);
        assert_eq!(Ty::result("[line]", &[]), Ty::List(Box::new(Ty::Rec(LINE))));
        assert_eq!(Ty::result("=0", std::slice::from_ref(&list)), list);
        assert!(Ty::Float.takes(&Ty::Int) > Ty::Float.takes(&Ty::Any));
        assert_eq!(Ty::Str.takes(&Ty::Int), 0);
        assert_eq!(Ty::Any.hinted("s"), 1);
    }
}
