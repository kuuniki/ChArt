//! Runs a compiled script bar by bar. The newest bar can be run again and again: everything the
//! script remembered from it is put back first.

use std::{collections::HashMap, sync::Arc};

use wickit_indicators::Bar;

use crate::{
    ask::Feed,
    broker::Broker,
    heap::{Heap, Obj},
    parse::Name,
    program::{Ask, Each, For, NONE, Native, Node, Paint, Price, Program, Shared},
    time::Clock,
    value::{V, binary, negative},
};

/// What the script can ask about the chart it is on.
#[derive(Debug, Clone, PartialEq)]
pub struct Env {
    pub clock: Clock,
    pub ticker: String,
    pub exchange: String,
    /// crypto, stock, fund, forex, cfd
    pub kind: String,
    pub name: String,
    pub currency: String,
    pub base: String,
    pub tick: f64,
}

impl Default for Env {
    fn default() -> Self {
        Self {
            clock: Clock::default(),
            ticker: "BTCUSD".into(),
            exchange: String::new(),
            kind: "crypto".into(),
            name: String::new(),
            currency: "USD".into(),
            base: String::new(),
            tick: 0.01,
        }
    }
}

/// Rounds of loops and steps of a script on one bar before it is stopped.
const FUEL: u64 = 40_000_000;

/// And over all of history, so that a page never waits for minutes.
const FUEL_IN_ALL: u64 = 1_500_000_000;
/// Longest look back, as on TradingView.
const LONGEST: usize = 10_000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flow {
    Go,
    Break,
    Continue,
    /// Something went wrong: see `St::error`.
    Stop,
}

/// Values of earlier bars, oldest first.
#[derive(Default)]
struct Hist {
    past: Vec<V>,
    now: V,
    touched: bool,
}

/// What one call of a built-in function remembers.
#[derive(Default)]
pub struct Site {
    pub touched: bool,
    /// Goes into `past` when the bar is over, unless `skip`.
    pub now: f64,
    pub skip: bool,
    pub past: Vec<f64>,
    /// As of the bar before, and as of this one.
    pub was: [f64; 6],
    pub is: [f64; 6],
}

pub struct St {
    pub prog: Shared,
    pub env: Arc<Env>,
    inputs: Vec<V>,
    pub bars: Vec<Bar>,
    vars: Vec<V>,
    /// Kept variables as they were when the bar began.
    before: Vec<V>,
    hist: Vec<Hist>,
    pub sites: Vec<Site>,
    pub heap: Heap,
    pub out: Vec<f64>,
    pub looks: HashMap<(u32, &'static str), V>,
    pub flow: Flow,
    pub error: Option<String>,
    pub notes: Vec<String>,
    fuel: u64,
    spent: u64,
    /// Arguments on their way into a shared function.
    stack: Vec<V>,
    /// This bar may run again, so what it does can be undone.
    pub guarded: bool,
    /// The bar is not over yet.
    pub open: bool,
    /// The bar is new, not a revision.
    pub fresh: bool,
    /// Index of the last bar there is.
    pub last: usize,
    pub now: i64,
    /// Runs inside another script's request: no outputs, no drawings, no orders.
    pub inner: bool,
    pub caught: Vec<V>,
    pub feeds: Vec<Feed>,
    pub broker: Option<Broker>,
    /// What `alert()` said on this bar.
    pub said: Vec<String>,
}

pub struct Machine {
    pub st: St,
}

impl Machine {
    pub fn new(prog: Shared, env: Arc<Env>, inputs: Vec<V>, inner: bool) -> Self {
        let hist = prog.hists.iter().map(|_| Hist::default()).collect();
        let mut sites = Vec::new();
        sites.resize_with(prog.sites, Site::default);
        for s in &mut sites {
            s.was = [f64::NAN; 6];
            s.is = [f64::NAN; 6];
        }
        let st = St {
            env,
            inputs,
            bars: Vec::new(),
            vars: vec![V::Void; prog.slots],
            before: vec![V::Void; prog.kept.len()],
            hist,
            sites,
            heap: Heap::new(prog.limits),
            out: vec![f64::NAN; prog.columns],
            looks: HashMap::new(),
            flow: Flow::Go,
            error: None,
            notes: Vec::new(),
            fuel: FUEL,
            spent: 0,
            stack: Vec::new(),
            guarded: false,
            open: false,
            fresh: true,
            last: 0,
            now: i64::MAX,
            inner,
            caught: vec![V::Na; prog.asks],
            feeds: Vec::new(),
            broker: prog
                .strategy
                .as_ref()
                .filter(|_| !inner)
                .map(|r| Broker::new(r.clone())),
            said: Vec::new(),
            prog,
        };
        Self { st }
    }

