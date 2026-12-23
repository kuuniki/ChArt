//! A compiled script: the tree that runs once per bar, and what it needs to know beforehand.

use std::sync::Arc;

use wickit_indicators::Meta;

use crate::{
    parse::Name,
    run::St,
    value::{Op, V},
};

/// A built-in function: the machine, its own place for things to remember, and the arguments.
pub type Native = fn(&mut St, u32, &[V]) -> V;

pub const NONE: u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Price {
    Open,
    High,
    Low,
    Close,
    Volume,
    Hl2,
    Hlc3,
    Ohlc4,
    Hlcc4,
    Time,
    TimeClose,
    Index,
}

#[derive(Clone)]
pub enum Node {
    Const(V),
    Input(u32),
    Var(u32),
    Price(Price),
    PriceBack(Price, Box<Node>),
    /// A price that is picked in the settings.
    Picked(u32),
    PickedBack(u32, Box<Node>),
    /// A variable some bars ago.
    Back(u32, Box<Node>),
    /// The same for any other expression, which is written down each time it runs.
    BackOf(u32, Box<Node>, Box<Node>),
    Set(u32, Box<Node>),
    /// The same, but only the first time.
    Init(u32, Box<Node>),
    Not(Box<Node>),
    Minus(Box<Node>),
    Bin(Op, Box<Node>, Box<Node>),
    /// `and` and `or`; before version 6 both sides always run.
    Logic {
        and: bool,
        lazy: bool,
        sides: Box<[Node; 2]>,
    },
    Choose(Box<[Node; 3]>),
    /// Arms, the rest, and what comes out when nothing fits.
    If(Vec<(Node, Vec<Node>)>, Vec<Node>, V),
    Block(Vec<Node>),
    For(Box<For>),
    Each(Box<Each>),
    While(Box<Node>, Vec<Node>),
    Call(Native, u32, Box<[Node]>),
    /// The same for `str.*`, where long texts take longer.
    Texts(Native, u32, Box<[Node]>),
    /// A function of the script that keeps nothing in mind, so it is written once.
    Shared(Arc<Body>, Box<[Node]>),
    Tuple(Vec<Node>),
    /// Slots, or NONE for `_`.
    Untuple(Vec<u32>, Box<Node>),
    New(u32, Vec<Node>),
    Field(Box<Node>, u32),
    /// By name, when the type is only known while running.
    FieldNamed(Box<Node>, Name),
    SetField(Box<Node>, u32, Box<Node>),
    SetFieldNamed(Box<Node>, Name, Box<Node>),
    /// A method of something whose type is only known while running.
    Method(Name, u32, Box<[Node]>),
    /// Writes an output column.
    Out(u32, Paint, Box<Node>),
    /// A setting of a plot that is only known while running.
    Look(u32, &'static str, Box<Node>),
    Ask(Box<Ask>),
    Break,
    Continue,
}

/// How a value becomes the number in a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    Number,
    Color,
    /// 1 when true, else nothing.
    Flag,
}

/// What `Node::Shared` runs, and where it expects its arguments.
pub struct Body {
    pub slots: Vec<u32>,
    pub nodes: Vec<Node>,
}

#[derive(Clone)]
pub struct For {
    pub slot: u32,
    pub from: Node,
    pub to: Node,
    pub by: Option<Node>,
    /// Version 6 looks at `to` again before every round.
    pub fresh: bool,
    pub body: Vec<Node>,
}

#[derive(Clone)]
pub struct Each {
    pub index: Option<u32>,
    pub slot: u32,
    pub list: Node,
    pub body: Vec<Node>,
}

/// `request.security`
#[derive(Clone)]
pub struct Ask {
    pub id: u32,
    pub symbol: Node,
    pub timeframe: Node,
    pub value: Node,
    pub gaps: Node,
    pub ahead: Node,
    /// The value only looks at bars that are over, so it is known when a bar opens.
    pub settled: bool,
    pub size: usize,
}

/// The type of a record: `type`, and all drawings.
#[derive(Clone)]
pub struct Record {
    pub name: Name,
    pub fields: Vec<(Name, Node)>,
}

#[derive(Clone)]
pub struct Choices {
    pub items: Vec<(Name, Name)>,
}

