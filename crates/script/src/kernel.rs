//! A script as an indicator of the library next door.

use std::{collections::HashMap, sync::Arc};

use serde_json::{Map, Value, json};
use wickit_indicators::{
    Bar, Credit, Error, Format, Group, Instance, Kernel, Look, Market, Meta, Output, Params, Plot,
    Results, Setting, Shape,
};

use crate::{
    Libraries, Problem,
    broker::Broker,
    compile::Compiler,
    draw, intern, lex, parse,
    plots::plot_kind,
    program::{Node, Price, Program, Shared},
    run::{Env, Machine},
    time::{Clock, Span},
    value::{V, hex},
};

/// Where a script comes from. The code does not say all of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Origin {
    /// Of the indicator that it becomes.
    pub id: String,
    pub name: String,
    pub author: String,
    pub link: String,
}

/// What a script may ask about the symbol of the chart.
#[derive(Debug, Clone, PartialEq)]
pub struct Symbol {
    pub ticker: String,
    pub exchange: String,
    /// `crypto`, `stock`, `fund`, `forex` or `cfd`
    pub kind: String,
    pub name: String,
    pub currency: String,
    pub base: String,
    pub tick: f64,
    pub market: Market,
    pub tf_secs: i64,
}

impl Default for Symbol {
    fn default() -> Self {
        let e = Env::default();
        Self {
            ticker: e.ticker,
            exchange: e.exchange,
            kind: e.kind,
            name: e.name,
            currency: e.currency,
            base: e.base,
            tick: e.tick,
            market: Market::Always,
            tf_secs: 3600,
        }
    }
}

/// Ready to run. Cheap to copy.
#[derive(Clone)]
pub struct Script {
    program: Shared,
}

pub fn compile(source: &str, origin: &Origin, libraries: &Libraries) -> Result<Script, Problem> {
    let header = lex::header(source);
    if header.version > 6 {
        return Err(Problem::at(
            1,
            format!(
                "Version {} of the language is not known here",
                header.version
            ),
        ));
    }
    let module = parse::module(lex::tokens(source)?)?;
    let mut c = Compiler::new();
    let body = c.script(header.version, &module, libraries)?;
    for (ty, id, name) in draw::OUTPUTS {
        if body.iter().chain(c.bodies()).any(|n| draws(n, ty)) {
            c.output(Output::new(id, name, Plot::Shape, "#2962ff"));
        }
    }
    if c.outputs.is_empty() {
        return Err(Problem::at(
            1,
            "This script draws nothing. It may be a library that others build on.",
        ));
    }
    let or = |a: &str, b: &str| {
        if a.is_empty() {
            b.to_string()
        } else {
            a.to_string()
        }
    };
    let title = or(
        c.title.as_deref().unwrap_or(""),
        &or(&origin.name, "Script"),
    );
    let short = or(c.short.as_deref().unwrap_or(""), &title);
    let author = or(&origin.author, &header.author);
    let overlay = c.pane == wickit_indicators::Pane::Overlay;
    let uses_volume = body.iter().chain(c.bodies()).any(reads_volume);
    let meta = Meta {
        id: intern(&origin.id),
        name: intern(title.trim()),
        short: intern(short.trim()),
        group: Group::Script,
        pane: c.pane,
        format: match &*c.format {
            "volume" => Format::Volume,
            "price" => Format::Price,
            _ if overlay => Format::Price,
            _ => Format::Number,
        },
        uses_volume,
        params: std::mem::take(&mut c.params).leak(),
        outputs: c.outputs.clone().leak(),
        fills: std::mem::take(&mut c.fills).leak(),
        credit: Some(Credit {
            author: intern(&author),
            link: intern(&origin.link),
            licence: intern(&header.licence),
        }),
        ..Meta::BASE
    };
    let meta: &'static Meta = Box::leak(Box::new(meta));
    Ok(Script {
        program: Arc::new(c.finish(header.version, body, meta)),
    })
}

fn any(node: &Node, test: &dyn Fn(&Node) -> bool) -> bool {
    let mut found = test(node);
    if !found {
        node.each(&mut |n| found = found || any(n, test));
    }
    found
}

fn reads_volume(node: &Node) -> bool {
    any(node, &|n| {
        matches!(
            n,
            Node::Price(Price::Volume) | Node::PriceBack(Price::Volume, _)
        )
    })
}

/// Whether the script makes drawings of this kind.
fn draws(node: &Node, ty: u32) -> bool {
    let maker = draw::makers(ty);
    any(
        node,
        &|n| matches!(n, Node::Call(f, ..) if maker.iter().any(|m| std::ptr::fn_addr_eq(*m, *f))),
    )
}

impl Script {
    pub fn meta(&self) -> &'static Meta {
        self.program.meta
    }

    /// What it cannot do here as its author meant it.
    pub fn notes(&self) -> &[String] {
        &self.program.notes
    }

    pub fn instance(
        &self,
        settings: &Map<String, Value>,
        symbol: Symbol,
    ) -> Result<Instance, Error> {
        let mut params = Params::new(self.program.meta, settings, symbol.tf_secs)?;
        params.market = symbol.market;
        let env = Arc::new(Env {
            clock: Clock {
                market: symbol.market,
                span: Span::from_secs(symbol.tf_secs),
            },
            ticker: symbol.ticker,
            exchange: symbol.exchange,
            kind: symbol.kind,
            name: symbol.name,
            currency: symbol.currency,
            base: symbol.base,
            tick: symbol.tick,
        });
        let program = Arc::clone(&self.program);
        let build =
            move |p: &Params| -> Box<dyn Kernel> { Box::new(Runner::new(&program, &env, p)) };
        Ok(Instance::made(self.program.meta, params, Arc::new(build)))
    }
}