    /// Runs one bar. `new` starts it, otherwise the newest bar is replaced. `keep` says that it may
    /// still be replaced itself.
    pub fn step(&mut self, bar: &Bar, new: bool, keep: bool) {
        let st = &mut self.st;
        if st.error.is_some() {
            st.out.fill(f64::NAN);
            return;
        }
        if new {
            st.keep();
            st.bars.push(*bar);
        } else {
            st.put_back();
            if let Some(last) = st.bars.last_mut() {
                *last = *bar;
            }
        }
        st.last = st.last.max(st.bars.len() - 1);
        st.fresh = new;
        st.guarded = keep;
        st.open = keep && st.now < st.env.clock.closes(bar.t);
        if new {
            st.begin();
        }
        st.run();
    }

    /// Runs the newest bar once more, now that it is over.
    pub fn settle(&mut self) {
        let Some(bar) = self.st.bars.last().copied() else {
            return;
        };
        // There is a later bar now.
        self.st.last = self.st.bars.len();
        self.step(&bar, false, false);
    }
}

impl St {
    /// Everything the last bar did becomes the past.
    fn keep(&mut self) {
        for (h, slot) in self.hist.iter_mut().zip(&self.prog.hists) {
            if !h.touched {
                continue;
            }
            h.touched = false;
            let value = match *slot {
                NONE => std::mem::take(&mut h.now),
                slot => self.vars[slot as usize].clone(),
            };
            h.past.push(value);
            if h.past.len() > 2 * LONGEST {
                h.past.drain(..LONGEST);
            }
        }
        for s in &mut self.sites {
            if !s.touched {
                continue;
            }
            s.touched = false;
            s.was = s.is;
            if !s.skip {
                s.past.push(s.now);
                if s.past.len() > 2 * LONGEST {
                    s.past.drain(..LONGEST);
                }
            }
        }
        if self.heap.crowded() {
            let roots = self
                .vars
                .iter()
                .chain(self.hist.iter().flat_map(|h| h.past.iter()))
                .chain(&self.caught);
            self.heap.sweep(roots);
            if self.heap.full() {
                self.fail("This script keeps too much in memory");
            }
        }
    }

    /// Remembers how things are before the newest bar runs.
    fn begin(&mut self) {
        for (kept, slot) in self.before.iter_mut().zip(&self.prog.kept) {
            *kept = self.vars[*slot as usize].clone();
        }
        self.heap.begin(self.guarded);
        if let Some(b) = &mut self.broker {
            b.begin(self.guarded);
        }
    }

    fn put_back(&mut self) {
        for (kept, slot) in self.before.iter().zip(&self.prog.kept) {
            self.vars[*slot as usize] = kept.clone();
        }
        for h in &mut self.hist {
            h.touched = false;
        }
        for s in &mut self.sites {
            s.touched = false;
        }
        self.heap.put_back();
        if let Some(b) = &mut self.broker {
            b.put_back();
        }
    }