/// One entry in the settings of the script.
#[derive(Clone)]
pub struct Input {
    pub default: V,
    /// What the choices stand for, when they are not texts.
    pub options: Vec<(&'static str, V)>,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Limits {
    pub lines: usize,
    pub labels: usize,
    pub boxes: usize,
    pub polylines: usize,
}

pub struct Program {
    pub version: u8,
    pub meta: &'static Meta,
    pub body: Vec<Node>,
    pub slots: usize,
    /// Slots that keep their value from bar to bar.
    pub kept: Vec<u32>,
    /// The slot behind each entry of `hist`, or NONE for an expression.
    pub hists: Vec<u32>,
    /// The way back: the entry of `hist` for each slot, or NONE when nobody looks at its past.
    pub hist_of: Vec<u32>,
    pub sites: usize,
    pub asks: usize,
    pub inputs: Vec<Input>,
    pub records: Vec<Record>,
    pub choices: Vec<Choices>,
    pub columns: usize,
    /// How far each column is moved when drawn.
    pub offsets: Vec<i32>,
    pub limits: Limits,
    /// What the script wants but does not get here, in plain sentences.
    pub notes: Vec<String>,
    /// A bar looks different once it is over, so it has to run again then.
    pub settles: bool,
    pub strategy: Option<crate::broker::Rules>,
    /// The column of `alert()` calls.
    pub alert_column: Option<u32>,
}

impl Program {
    /// Does nothing. For working out values before there is a real one.
    pub fn blank() -> Self {
        Self {
            version: 6,
            meta: &Meta::BASE,
            body: Vec::new(),
            slots: 0,
            kept: Vec::new(),
            hists: Vec::new(),
            hist_of: Vec::new(),
            sites: 0,
            asks: 0,
            inputs: Vec::new(),
            records: Vec::new(),
            choices: Vec::new(),
            columns: 0,
            offsets: Vec::new(),
            limits: Limits::default(),
            notes: Vec::new(),
            settles: false,
            strategy: None,
            alert_column: None,
        }
    }
}

pub type Shared = Arc<Program>;

impl Node {
    /// Shows `f` every node right below this one.
    pub fn each<'a>(&'a self, f: &mut dyn FnMut(&'a Node)) {
        match self {
            Self::Const(_)
            | Self::Input(_)
            | Self::Picked(_)
            | Self::Var(_)
            | Self::Price(_)
            | Self::Break
            | Self::Continue => {}
            Self::PriceBack(_, n)
            | Self::PickedBack(_, n)
            | Self::Back(_, n)
            | Self::Set(_, n)
            | Self::Init(_, n)
            | Self::Not(n)
            | Self::Minus(n)
            | Self::Untuple(_, n)
            | Self::Field(n, _)
            | Self::FieldNamed(n, _)
            | Self::Out(_, _, n)
            | Self::Look(_, _, n) => f(n),
            Self::BackOf(_, a, b)
            | Self::Bin(_, a, b)
            | Self::SetField(a, _, b)
            | Self::SetFieldNamed(a, _, b) => {
                f(a);
                f(b);
            }
            Self::Logic { sides, .. } => sides.iter().for_each(f),
            Self::Choose(parts) => parts.iter().for_each(f),
            Self::If(arms, rest, _) => {
                for (test, body) in arms {
                    f(test);
                    body.iter().for_each(&mut *f);
                }
                rest.iter().for_each(f);
            }
            Self::Block(all) | Self::Tuple(all) | Self::New(_, all) => all.iter().for_each(f),
            // What it runs is not below it: many calls share that.
            Self::Call(_, _, all)
            | Self::Texts(_, _, all)
            | Self::Method(_, _, all)
            | Self::Shared(_, all) => {
                all.iter().for_each(f);
            }
            Self::While(test, body) => {
                f(test);
                body.iter().for_each(f);
            }
            Self::For(x) => {
                f(&x.from);
                f(&x.to);
                x.by.iter().for_each(&mut *f);
                x.body.iter().for_each(f);
            }
            Self::Each(x) => {
                f(&x.list);
                x.body.iter().for_each(f);
            }
            Self::Ask(x) => [&x.symbol, &x.timeframe, &x.value, &x.gaps, &x.ahead]
                .into_iter()
                .for_each(f),
        }
    }
}

impl Price {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "open" => Self::Open,
            "high" => Self::High,
            "low" => Self::Low,
            "close" => Self::Close,
            "volume" => Self::Volume,
            "hl2" => Self::Hl2,
            "hlc3" => Self::Hlc3,
            "ohlc4" => Self::Ohlc4,
            "hlcc4" => Self::Hlcc4,
            "time" => Self::Time,
            "time_close" => Self::TimeClose,
            "bar_index" => Self::Index,
            _ => return None,
        })
    }
}