/// The value that a script sees for a setting.
fn given(program: &Program, i: usize, s: &Setting) -> V {
    let input = &program.inputs[i];
    match s {
        Setting::Int(n) => V::Int(*n),
        Setting::Float(x) => V::Num(*x),
        Setting::Bool(b) => V::Bool(*b),
        Setting::Source(s) => V::text(s.as_str()),
        Setting::Color(c) => V::Color(*c),
        Setting::Text(t) => V::text(&**t),
        Setting::Choice(name) => input
            .options
            .iter()
            .find(|(n, _)| n == name)
            .map_or_else(|| input.default.clone(), |(_, v)| v.clone()),
    }
}

struct Runner {
    machine: Machine,
    /// Bars that a full run still brings after this one.
    ahead: usize,
    /// The bar before the newest one, when it changed at its end.
    closed: Option<Vec<f64>>,
}

impl Runner {
    fn new(program: &Shared, env: &Arc<Env>, params: &Params) -> Self {
        let inputs = params
            .settings()
            .enumerate()
            .map(|(i, s)| given(program, i, s))
            .collect();
        Self {
            machine: Machine::new(Arc::clone(program), Arc::clone(env), inputs, false),
            ahead: 0,
            closed: None,
        }
    }

    fn id(&self, column: u32) -> &'static str {
        self.machine.st.prog.meta.outputs[column as usize].id
    }
}

impl Kernel for Runner {
    fn step(&mut self, bar: &Bar, new: bool, out: &mut [f64]) {
        let st = &mut self.machine.st;
        self.closed = None;
        let first = st.bars.is_empty();
        if new && st.guarded && !first {
            // It ran as if it could still change. Now it is over.
            if st.prog.settles {
                self.machine.settle();
                self.closed = Some(clean(&self.machine.st.out));
            } else {
                st.last = st.bars.len();
            }
        }
        let st = &mut self.machine.st;
        if new {
            self.ahead = self.ahead.saturating_sub(1);
        }
        st.last = if new {
            st.bars.len()
        } else {
            st.bars.len() - 1
        } + self.ahead;
        self.machine.step(bar, new, self.ahead == 0);
        out.copy_from_slice(&self.machine.st.out);
    }

    fn expect(&mut self, bars: usize, now: i64) {
        self.machine.st.now = now;
        if bars > 0 {
            self.ahead = bars;
        }
    }

    fn closed(&self) -> Option<&[f64]> {
        self.closed.as_deref()
    }

    fn shapes(&self) -> Vec<Shape> {
        draw::shapes(&self.machine.st)
    }

    fn offsets(&self) -> Option<Vec<i32>> {
        let st = &self.machine.st;
        let mut all = st.prog.offsets.clone();
        for ((column, what), v) in &st.looks {
            if *what == "offset" {
                all[*column as usize] = v.i_or(0).clamp(-500, 500) as i32;
            }
        }
        Some(all)
    }

    fn looks(&self) -> Vec<Look> {
        let st = &self.machine.st;
        let shown = |what: &str, v: &V| match (what, v) {
            ("style", v) => json!(plot_kind(v.str())),
            ("dash", v) => json!(crate::plots::dash_kind(v.str())),
            ("place", v) => json!(crate::plots::place_kind(v.str())),
            ("sign", v) => json!(crate::plots::sign_kind(v.str())),
            ("size", v) => json!(crate::plots::size_kind(v.str())),
            ("color" | "ink", V::Color(c)) => json!(hex(*c)),
            ("color" | "ink", _) => json!("#00000000"),
            (_, V::Text(s)) => json!(&**s),
            (_, V::Int(n)) => json!(n),
            (_, V::Num(x)) => json!(x),
            (_, V::Bool(b)) => json!(b),
            _ => Value::Null,
        };
        let sorted: std::collections::BTreeMap<_, _> = st
            .looks
            .iter()
            .filter(|((_, w), _)| *w != "offset")
            .collect();
        sorted
            .into_iter()
            .map(|((column, what), v)| Look {
                output: self.id(*column),
                what,
                value: shown(what, v),
            })
            .collect()
    }

    fn error(&self) -> Option<&str> {
        self.machine.st.error.as_deref()
    }

    fn score(&self) -> Option<(f64, usize)> {
        self.machine.st.broker.as_ref().map(Broker::score)
    }

    fn results(&self) -> Option<Results> {
        let st = &self.machine.st;
        let (first, last) = (st.bars.first()?, st.bars.last()?);
        let mut all = st
            .broker
            .as_ref()?
            .results(last.c, st.env.clock.opens(last.t));
        all.hold = last.c / first.c - 1.0;
        all.bars = st.bars.len();
        all.from = first.t;
        Some(all)
    }

    fn notes(&self) -> Vec<String> {
        let st = &self.machine.st;
        let inner = st.feeds.iter().flat_map(crate::ask::Feed::notes);
        let mut seen = HashMap::new();
        st.prog
            .notes
            .iter()
            .chain(&st.notes)
            .chain(inner)
            .filter(|n| seen.insert((*n).clone(), ()).is_none())
            .cloned()
            .collect()
    }

    fn said(&self) -> &[String] {
        &self.machine.st.said
    }
}

fn clean(out: &[f64]) -> Vec<f64> {
    out.iter()
        .map(|x| if x.is_finite() { *x } else { f64::NAN })
        .collect()
}