    fn run(&mut self) {
        self.flow = Flow::Go;
        self.fuel = FUEL;
        self.out.fill(f64::NAN);
        self.said.clear();
        self.feed();
        if let Some(mut b) = self.broker.take() {
            b.fill(self);
            self.broker = Some(b);
        }
        let prog = Arc::clone(&self.prog);
        block(&prog.body, self);
        if let Some(mut b) = self.broker.take() {
            b.finish(self);
            self.broker = Some(b);
        }
        if !self.guarded {
            self.spent += FUEL - self.fuel;
            if self.spent > FUEL_IN_ALL {
                self.fail("This script takes too long over so many bars");
            }
        }
        if self.error.is_some() {
            self.out.fill(f64::NAN);
        }
    }

    pub fn fail(&mut self, why: impl Into<String>) -> V {
        if self.error.is_none() {
            self.error = Some(why.into());
        }
        self.flow = Flow::Stop;
        V::Na
    }

    pub fn note(&mut self, text: &str) {
        if !self.notes.iter().any(|n| n == text) && self.notes.len() < 20 {
            self.notes.push(text.into());
        }
    }

    /// Index of the bar that is running.
    pub fn at(&self) -> usize {
        self.bars.len().saturating_sub(1)
    }

    pub fn bar(&self) -> &Bar {
        &self.bars[self.bars.len() - 1]
    }

    /// Whether the bar that is running is the newest there is.
    pub fn is_last(&self) -> bool {
        self.at() >= self.last
    }

    pub fn inputs(&self) -> &[V] {
        &self.inputs
    }

    fn burn(&mut self, n: u64) -> bool {
        if self.fuel < n {
            self.fail("This script does too much work on a single bar");
            return false;
        }
        self.fuel -= n;
        true
    }

    pub fn price(&self, p: Price, back: usize) -> V {
        let n = self.bars.len();
        if back >= n {
            return V::Na;
        }
        let b = &self.bars[n - 1 - back];
        V::num(match p {
            Price::Open => b.o,
            Price::High => b.h,
            Price::Low => b.l,
            Price::Close => b.c,
            Price::Volume => b.v,
            Price::Hl2 => (b.h + b.l) / 2.0,
            Price::Hlc3 => (b.h + b.l + b.c) / 3.0,
            Price::Ohlc4 => (b.o + b.h + b.l + b.c) / 4.0,
            Price::Hlcc4 => (b.h + b.l + b.c + b.c) / 4.0,
            Price::Time => return V::Int(self.env.clock.opens(b.t) * 1000),
            Price::TimeClose => return V::Int(self.env.clock.closes(b.t) * 1000),
            Price::Index => return V::Int((n - 1 - back) as i64),
        })
    }

    fn back(&mut self, n: &Node) -> Option<usize> {
        let v = eval(n, self);
        match v.i() {
            Some(n) if (0..=LONGEST as i64 * 2).contains(&n) => Some(n as usize),
            Some(n) if n < 0 => {
                self.fail(format!("A script cannot look {} bars into the future", -n));
                None
            }
            _ => None,
        }
    }

    fn set(&mut self, slot: u32, v: V) {
        self.vars[slot as usize] = v;
        self.touch(slot);
    }

    fn touch(&mut self, slot: u32) {
        let hist = self.prog.hist_of[slot as usize];
        if hist != NONE {
            self.hist[hist as usize].touched = true;
        }
    }

    fn picked(&self, i: u32, back: usize) -> V {
        match &self.inputs[i as usize] {
            V::Text(name) => Price::parse(name).map_or(V::Na, |p| self.price(p, back)),
            _ => V::Na,
        }
    }

    fn record(&self, v: &V) -> Option<(&Program, u32)> {
        match v {
            V::Ref(id) => match self.heap.get(*id) {
                Obj::Record(ty, _) => Some((&self.prog, *ty)),
                _ => None,
            },
            _ => None,
        }
    }

    fn field_named(&self, v: &V, name: &Name) -> Option<usize> {
        let (prog, ty) = self.record(v)?;
        prog.records[ty as usize]
            .fields
            .iter()
            .position(|(n, _)| n == name)
    }

    fn get_field(&mut self, v: &V, at: Option<usize>) -> V {
        match (v, at) {
            (V::Ref(id), Some(at)) => self.heap.field(*id, at),
            // TradingView stops here too, but showing the rest is more useful.
            _ => V::Na,
        }
    }
}

/// Runs statements in order; the last one's value is the block's.
pub fn block(nodes: &[Node], st: &mut St) -> V {
    let mut last = V::Na;
    for n in nodes {
        last = eval(n, st);
        if st.flow != Flow::Go {
            break;
        }
    }
    last
}

/// A value that is just there, so that it need not be copied.
#[inline(always)]
fn held<'a>(node: &'a Node, st: &'a St) -> Option<&'a V> {
    match node {
        Node::Const(v) => Some(v),
        Node::Var(slot) => Some(&st.vars[*slot as usize]),
        _ => None,
    }
}

/// The parts that scripts consist of most. The others are in `rare`, which keeps this one light.
pub fn eval(node: &Node, st: &mut St) -> V {
    match node {
        Node::Const(v) => v.clone(),
        Node::Var(slot) => st.vars[*slot as usize].clone(),
        Node::Price(p) => st.price(*p, 0),
        Node::Set(slot, value) => {
            let v = eval(value, st);
            st.set(*slot, v.clone());
            v
        }
        Node::Bin(op, a, b) => {
            if let (Some(a), Some(b)) = (held(a, st), held(b, st)) {
                return binary(*op, a, b);
            }
            let a = eval(a, st);
            if let Some(b) = held(b, st) {
                return binary(*op, &a, b);
            }
            let b = eval(b, st);
            binary(*op, &a, &b)
        }
        Node::Choose(parts) => {
            let test = eval(&parts[0], st).yes();
            eval(&parts[if test { 1 } else { 2 }], st)
        }
        Node::Block(body) => block(body, st),
        Node::Call(f, site, args) => match &**args {
            [] => f(st, *site, &[]),
            [a] => {
                let a = [eval(a, st)];
                f(st, *site, &a)
            }
            [a, b] => {
                let all = [eval(a, st), eval(b, st)];
                f(st, *site, &all)
            }
            _ => call(*f, *site, args, st),
        },
        _ => rare(node, st),
    }
}

#[inline(never)]
fn rare(node: &Node, st: &mut St) -> V {
    match node {
        Node::Input(i) => st.inputs[*i as usize].clone(),
        Node::PriceBack(p, n) => st.back(n).map_or(V::Na, |n| st.price(*p, n)),
        Node::Picked(i) => st.picked(*i, 0),
        Node::PickedBack(i, n) => st.back(n).map_or(V::Na, |n| st.picked(*i, n)),
        Node::Back(slot, n) => match st.back(n) {
            None => V::Na,
            Some(0) => st.vars[*slot as usize].clone(),
            Some(n) => {
                let past = &st.hist[st.prog.hist_of[*slot as usize] as usize].past;
                past.len().checked_sub(n).map_or(V::Na, |i| past[i].clone())
            }
        },
        Node::BackOf(hist, inner, n) => {
            let now = eval(inner, st);
            let far = st.back(n);
            let h = &mut st.hist[*hist as usize];
            h.touched = true;
            h.now = now;
            match far {
                None => V::Na,
                Some(0) => h.now.clone(),
                Some(n) => h
                    .past
                    .len()
                    .checked_sub(n)
                    .map_or(V::Na, |i| h.past[i].clone()),
            }
        }
        Node::Init(slot, value) => {
            if !st.vars[*slot as usize].given() {
                let v = eval(value, st);
                st.vars[*slot as usize] = if v.given() { v } else { V::Na };
            }
            st.touch(*slot);
            st.vars[*slot as usize].clone()
        }
        Node::Not(a) => V::Bool(!eval(a, st).yes()),
        Node::Minus(a) => negative(&eval(a, st)),
        Node::Logic { and, lazy, sides } => {
            let left = eval(&sides[0], st).yes();
            if *lazy && left != *and {
                return V::Bool(left);
            }
            let right = eval(&sides[1], st).yes();
            V::Bool(if *and { left && right } else { left || right })
        }
        Node::If(arms, rest, nothing) => {
            for (test, body) in arms {
                if eval(test, st).yes() {
                    return block(body, st);
                }
                if st.flow != Flow::Go {
                    return V::Na;
                }
            }
            if rest.is_empty() {
                nothing.clone()
            } else {
                block(rest, st)
            }
        }
        Node::For(f) => count(f, st),
        Node::Each(e) => each(e, st),
        Node::While(test, body) => {
            let mut last = V::Na;
            while eval(test, st).yes() && st.burn(20) {
                last = block(body, st);
                match st.flow {
                    Flow::Go => {}
                    Flow::Continue => st.flow = Flow::Go,
                    Flow::Break => {
                        st.flow = Flow::Go;
                        break;
                    }
                    Flow::Stop => break,
                }
            }
            last
        }
        Node::Texts(f, site, args) => {
            let all: Vec<V> = args.iter().map(|n| eval(n, st)).collect();
            let size: usize = all.iter().map(|v| v.str().len()).sum();
            if st.burn(size as u64 / 4) {
                f(st, *site, &all)
            } else {
                V::Na
            }
        }
        Node::Tuple(items) => V::Tuple(Arc::new(items.iter().map(|n| eval(n, st)).collect())),
        Node::Untuple(slots, value) => {
            let v = eval(value, st);
            for (i, slot) in slots.iter().enumerate() {
                if *slot != NONE {
                    let part = match &v {
                        V::Tuple(items) => items.get(i).cloned().unwrap_or(V::Na),
                        _ => V::Na,
                    };
                    st.set(*slot, part);
                }
            }
            v
        }
        Node::New(ty, args) => {
            let fields = args.iter().map(|n| eval(n, st)).collect();
            st.heap.add(Obj::Record(*ty, fields))
        }
        Node::Field(of, at) => {
            let v = eval(of, st);
            st.get_field(&v, Some(*at as usize))
        }
        Node::FieldNamed(of, name) => {
            let v = eval(of, st);
            let at = st.field_named(&v, name);
            st.get_field(&v, at)
        }
        Node::SetField(of, at, value) => {
            let v = eval(value, st);
            let target = eval(of, st);
            set_field(st, &target, Some(*at as usize), v)
        }
        Node::SetFieldNamed(of, name, value) => {
            let v = eval(value, st);
            let target = eval(of, st);
            let at = st.field_named(&target, name);
            set_field(st, &target, at, v)
        }
        Node::Method(name, site, args) => method(name, *site, args, st),
        Node::Shared(body, args) => {
            // All values first: one of them may come from the same function.
            for a in args {
                let v = eval(a, st);
                st.stack.push(v);
            }
            for slot in body.slots.iter().rev() {
                let v = st.stack.pop().unwrap_or(V::Na);
                st.vars[*slot as usize] = v;
            }
            block(&body.nodes, st)
        }
        Node::Out(column, paint, value) => {
            let v = eval(value, st);
            st.out[*column as usize] = match paint {
                Paint::Number => v.f(),
                Paint::Color => v.packed(),
                Paint::Flag => {
                    if v.yes() {
                        1.0
                    } else {
                        f64::NAN
                    }
                }
            };
            V::Na
        }
        Node::Look(column, what, value) => {
            let v = eval(value, st);
            if !st.inner {
                st.looks.insert((*column, what), v);
            }
            V::Na
        }
        Node::Ask(ask) => request(ask, st),
        Node::Break => {
            st.flow = Flow::Break;
            V::Na
        }
        Node::Continue => {
            st.flow = Flow::Continue;
            V::Na
        }
        // Done in `eval`.
        Node::Const(_)
        | Node::Var(_)
        | Node::Price(_)
        | Node::Set(..)
        | Node::Bin(..)
        | Node::Choose(_)
        | Node::Block(_)
        | Node::Call(..) => V::Na,
    }
}

fn set_field(st: &mut St, target: &V, at: Option<usize>, v: V) -> V {
    if let (V::Ref(id), Some(at)) = (target, at)
        && let Obj::Record(_, fields) = st.heap.change(*id)
        && let Some(f) = fields.get_mut(at)
    {
        *f = v.clone();
    }
    v
}

/// Most calls have few arguments, which then need no memory of their own.
#[inline(never)]
fn call(f: Native, site: u32, args: &[Node], st: &mut St) -> V {
    const FEW: usize = 5;
    if args.len() <= FEW {
        let mut few = [const { V::Void }; FEW];
        for (slot, n) in few.iter_mut().zip(args) {
            *slot = eval(n, st);
        }
        f(st, site, &few[..args.len()])
    } else {
        let all: Vec<V> = args.iter().map(|n| eval(n, st)).collect();
        f(st, site, &all)
    }
}

fn method(name: &Name, site: u32, args: &[Node], st: &mut St) -> V {
    let all: Vec<V> = args.iter().map(|n| eval(n, st)).collect();
    let space = match &all[0] {
        V::Ref(id) => st.heap.space(*id),
        V::Text(_) => "str",
        _ => return V::Na,
    };
    match crate::names::native(&format!("{space}.{name}"), all.len()) {
        Some((f, size)) => {
            let mut all = all;
            all.resize(size, V::Void);
            f(st, site, &all)
        }
        None => st.fail(format!("There is no {space}.{name}()")),
    }
}

fn count(f: &For, st: &mut St) -> V {
    let (from, to) = (eval(&f.from, st), eval(&f.to, st));
    let by = f.by.as_ref().map(|n| eval(n, st).f().abs());
    let (mut x, mut end) = (from.f(), to.f());
    let step = by.unwrap_or(1.0);
    let mut last = V::Na;
    if x.is_nan() || end.is_nan() || step.is_nan() || step == 0.0 {
        return last;
    }
    let up = x <= end;
    let whole = matches!(from, V::Int(_)) && step.fract() == 0.0;
    while if up { x <= end } else { x >= end } {
        if !st.burn(20) {
            break;
        }
        st.set(f.slot, if whole { V::Int(x as i64) } else { V::Num(x) });
        last = block(&f.body, st);
        match st.flow {
            Flow::Go => {}
            Flow::Continue => st.flow = Flow::Go,
            Flow::Break => {
                st.flow = Flow::Go;
                break;
            }
            Flow::Stop => break,
        }
        // The body may have moved the counter.
        x = st.vars[f.slot as usize].f() + if up { step } else { -step };
        if f.fresh {
            end = eval(&f.to, st).f();
        }
    }
    last
}

fn each(e: &Each, st: &mut St) -> V {
    let list = eval(&e.list, st);
    let mut last = V::Na;
    let V::Ref(id) = list else {
        return last;
    };
    for i in 0.. {
        let Some((key, value)) = crate::list::entry(st, id, i) else {
            break;
        };
        if !st.burn(20) {
            break;
        }
        if let Some(slot) = e.index {
            st.vars[slot as usize] = key;
        }
        st.vars[e.slot as usize] = value;
        last = block(&e.body, st);
        match st.flow {
            Flow::Go => {}
            Flow::Continue => st.flow = Flow::Go,
            Flow::Break => {
                st.flow = Flow::Go;
                break;
            }
            Flow::Stop => break,
        }
    }
    last
}

fn request(ask: &Ask, st: &mut St) -> V {
    let symbol = eval(&ask.symbol, st);
    let timeframe = eval(&ask.timeframe, st);
    if st.inner {
        // Inside a request only the innermost value counts; a request in a request reads the same bars.
        let v = eval(&ask.value, st);
        st.caught[ask.id as usize] = v.clone();
        return v;
    }
    crate::ask::answer(ask, &symbol, &timeframe, st)
}
