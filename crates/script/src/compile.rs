//! Tree to program: finds out what every name means, gives variables their places, and writes each
//! function of the script out where it is called, because every call remembers things of its own.

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{Arc, OnceLock},
};

use wickit_indicators::{Fill, Output, Pane, Param};

use crate::{
    Problem, broker,
    heap::{BUILT_IN, FIRST_OWN},
    lex, names,
    parse::{self, Arg, Block, Ex, Expr, Func, Mode, Module, Name, Part, St, Stmt, TypeRef, walk},
    program::{Ask, Body, Choices, Each, For, Input, Limits, NONE, Node, Price, Program, Record},
    run::{Env, Machine, eval},
    types::Ty,
    value::{Op, V},
};

/// When a value is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Before anything runs.
    Const,
    /// Once the settings are chosen.
    Input,
    /// Bar by bar.
    Series,
}

#[derive(Clone)]
pub struct Val {
    pub node: Node,
    pub ty: Ty,
    pub level: Level,
}

impl Val {
    pub const fn known(v: V, ty: Ty) -> Self {
        Self {
            node: Node::Const(v),
            ty,
            level: Level::Const,
        }
    }

    pub const fn series(node: Node, ty: Ty) -> Self {
        Self {
            node,
            ty,
            level: Level::Series,
        }
    }

    pub const fn nothing() -> Self {
        Self::known(V::Na, Ty::Void)
    }

    pub const fn constant(&self) -> Option<&V> {
        match &self.node {
            Node::Const(v) => Some(v),
            _ => None,
        }
    }
}

#[derive(Clone)]
enum Bind {
    Slot(u32, Ty),
    /// Another name for something that never changes in between.
    Alias(Val),
}

/// The script, or a library it imports, or the functions that come with the language.
struct Unit {
    /// Of a library; empty for the script itself.
    path: String,
    version: u8,
    names: HashMap<Name, Bind>,
    funcs: HashMap<Name, Vec<Rc<Func>>>,
    types: HashMap<Name, u32>,
    enums: HashMap<Name, u16>,
    imports: HashMap<Name, usize>,
    changed: Rc<HashSet<Name>>,
}

pub type Res<T> = Result<T, Problem>;

/// Writing functions out can multiply. This is more than large scripts need.
const MOST_NODES: usize = 600_000;
const MOST_NESTED: usize = 60;
/// How far expressions may go into each other, with the functions they call.
const MOST_LEVELS: usize = 1000;

/// Functions with more parts than this are written once and shared, when they can be.
const SHARED_FROM: usize = 40;

/// A function that is shared, for one set of argument types.
struct Written {
    of: Rc<Func>,
    types: Vec<Ty>,
    body: Arc<Body>,
    result: Ty,
    height: usize,
}

pub struct Compiler {
    units: Vec<Unit>,
    unit: usize,
    /// Names of the function or block that is being read, innermost last.
    locals: Vec<HashMap<Name, Bind>>,
    changed: Rc<HashSet<Name>>,
    /// Inside something that does not run on every bar.
    pub deep: usize,
    /// How far the expression being written is inside others, and the most there was.
    level: usize,
    peak: usize,
    inlining: Vec<*const Func>,
    count: usize,
    /// Parts that each function was written out to.
    sizes: HashMap<*const Func, usize>,
    steady: HashMap<*const Func, bool>,
    bodies: Vec<Written>,
    /// Lines of libraries, which run before the script.
    first: Vec<Node>,
    pub line: u32,

    slots: u32,
    kept: Vec<u32>,
    hists: Vec<u32>,
    hist_of: Vec<u32>,
    sites: u32,
    asks: u32,
    records: Vec<Record>,
    field_types: Vec<Vec<Ty>>,
    choices: Vec<Choices>,
    pub notes: Vec<String>,
    settles: bool,

    // What `plots.rs` fills in.
    pub inputs: Vec<Input>,
    pub params: Vec<Param>,
    pub outputs: Vec<Output>,
    pub offsets: Vec<i32>,
    pub fills: Vec<Fill>,
    pub limits: Limits,
    pub title: Option<String>,
    pub short: Option<String>,
    pub pane: Pane,
    pub format: String,
    pub strategy: Option<broker::Rules>,
    pub alert_column: Option<u32>,
}

/// The source of a library by its path, such as `TradingView/ZigZag/7`.
pub type Libraries = HashMap<String, String>;

/// The paths of all libraries that a script or library needs.
pub fn imports(source: &str) -> Res<Vec<String>> {
    let module = parse::module(lex::tokens(source)?)?;
    let paths = module.body.iter().filter_map(|s| match &s.kind {
        St::Import(path, _) => Some(path.to_string()),
        _ => None,
    });
    Ok(paths.collect())
}

fn prelude() -> Module {
    let tokens = lex::tokens(include_str!("prelude.pine")).expect("the prelude is well formed");
    parse::module(tokens).expect("the prelude is well formed")
}

const PRELUDE: usize = 0;

impl Compiler {
    pub fn new() -> Self {
        let mut c = Self {
            units: Vec::new(),
            unit: 0,
            locals: Vec::new(),
            changed: Rc::default(),
            deep: 0,
            level: 0,
            peak: 0,
            inlining: Vec::new(),
            count: 0,
            sizes: HashMap::new(),
            steady: HashMap::new(),
            bodies: Vec::new(),
            first: Vec::new(),
            line: 1,
            slots: 0,
            kept: Vec::new(),
            hists: Vec::new(),
            hist_of: Vec::new(),
            sites: 0,
            asks: 0,
            records: Vec::new(),
            field_types: Vec::new(),
            choices: Vec::new(),
            notes: Vec::new(),
            settles: false,
            inputs: Vec::new(),
            params: Vec::new(),
            outputs: Vec::new(),
            offsets: Vec::new(),
            fills: Vec::new(),
            limits: Limits {
                lines: 50,
                labels: 50,
                boxes: 50,
                polylines: 50,
            },
            title: None,
            short: None,
            pane: Pane::Separate,
            format: String::new(),
            strategy: None,
            alert_column: None,
        };
        for (name, fields) in BUILT_IN {
            c.records.push(Record {
                name: name.into(),
                fields: fields
                    .iter()
                    .map(|f| ((*f).into(), Node::Const(V::Na)))
                    .collect(),
            });
            c.field_types.push(vec![Ty::Any; fields.len()]);
        }
        let prelude = prelude();
        c.add_unit("", 6, &prelude);
        c
    }

    pub fn note(&mut self, text: impl Into<String>) {
        let text = text.into();
        if !self.notes.contains(&text) {
            self.notes.push(text);
        }
    }

    pub fn fail<T>(&self, why: impl Into<String>) -> Res<T> {
        Err(Problem::at(self.line, why))
    }

    pub fn choices_of(&self, id: u16) -> &[(Name, Name)] {
        &self.choices[id as usize].items
    }

    /// Nodes of functions that `Node::each` does not lead to.
    pub fn bodies(&self) -> impl Iterator<Item = &Node> {
        self.bodies.iter().flat_map(|b| &b.body.nodes)
    }

    pub fn version(&self) -> u8 {
        self.units[self.unit].version
    }

    fn add_unit(&mut self, path: &str, version: u8, module: &Module) -> usize {
        let mut funcs: HashMap<Name, Vec<Rc<Func>>> = HashMap::new();
        for s in &module.body {
            if let St::Func(f) = &s.kind {
                funcs.entry(f.name.clone()).or_default().push(f.clone());
            }
        }
        self.units.push(Unit {
            path: path.into(),
            version,
            names: HashMap::new(),
            funcs,
            types: HashMap::new(),
            enums: HashMap::new(),
            imports: HashMap::new(),
            changed: Rc::new(module.changed.clone()),
        });
        self.units.len() - 1
    }

    /// Reads a library and all that it needs itself.
    fn library(&mut self, path: &str, libraries: &Libraries, open: &mut Vec<String>) -> Res<usize> {
        if open.iter().any(|p| p == path) || open.len() > 10 {
            return self.fail(format!("The library {path} imports itself"));
        }
        let Some(source) = libraries.get(path) else {
            return self.fail(format!("The library {path} is missing"));
        };
        let inside = |p: Problem| Problem {
            text: format!("In the library {path}, line {}: {}", p.line, p.text),
            line: self.line,
        };
        let version = lex::header(source).version;
        let module = lex::tokens(source)
            .and_then(parse::module)
            .map_err(inside)?;
        let line = self.line;
        open.push(path.into());
        let unit = self.add_unit(path, version, &module);
        let made = self
            .describe(unit, &module, libraries, open)
            .and_then(|()| self.constants(unit, &module));
        if made.is_ok() {
            self.shared_lines(unit, &module);
        }
        open.pop();
        made.map_err(|p| Problem {
            text: format!("In the library {path}, line {}: {}", p.line, p.text),
            line,
        })?;
        self.line = line;
        Ok(unit)
    }

    /// Imports, types and enums. They may be used before the line that describes them.
    fn describe(
        &mut self,
        unit: usize,
        module: &Module,
        libraries: &Libraries,
        open: &mut Vec<String>,
    ) -> Res<()> {
        for s in &module.body {
            self.line = s.line;
            match &s.kind {
                St::Import(path, alias) => {
                    let lib = self.library(path, libraries, open)?;
                    self.units[unit].imports.insert(alias.clone(), lib);
                }
                St::Enum(name, items) => {
                    let id = self.choices.len() as u16;
                    self.choices.push(Choices {
                        items: items
                            .iter()
                            .map(|(n, t)| (n.clone(), t.clone().unwrap_or_else(|| n.clone())))
                            .collect(),
                    });
                    self.units[unit].enums.insert(name.clone(), id);
                }
                St::Type(name, _) => {
                    let id = self.records.len() as u32;
                    self.records.push(Record {
                        name: name.clone(),
                        fields: Vec::new(),
                    });
                    self.field_types.push(Vec::new());
                    self.units[unit].types.insert(name.clone(), id);
                }
                _ => {}
            }
        }
        let before = std::mem::replace(&mut self.unit, unit);
        for s in &module.body {
            let St::Type(name, fields) = &s.kind else {
                continue;
            };
            self.line = s.line;
            let id = self.units[unit].types[name] as usize;
            for f in fields {
                let ty = match &f.ty {
                    Some(t) => self.ty_of(t)?,
                    None => Ty::Any,
                };
                let missing = if ty == Ty::Bool && self.version() >= 6 {
                    V::Bool(false)
                } else {
                    V::Na
                };
                let node = match &f.default {
                    Some(e) => self.expr(e)?.node,
                    None => Node::Const(missing),
                };
                self.records[id].fields.push((f.name.clone(), node));
                self.field_types[id].push(ty);
            }
        }
        self.unit = before;
        Ok(())
    }

    /// Of a library's own lines only fixed values matter; the rest shows what it can do.
    fn constants(&mut self, unit: usize, module: &Module) -> Res<()> {
        let before = std::mem::replace(&mut self.unit, unit);
        for s in &module.body {
            if let St::Let {
                name, value, ty, ..
            } = &s.kind
                && !module.changed.contains(name)
                && is_plain(value, &self.units[unit].names)
            {
                self.line = s.line;
                let mut v = self.expr(value)?;
                if let Some(t) = ty {
                    v = cast(v, &self.ty_of(t)?);
                }
                if v.constant().is_some() {
                    self.units[unit].names.insert(name.clone(), Bind::Alias(v));
                }
            }
        }
        self.unit = before;
        Ok(())
    }

    /// Lines of a library that its functions look at, such as `size = ta.atr(14)`. They run first.
    fn shared_lines(&mut self, unit: usize, module: &Module) {
        let mut wanted: HashSet<Name> = HashSet::new();
        let note = |body: &[Stmt], wanted: &mut HashSet<Name>| {
            parse::walk(body, &mut |part| {
                if let Part::Expr(Expr {
                    kind: Ex::Name(n), ..
                }) = part
                {
                    wanted.insert(n.clone());
                }
            });
        };
        for s in &module.body {
            if let St::Func(f) = &s.kind {
                note(&f.body, &mut wanted);
            }
        }
        // Names that a line gives a value to.
        let gives = |s: &Stmt| {
            let mut names: Vec<Name> = Vec::new();
            parse::walk(std::slice::from_ref(s), &mut |part| match part {
                Part::Stmt(Stmt { kind, .. }) => match kind {
                    St::Let { name, .. } => names.push(name.clone()),
                    St::Untuple(all, _) => names.extend(all.iter().cloned()),
                    St::Set { target, .. } => names.extend(Self::root(target).cloned()),
                    _ => {}
                },
                Part::Expr(_) => {}
            });
            names
        };
        let mut takes = vec![false; module.body.len()];
        loop {
            let mut more = false;
            for (take, s) in takes.iter_mut().zip(&module.body) {
                if !*take && gives(s).iter().any(|n| wanted.contains(n)) {
                    *take = true;
                    more = true;
                    note(std::slice::from_ref(s), &mut wanted);
                }
            }
            if !more {
                break;
            }
        }
        let before = std::mem::replace(&mut self.unit, unit);
        let changed = std::mem::replace(&mut self.changed, self.units[unit].changed.clone());
        for (_, s) in takes.iter().zip(&module.body).filter(|(take, _)| **take) {
            if let St::Let { name, .. } = &s.kind
                && self.units[unit].names.contains_key(name)
            {
                continue;
            }
            let mut out = Vec::new();
            // Whatever does not work here is reported where a function needs it.
            if self.stmt(s, false, &mut out).is_ok() {
                self.first.append(&mut out);
            }
        }
        self.unit = before;
        self.changed = changed;
    }

    /// Compiles the script itself.
    pub fn script(
        &mut self,
        version: u8,
        module: &Module,
        libraries: &Libraries,
    ) -> Res<Vec<Node>> {
        let unit = self.add_unit("", version, module);
        self.unit = unit;
        self.changed = self.units[unit].changed.clone();
        self.describe(unit, module, libraries, &mut Vec::new())?;
        let mut body = std::mem::take(&mut self.first);
        for s in &module.body {
            self.stmt(s, false, &mut body)?;
        }
        Ok(body)
    }

    pub fn finish(
        self,
        version: u8,
        body: Vec<Node>,
        meta: &'static wickit_indicators::Meta,
    ) -> Program {
        Program {
            version,
            meta,
            body,
            slots: self.slots as usize,
            kept: self.kept,
            hists: self.hists,
            hist_of: self.hist_of,
            sites: self.sites as usize,
            asks: self.asks as usize,
            inputs: self.inputs,
            records: self.records,
            choices: self.choices,
            columns: self.outputs.len(),
            offsets: self.offsets,
            limits: self.limits,
            notes: self.notes,
            settles: self.settles,
            strategy: self.strategy,
            alert_column: self.alert_column,
        }
    }

    // Places.

    fn slot(&mut self) -> u32 {
        self.slots += 1;
        self.hist_of.push(NONE);
        self.slots - 1
    }

    fn past_of(&mut self, slot: u32) {
        if self.hist_of[slot as usize] == NONE {
            self.hist_of[slot as usize] = self.hists.len() as u32;
            self.hists.push(slot);
        }
    }

    fn bind(&mut self, name: &Name, b: Bind) {
        match self.locals.last_mut() {
            Some(scope) => scope.insert(name.clone(), b),
            None => self.units[self.unit].names.insert(name.clone(), b),
        };
    }

    fn find(&self, name: &str) -> Option<&Bind> {
        self.locals
            .iter()
            .rev()
            .find_map(|s| s.get(name))
            .or_else(|| self.units[self.unit].names.get(name))
    }

    fn is_bound(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    fn ty_of(&self, t: &TypeRef) -> Res<Ty> {
        let of = |i: usize| t.of.get(i).map_or(Ok(Ty::Any), |t| self.ty_of(t));
        if let Some(ty) = Ty::built_in(&t.name) {
            return Ok(ty);
        }
        Ok(match &*t.name {
            "" => Ty::Any,
            "array" => Ty::List(Box::new(of(0)?)),
            "matrix" => Ty::Grid(Box::new(of(0)?)),
            "map" => Ty::Dict(Box::new(of(0)?), Box::new(of(1)?)),
            // Spelled out by scripts of version 4.
            "source" | "series" => Ty::Float,
            "plot" | "hline" | "plot_style" => Ty::Any,
            name => {
                let (unit, name) = match name.split_once('.') {
                    Some((lib, rest)) => match self.units[self.unit].imports.get(lib) {
                        Some(u) => (*u, rest),
                        None => return self.fail(format!("There is no type called {name}")),
                    },
                    None => (self.unit, name),
                };
                let u = &self.units[unit];
                match (u.types.get(name), u.enums.get(name)) {
                    (Some(id), _) => Ty::Rec(*id),
                    (_, Some(id)) => Ty::Enum(*id),
                    _ => return self.fail(format!("There is no type called {name}")),
                }
            }
        })
    }

    // Statements.

    fn stmts(&mut self, body: &[Stmt], out: &mut Vec<Node>) -> Res<Val> {
        let mut last = Val::nothing();
        for (i, s) in body.iter().enumerate() {
            last = self.stmt(s, i + 1 == body.len(), out)?;
        }
        Ok(last)
    }

    /// Statements with names of their own that only sometimes run.
    fn block(&mut self, body: &Block) -> Res<(Vec<Node>, Ty)> {
        self.deep += 1;
        self.locals.push(HashMap::new());
        let mut nodes = Vec::new();
        let made = self.stmts(body, &mut nodes);
        self.locals.pop();
        self.deep -= 1;
        Ok((nodes, made?.ty))
    }

    /// `last` asks for the value, so something that gives it must be written.
    fn stmt(&mut self, s: &Stmt, last: bool, out: &mut Vec<Node>) -> Res<Val> {
        self.line = s.line;
        let value = match &s.kind {
            St::Let {
                mode,
                ty,
                name,
                value,
            } => return self.declare(*mode, ty.as_ref(), name, value, last, out),
            St::Do(e) => self.expr(e)?,
            St::Set { target, op, value } => self.assign(target, op, value)?,
            St::Untuple(names, value) => {
                let v = self.expr(value)?;
                let types = match &v.ty {
                    Ty::Tuple(t) => t.clone(),
                    _ => Vec::new(),
                };
                let mut slots = Vec::new();
                for (i, n) in names.iter().enumerate() {
                    if &**n == "_" {
                        slots.push(NONE);
                        continue;
                    }
                    let slot = self.slot();
                    slots.push(slot);
                    let ty = match types.get(i) {
                        None | Some(Ty::Na) => Ty::Any,
                        Some(t) => t.clone(),
                    };
                    self.bind(n, Bind::Slot(slot, ty));
                }
                Val::series(Node::Untuple(slots, Box::new(v.node)), v.ty)
            }
            St::Break => Val::series(Node::Break, Ty::Void),
            St::Continue => Val::series(Node::Continue, Ty::Void),
            St::Func(_) | St::Type(..) | St::Enum(..) | St::Import(..) => return Ok(Val::nothing()),
        };
        if last || !matches!(value.node, Node::Const(_)) {
            out.push(value.node.clone());
        }
        Ok(value)
    }

    fn declare(
        &mut self,
        mode: Mode,
        ty: Option<&TypeRef>,
        name: &Name,
        value: &Expr,
        last: bool,
        out: &mut Vec<Node>,
    ) -> Res<Val> {
        // Versions 1 and 2 let a variable look at its own past where it is made.
        let own = self.version() <= 2
            && !self.is_bound(name)
            && Price::parse(name).is_none()
            && mentions(value, name);
        let early = own.then(|| {
            let slot = self.slot();
            self.bind(name, Bind::Slot(slot, Ty::Any));
            slot
        });
        let made = self.named_expr(value, Some(name))?;
        let declared = ty
            .map(|t| self.ty_of(t))
            .transpose()?
            .filter(|t| *t != Ty::Any);
        let made = match &declared {
            Some(t) => cast(made, t),
            None => made,
        };
        if matches!(made.ty, Ty::Plot(_)) {
            let bound = Val::known(V::Na, made.ty.clone());
            self.bind(name, Bind::Alias(bound));
            out.push(made.node.clone());
            return Ok(made);
        }
        let ty = match declared.unwrap_or_else(|| made.ty.clone()) {
            Ty::Na | Ty::Void => Ty::Any,
            t => t,
        };
        // `var` makes no difference to what never changes.
        let fixed = mode != Mode::Live && early.is_none() && !self.changed.contains(name);
        let price = mode == Mode::Fresh && matches!(made.node, Node::Picked(_) | Node::Price(_));
        let known = made.level == Level::Const || matches!(made.node, Node::Input(_));
        if fixed && (price || known) {
            let bound = Val { ty, ..made };
            self.bind(name, Bind::Alias(bound.clone()));
            if last {
                out.push(bound.node.clone());
            }
            return Ok(bound);
        }
        let slot = early.unwrap_or_else(|| self.slot());
        let node = Box::new(made.node);
        let node = if mode == Mode::Fresh {
            Node::Set(slot, node)
        } else {
            // What `varip` holds survives new prices of the same bar. Lists and drawings do not: those
            // that were made in this bar go when it runs again.
            if mode == Mode::Kept
                || !(ty.is_number() || matches!(ty, Ty::Bool | Ty::Str | Ty::Color))
            {
                self.kept.push(slot);
            }
            Node::Init(slot, node)
        };
        self.bind(name, Bind::Slot(slot, ty.clone()));
        out.push(node.clone());
        Ok(Val::series(node, ty))
    }

    fn assign(&mut self, target: &Expr, op: &'static str, value: &Expr) -> Res<Val> {
        let v = self.expr(value)?;
        let changed = |c: &mut Self, now: Val| {
            if op.is_empty() {
                return Ok(v.clone());
            }
            c.combine(
                Op::parse(op).expect("the parser knows them"),
                now,
                v.clone(),
            )
        };
        match &target.kind {
            Ex::Name(n) => {
                let Some(Bind::Slot(slot, ty)) = self.find(n).cloned() else {
                    return self.fail(format!("There is no variable called {n} to change"));
                };
                let v = changed(self, Val::series(Node::Var(slot), ty.clone()))?;
                let v = cast(v, &ty);
                if ty == Ty::Any && v.ty != Ty::Na {
                    self.learn(n, v.ty.clone());
                }
                Ok(Val::series(
                    Node::Set(slot, Box::new(v.node)),
                    if ty == Ty::Any { v.ty } else { ty },
                ))
            }
            Ex::Member(of, field) => {
                let of = self.expr(of)?;
                let place = self.field(&of, field)?;
                let now = match &place {
                    Some((i, ty)) => {
                        Val::series(Node::Field(Box::new(of.node.clone()), *i), ty.clone())
                    }
                    None => Val::series(
                        Node::FieldNamed(Box::new(of.node.clone()), field.clone()),
                        Ty::Any,
                    ),
                };
                let v = changed(self, now)?;
                let (of, value) = (Box::new(of.node), Box::new(v.node));
                Ok(match place {
                    Some((i, ty)) => Val::series(Node::SetField(of, i, value), ty),
                    None => Val::series(Node::SetFieldNamed(of, field.clone(), value), v.ty),
                })
            }
            _ => self.fail("Only a variable or a field can be changed"),
        }
    }

    /// The first real value tells what an untyped variable holds.
    fn learn(&mut self, name: &Name, ty: Ty) {
        let scope = self.locals.iter_mut().rev().find(|s| s.contains_key(name));
        let scope = scope.unwrap_or(&mut self.units[self.unit].names);
        if let Some(Bind::Slot(_, t)) = scope.get_mut(name) {
            *t = ty;
        }
    }

    // Expressions.

    pub fn expr(&mut self, e: &Expr) -> Res<Val> {
        self.named_expr(e, None)
    }

    /// `name` is the variable that will hold it; a setting without a title is called after it.
    fn named_expr(&mut self, e: &Expr, name: Option<&Name>) -> Res<Val> {
        self.count += 1;
        if self.count > MOST_NODES {
            return self.fail("This script is too large");
        }
        self.level += 1;
        self.reach(self.level)?;
        let line = std::mem::replace(&mut self.line, e.line);
        let made = self.inner_expr(e, name);
        self.level -= 1;
        if made.is_ok() {
            self.line = line;
        }
        made
    }

    /// Running a script goes as deep as its parts are nested, and there must be room for that.
    fn reach(&mut self, level: usize) -> Res<()> {
        if level > MOST_LEVELS {
            return self
                .fail("This part is too long or nested too deeply. Split it into several lines");
        }
        self.peak = self.peak.max(level);
        Ok(())
    }

    fn inner_expr(&mut self, e: &Expr, name: Option<&Name>) -> Res<Val> {
        Ok(match &e.kind {
            Ex::Int(n) => Val::known(V::Int(*n), Ty::Int),
            Ex::Num(x) => Val::known(V::Num(*x), Ty::Float),
            Ex::Text(s) => Val::known(V::text(&**s), Ty::Str),
            Ex::Color(c) => Val::known(V::Color(*c), Ty::Color),
            Ex::Name(n) => self.name(n)?,
            Ex::Member(of, field) => self.member(e, of, field)?,
            Ex::Back(of, n) => {
                let of = self.expr(of)?;
                let n = self.expr(n)?;
                self.back(of, n)
            }
            Ex::Call { f, types, args } => self.call(f, types, args, name)?,
            Ex::Un(op, x) => {
                let x = self.expr(x)?;
                match *op {
                    "not" => {
                        let level = x.level;
                        self.fold(Node::Not(Box::new(x.node)), Ty::Bool, level)
                    }
                    "-" => {
                        let (ty, level) = (x.ty, x.level);
                        self.fold(Node::Minus(Box::new(x.node)), ty, level)
                    }
                    _ => x,
                }
            }
            Ex::Bin(op, a, b) if matches!(*op, "and" | "or") => {
                let a = self.expr(a)?;
                let lazy = self.version() >= 6;
                self.deep += usize::from(lazy);
                let b = self.expr(b);
                self.deep -= usize::from(lazy);
                let b = b?;
                let level = a.level.max(b.level);
                let node = Node::Logic {
                    and: *op == "and",
                    lazy,
                    sides: Box::new([a.node, b.node]),
                };
                self.fold(node, Ty::Bool, level)
            }
            Ex::Bin(op, a, b) => {
                let a = self.expr(a)?;
                let b = self.expr(b)?;
                self.combine(Op::parse(op).expect("the parser knows them"), a, b)?
            }
            Ex::Choose(parts) => {
                let test = self.expr(&parts[0])?;
                self.deep += 1;
                let sides = self
                    .expr(&parts[1])
                    .and_then(|a| Ok((a, self.expr(&parts[2])?)));
                self.deep -= 1;
                let (a, b) = sides?;
                let ty = a.ty.join(&b.ty);
                let level = test.level.max(a.level).max(b.level);
                self.fold(
                    Node::Choose(Box::new([test.node, a.node, b.node])),
                    ty,
                    level,
                )
            }
            Ex::Tuple(items) => {
                let all = items
                    .iter()
                    .map(|x| self.expr(x))
                    .collect::<Res<Vec<_>>>()?;
                let types = all.iter().map(|v| v.ty.clone()).collect();
                let level = all.iter().map(|v| v.level).max().unwrap_or(Level::Const);
                self.fold(
                    Node::Tuple(all.into_iter().map(|v| v.node).collect()),
                    Ty::Tuple(types),
                    level,
                )
            }
            Ex::If(arms, rest) => {
                let mut made = Vec::new();
                let mut ty = Ty::Na;
                for (i, (test, body)) in arms.iter().enumerate() {
                    self.deep += usize::from(i > 0);
                    let test = self.expr(test);
                    self.deep -= usize::from(i > 0);
                    let (body, t) = self.block(body)?;
                    ty = ty.join(&t);
                    made.push((test?.node, body));
                }
                let rest = match rest {
                    Some(b) => {
                        let (body, t) = self.block(b)?;
                        ty = ty.join(&t);
                        body
                    }
                    None => Vec::new(),
                };
                self.arms(made, rest, ty)
            }
            Ex::Switch(subject, arms) => self.switch(subject.as_deref(), arms)?,
            Ex::While(test, body) => {
                self.deep += 1;
                let test = self.expr(test);
                self.deep -= 1;
                let (body, ty) = self.block(body)?;
                Val::series(Node::While(Box::new(test?.node), body), ty)
            }
            Ex::Once(test, body) => {
                let done = self.slot();
                self.kept.push(done);
                let test = self.expr(test)?;
                let (mut body, ty) = self.block(body)?;
                body.insert(0, Node::Set(done, Box::new(Node::Const(V::Bool(true)))));
                let first = Node::Logic {
                    and: true,
                    lazy: false,
                    sides: Box::new([test.node, Node::Not(Box::new(Node::Var(done)))]),
                };
                self.arms(vec![(first, body)], Vec::new(), ty)
            }
            Ex::For {
                name,
                from,
                to,
                by,
                body,
            } => {
                let (from, to) = (self.expr(from)?, self.expr(to)?);
                let by = by.as_ref().map(|e| self.expr(e)).transpose()?;
                let slot = self.slot();
                self.locals.push(HashMap::from([(
                    name.clone(),
                    Bind::Slot(slot, from.ty.clone()),
                )]));
                let made = self.block(body);
                self.locals.pop();
                let (body, ty) = made?;
                let fresh = self.version() >= 6;
                Val::series(
                    Node::For(Box::new(For {
                        slot,
                        from: from.node,
                        to: to.node,
                        by: by.map(|v| v.node),
                        fresh,
                        body,
                    })),
                    ty,
                )
            }
            Ex::Each {
                index,
                name,
                list,
                body,
            } => {
                let list = self.expr(list)?;
                let (key, item) = match &list.ty {
                    Ty::List(x) => (Ty::Int, (**x).clone()),
                    Ty::Dict(k, v) => ((**k).clone(), (**v).clone()),
                    Ty::Grid(x) => (Ty::Int, Ty::List(x.clone())),
                    _ => (Ty::Any, Ty::Any),
                };
                let slot = self.slot();
                let mut scope = HashMap::from([(name.clone(), Bind::Slot(slot, item))]);
                let index = index.as_ref().map(|n| {
                    let slot = self.slot();
                    scope.insert(n.clone(), Bind::Slot(slot, key));
                    slot
                });
                self.locals.push(scope);
                let made = self.block(body);
                self.locals.pop();
                let (body, ty) = made?;
                Val::series(
                    Node::Each(Box::new(Each {
                        index,
                        slot,
                        list: list.node,
                        body,
                    })),
                    ty,
                )
            }
        })
    }

    /// `if` and `switch`. When nothing fits, a switch of version 6 is off instead of unknown.
    fn arms(&self, arms: Vec<(Node, Vec<Node>)>, rest: Vec<Node>, ty: Ty) -> Val {
        let nothing = if ty == Ty::Bool && self.version() >= 6 {
            V::Bool(false)
        } else {
            V::Na
        };
        Val::series(Node::If(arms, rest, nothing), ty)
    }

    fn switch(&mut self, subject: Option<&Expr>, arms: &[(Option<Expr>, Block)]) -> Res<Val> {
        let mut before = Vec::new();
        let subject = match subject {
            None => None,
            Some(e) => {
                let v = self.expr(e)?;
                if v.level < Level::Series {
                    Some(v)
                } else {
                    let slot = self.slot();
                    before.push(Node::Set(slot, Box::new(v.node)));
                    Some(Val::series(Node::Var(slot), v.ty))
                }
            }
        };
        let (mut made, mut rest) = (Vec::new(), Vec::new());
        let mut ty = Ty::Na;
        for (test, body) in arms {
            let test = match test {
                None => None,
                Some(t) => {
                    self.deep += 1;
                    let t = self.expr(t);
                    self.deep -= 1;
                    let t = t?;
                    Some(match &subject {
                        Some(s) => Node::Bin(Op::Same, Box::new(s.node.clone()), Box::new(t.node)),
                        None => t.node,
                    })
                }
            };
            let (body, t) = self.block(body)?;
            ty = ty.join(&t);
            match test {
                Some(test) => made.push((test, body)),
                None => rest = body,
            }
        }
        let made = self.arms(made, rest, ty);
        if before.is_empty() {
            return Ok(made);
        }
        before.push(made.node);
        Ok(Val::series(Node::Block(before), made.ty))
    }

    pub fn combine(&mut self, op: Op, a: Val, b: Val) -> Res<Val> {
        let whole = a.ty == Ty::Int && b.ty == Ty::Int;
        let fixed = a.level == Level::Const && b.level == Level::Const;
        let op = if op == Op::Div && whole && fixed && self.version() <= 5 {
            Op::Cut
        } else {
            op
        };
        let text = a.ty == Ty::Str || b.ty == Ty::Str;
        let ty = match op {
            _ if op.compares() => Ty::Bool,
            Op::Add if text => Ty::Str,
            Op::Div => Ty::Float,
            _ if whole => Ty::Int,
            _ if a.ty == Ty::Any && b.ty == Ty::Any => Ty::Any,
            _ => Ty::Float,
        };
        for side in [&a, &b] {
            if matches!(side.ty, Ty::Plot(_) | Ty::Void | Ty::Tuple(_))
                || (text && op != Op::Add && !op.compares())
            {
                return self.fail(format!(
                    "This cannot be calculated with a {}",
                    side.ty.name()
                ));
            }
        }
        let level = a.level.max(b.level);
        Ok(self.fold(Node::Bin(op, Box::new(a.node), Box::new(b.node)), ty, level))
    }

    /// Works a constant out right away.
    fn fold(&mut self, node: Node, ty: Ty, level: Level) -> Val {
        if level == Level::Const
            && let Some(v) = self.value_of(&node)
        {
            return Val::known(v, ty);
        }
        Val { node, ty, level }
    }

    fn value_of(&self, node: &Node) -> Option<V> {
        let mut machine = Machine::new(blank(), Arc::new(Env::default()), self.defaults(), true);
        let v = eval(node, &mut machine.st);
        (!matches!(v, V::Ref(_)) && machine.st.error.is_none()).then_some(v)
    }

    fn defaults(&self) -> Vec<V> {
        self.inputs.iter().map(|i| i.default.clone()).collect()
    }

    /// What it is while the settings are untouched; nothing when it changes from bar to bar.
    pub fn settled(&self, v: &Val) -> Option<V> {
        match &v.node {
            Node::Const(v) => Some(v.clone()),
            _ if v.level == Level::Series => None,
            node => self.value_of(node),
        }
    }

    fn back(&mut self, of: Val, n: Val) -> Val {
        if n.constant().and_then(V::i) == Some(0) {
            return of;
        }
        let far = Box::new(n.node);
        let ty = of.ty.clone();
        let node = match of.node {
            Node::Const(_) | Node::Input(_) => return of,
            Node::Price(p) => Node::PriceBack(p, far),
            Node::Picked(i) => Node::PickedBack(i, far),
            Node::Var(slot) => {
                self.past_of(slot);
                Node::Back(slot, far)
            }
            _ if of.level < Level::Series => return of,
            other => {
                self.hists.push(NONE);
                Node::BackOf(self.hists.len() as u32 - 1, Box::new(other), far)
            }
        };
        // Before the first bar a switch of version 6 is off, not unknown.
        if ty == Ty::Bool && self.version() >= 6 {
            let sig = &names::sigs("bool")[0];
            return Val::series(Node::Call(sig.native, NONE, Box::new([node])), ty);
        }
        Val::series(node, ty)
    }

    // Names.

    fn name(&mut self, n: &Name) -> Res<Val> {
        if let Some(b) = self.find(n) {
            return Ok(match b {
                Bind::Slot(slot, ty) => Val::series(Node::Var(*slot), ty.clone()),
                Bind::Alias(v) => v.clone(),
            });
        }
        match &**n {
            "na" => return Ok(Val::known(V::Na, Ty::Na)),
            "true" => return Ok(Val::known(V::Bool(true), Ty::Bool)),
            "false" => return Ok(Val::known(V::Bool(false), Ty::Bool)),
            _ => {}
        }
        if let Some(p) = Price::parse(n) {
            let whole = matches!(p, Price::Time | Price::TimeClose | Price::Index);
            return Ok(Val::series(
                Node::Price(p),
                if whole { Ty::Int } else { Ty::Float },
            ));
        }
        let version = self.version();
        if let Some(new) = names::old_variable(n, version) {
            return match self.fixed(&new)? {
                Some(v) => Ok(v),
                None => self.name(&new.into()),
            };
        }
        match self.fixed(n)? {
            Some(v) => Ok(v),
            None => self.fail(format!("There is nothing called {n}")),
        }
    }

    /// A constant or variable that comes with the language, by its full name.
    fn fixed(&mut self, path: &str) -> Res<Option<Val>> {
        if let Some((v, ty)) = names::constant(path, self.version()) {
            return Ok(Some(Val::known(v, Ty::result(ty, &[]))));
        }
        let plain = names::sigs(path)
            .iter()
            .any(|s| s.params.iter().all(|p| p.optional));
        let ours = self.prelude_name(path).filter(|n| {
            self.units[PRELUDE].funcs[n]
                .iter()
                .any(|f| f.params.iter().all(|p| p.default.is_some()))
        });
        if plain || ours.is_some() {
            return self.builtin(path, Vec::new()).map(Some);
        }
        Ok(None)
    }

    fn prelude_name(&self, path: &str) -> Option<Name> {
        let name = path.replace('.', "__");
        self.units[PRELUDE]
            .funcs
            .get_key_value(&*name)
            .map(|(k, _)| k.clone())
    }

    /// `a.b.c`, when it is only made of names.
    fn path(e: &Expr) -> Option<String> {
        match &e.kind {
            Ex::Name(n) => Some(n.to_string()),
            Ex::Member(of, field) => Some(format!("{}.{field}", Self::path(of)?)),
            _ => None,
        }
    }

    /// The first name of a path.
    fn root(e: &Expr) -> Option<&Name> {
        match &e.kind {
            Ex::Name(n) => Some(n),
            Ex::Member(of, _) => Self::root(of),
            _ => None,
        }
    }

    /// `Color.red` of an enum, in this unit or an imported one.
    fn choice(&self, path: &str) -> Option<Val> {
        let (owner, item) = path.rsplit_once('.')?;
        let (unit, name) = match owner.split_once('.') {
            Some((lib, name)) => (*self.units[self.unit].imports.get(lib)?, name),
            None => (self.unit, owner),
        };
        let id = *self.units[unit].enums.get(name)?;
        let i = self.choices[id as usize]
            .items
            .iter()
            .position(|(n, _)| &**n == item)?;
        Some(Val::known(V::Item(id, i as u16), Ty::Enum(id)))
    }

    fn member(&mut self, whole: &Expr, of: &Expr, field: &Name) -> Res<Val> {
        let root_bound = Self::root(whole).is_some_and(|n| self.is_bound(n));
        if let (false, Some(path)) = (root_bound, Self::path(whole)) {
            if let Some(v) = self.choice(&path) {
                return Ok(v);
            }
            if let Some(v) = self.fixed(&path)? {
                return Ok(v);
            }
            if let Some((lib, rest)) = path.split_once('.')
                && let Some(unit) = self.units[self.unit].imports.get(lib)
                && let Some(Bind::Alias(v)) = self.units[*unit].names.get(rest)
            {
                return Ok(v.clone());
            }
            let space = path.split('.').next().unwrap_or("");
            if matches!(space, "syminfo" | "strategy") {
                self.note(format!("This script asks for {path}, which Wickit does not know, so that part stays empty."));
                return Ok(Val::series(Node::Const(V::Na), Ty::Any));
            }
            if names::is_space(space) && !self.units[self.unit].enums.contains_key(space) {
                return self.fail(format!("There is nothing called {path}"));
            }
        }
        // `color.red` while a variable is called `color`.
        if root_bound
            && let Some(path) = Self::path(whole)
            && let Some((v, ty)) = names::constant(&path, self.version())
        {
            return Ok(Val::known(v, Ty::result(ty, &[])));
        }
        let of = self.expr(of)?;
        if root_bound && !matches!(of.ty, Ty::Rec(_) | Ty::Any | Ty::Na) {
            // `timeframe.period` while a variable is called `timeframe`.
            if let Some(path) = Self::path(whole)
                && let Some(v) = self.fixed(&path)?
            {
                return Ok(v);
            }
        }
        Ok(match self.field(&of, field)? {
            Some((i, ty)) => Val::series(Node::Field(Box::new(of.node), i), ty),
            None => Val::series(Node::FieldNamed(Box::new(of.node), field.clone()), Ty::Any),
        })
    }

    /// The place and type of a field; nothing when the object is only known while running.
    fn field(&self, of: &Val, field: &Name) -> Res<Option<(u32, Ty)>> {
        match &of.ty {
            Ty::Rec(id) => {
                let record = &self.records[*id as usize];
                match record.fields.iter().position(|(n, _)| n == field) {
                    Some(i) => Ok(Some((i as u32, self.field_types[*id as usize][i].clone()))),
                    None => self.fail(format!("{} has no field called {field}", record.name)),
                }
            }
            Ty::Any | Ty::Na => Ok(None),
            ty => self.fail(format!("A {} has no field called {field}", ty.name())),
        }
    }

    // Calls.

    fn call(&mut self, f: &Expr, types: &[TypeRef], args: &[Arg], name: Option<&Name>) -> Res<Val> {
        let bound = Self::root(f).is_some_and(|n| self.is_bound(n));
        let path = Self::path(f);
        if let (Ex::Name(n), Some(path)) = (&f.kind, &path) {
            if let Some(funcs) = self.units[self.unit].funcs.get(n).cloned() {
                let args = self.args(args)?;
                return self.own(self.unit, &funcs, args, path);
            }
            let version = self.version();
            let path = names::renamed(path, version).unwrap_or(path);
            return self
                .known(path, types, args, name)?
                .map_or_else(|| self.fail(format!("There is no function called {n}")), Ok);
        }
        let Ex::Member(of, method) = &f.kind else {
            return self.fail("This cannot be called");
        };
        if let Some(path) = &path {
            // `pivot.new()` makes a `pivot`, also when a variable is called that.
            let makes = &**method == "new"
                && matches!(&of.kind, Ex::Name(n) if self.units[self.unit].types.contains_key(n));
            if (!bound || makes)
                && let Some(v) = self.of_unit(path, args)?
            {
                return Ok(v);
            }
            // A variable may be called `line` too; then the number of arguments tells what is meant.
            let fits = |s: &names::Sig| {
                let many = s.params.last().is_some_and(|p| p.many);
                (many || args.len() <= s.params.len())
                    && s.params.iter().skip(args.len()).all(|p| p.optional)
            };
            let asks = path.starts_with("request.") || path.starts_with("input.");
            if !bound || asks || names::sigs(path).iter().any(fits) {
                if let Some(v) = self.known(path, types, args, name)? {
                    return Ok(v);
                }
                // Not for `label.all.size()`, a method of a list.
                if !bound && matches!(of.kind, Ex::Name(_)) {
                    let space = path.split('.').next().unwrap_or("");
                    if names::is_space(space) && !self.units[self.unit].funcs.contains_key(method) {
                        return self.fail(format!("There is no function called {path}"));
                    }
                }
            }
        }
        let of = self.expr(of)?;
        let args = self.args(args)?;
        self.method(of, method, args)
    }

    fn args(&mut self, args: &[Arg]) -> Res<Vec<(Option<Name>, Val)>> {
        args.iter()
            .map(|a| Ok((a.name.clone(), self.expr(&a.value)?)))
            .collect()
    }

    /// `Type.new()`, `lib.function()`, `lib.Type.new()`.
    fn of_unit(&mut self, path: &str, args: &[Arg]) -> Res<Option<Val>> {
        let (unit, rest) = match path.split_once('.') {
            Some((lib, rest)) if self.units[self.unit].imports.contains_key(lib) => {
                (self.units[self.unit].imports[lib], rest)
            }
            _ => (self.unit, path),
        };
        if let Some((name, what)) = rest.split_once('.') {
            let Some(id) = self.units[unit].types.get(name).copied() else {
                return Ok(None);
            };
            let args = self.args(args)?;
            return match what {
                "new" => self.create(id, args).map(Some),
                "copy" if args.len() == 1 => self.builtin("__copy", args).map(Some),
                _ => self.fail(format!("There is no function called {path}")),
            };
        }
        if unit == self.unit {
            return Ok(None);
        }
        let Some(funcs) = self.units[unit].funcs.get(rest).cloned() else {
            // A library imported as `ta` adds to what is called that already.
            if path
                .split_once('.')
                .is_some_and(|(space, _)| names::is_space(space))
            {
                return Ok(None);
            }
            return self.fail(format!("The library has no function called {rest}"));
        };
        let args = self.args(args)?;
        self.own(unit, &funcs, args, rest).map(Some)
    }

    fn create(&mut self, id: u32, args: Vec<(Option<Name>, Val)>) -> Res<Val> {
        let mut fields: Vec<Option<Node>> = vec![None; self.records[id as usize].fields.len()];
        for (i, (name, v)) in args.into_iter().enumerate() {
            let record = &self.records[id as usize];
            let place = match &name {
                Some(n) => record.fields.iter().position(|(f, _)| f == n),
                None => Some(i).filter(|i| *i < fields.len()),
            };
            let Some(place) = place else {
                return self.fail(format!("{} has no such field", record.name));
            };
            let ty = self.field_types[id as usize][place].clone();
            fields[place] = Some(cast(v, &ty).node);
        }
        let defaults = self.records[id as usize]
            .fields
            .iter()
            .map(|(_, n)| n.clone());
        let nodes = fields
            .into_iter()
            .zip(defaults)
            .map(|(f, d)| f.unwrap_or(d))
            .collect();
        Ok(Val::series(Node::New(id, nodes), Ty::Rec(id)))
    }

    /// The function among those of one name that suits the arguments best.
    fn own(
        &mut self,
        unit: usize,
        funcs: &[Rc<Func>],
        args: Vec<(Option<Name>, Val)>,
        name: &str,
    ) -> Res<Val> {
        let mut best: Option<(u32, Rc<Func>)> = None;
        // A function called `nz` may use the `nz` that comes with the language.
        for f in funcs {
            if self.runs(f) {
                continue;
            }
            let score = self.suits(unit, f, &args)?;
            if score > 0 && best.as_ref().is_none_or(|b| score > b.0) {
                best = Some((score, f.clone()));
            }
        }
        match best {
            Some((_, f)) => {
                let (from, line) = (self.unit, self.line);
                self.inline(unit, &f, args).map_err(|p| {
                    let path = &self.units[unit].path;
                    if from == unit || path.is_empty() {
                        return p;
                    }
                    let text = if p.text.starts_with("In the library") {
                        p.text
                    } else {
                        format!("In the library {path}, line {}: {}", p.line, p.text)
                    };
                    Problem { line, text }
                })
            }
            None => {
                let known = names::renamed(name, self.version()).unwrap_or(name);
                if unit == self.unit
                    && (self.prelude_name(known).is_some() || !names::sigs(known).is_empty())
                {
                    return self.builtin(known, args);
                }
                if funcs.iter().any(|f| self.runs(f)) {
                    return self.fail(format!("The function {name} calls itself"));
                }
                self.fail(format!("{name}() does not take these arguments"))
            }
        }
    }

    /// Whether this function is being written out right now.
    fn runs(&self, f: &Rc<Func>) -> bool {
        self.inlining.contains(&Rc::as_ptr(f))
    }

    fn suits(&mut self, unit: usize, f: &Func, args: &[(Option<Name>, Val)]) -> Res<u32> {
        let mut given = vec![false; f.params.len()];
        let mut score = 1;
        let before = std::mem::replace(&mut self.unit, unit);
        for (i, (name, v)) in args.iter().enumerate() {
            let place = match name {
                Some(n) => f.params.iter().position(|p| p.name == *n),
                None => Some(i).filter(|i| *i < given.len()),
            };
            let Some(place) = place else {
                self.unit = before;
                return Ok(0);
            };
            given[place] = true;
            let want = f.params[place]
                .ty
                .as_ref()
                .map_or(Ok(Ty::Any), |t| self.ty_of(t))?;
            let fit = want.takes(&v.ty);
            if fit == 0 {
                self.unit = before;
                return Ok(0);
            }
            score += u32::from(fit);
        }
        self.unit = before;
        let whole = f
            .params
            .iter()
            .zip(&given)
            .all(|(p, g)| *g || p.default.is_some());
        Ok(if whole { score } else { 0 })
    }

    /// Writes a function of the script out in place of a call.
    fn inline(&mut self, unit: usize, f: &Rc<Func>, args: Vec<(Option<Name>, Val)>) -> Res<Val> {
        let id = Rc::as_ptr(f);
        let share = self.sizes.get(&id).is_some_and(|n| *n > SHARED_FROM)
            && self.is_steady(unit, f, &mut Vec::new());
        if self.inlining.contains(&id) {
            return self.fail(format!("The function {} calls itself", f.name));
        }
        if self.inlining.len() > MOST_NESTED {
            return self.fail("Functions call each other too deeply");
        }
        let mut values: Vec<Option<Val>> = vec![None; f.params.len()];
        for (i, (name, v)) in args.into_iter().enumerate() {
            let place = name.map_or(Some(i), |n| f.params.iter().position(|p| p.name == n));
            values[place.expect("checked before")] = Some(v);
        }
        let line = self.line;
        let unit_before = std::mem::replace(&mut self.unit, unit);
        let locals = std::mem::take(&mut self.locals);
        let changed = std::mem::replace(&mut self.changed, Rc::new(f.changed.clone()));
        self.inlining.push(id);
        let before = self.count;
        let made = if share {
            self.shared(f, values)
        } else {
            self.written_out(f, values)
        };
        self.sizes.entry(id).or_insert(self.count - before);
        self.inlining.pop();
        self.changed = changed;
        self.locals = locals;
        self.unit = unit_before;
        if made.is_ok() {
            self.line = line;
        }
        made
    }

    /// What a parameter gets, and its type inside the function.
    fn param(&mut self, f: &Func, p: &parse::Param, v: Option<Val>) -> Res<(Val, Ty)> {
        let v = match (v, &p.default) {
            (Some(v), _) => v,
            (None, Some(e)) => self.expr(e)?,
            (None, None) => return self.fail(format!("{}() needs {}", f.name, p.name)),
        };
        let want = p.ty.as_ref().map_or(Ok(Ty::Any), |t| self.ty_of(t))?;
        let v = cast(v, &want);
        let ty = if want == Ty::Any || matches!((&want, &v.ty), (Ty::List(_), Ty::List(_))) {
            v.ty.clone()
        } else {
            want
        };
        Ok((v, if ty == Ty::Na { Ty::Any } else { ty }))
    }

    /// Writes a function once for each set of argument types, and calls that.
    fn shared(&mut self, f: &Rc<Func>, values: Vec<Option<Val>>) -> Res<Val> {
        let (mut args, mut types) = (Vec::new(), Vec::new());
        for (p, v) in f.params.iter().zip(values) {
            let (v, ty) = self.param(f, p, v)?;
            args.push(v.node);
            types.push(ty);
        }
        let known = self
            .bodies
            .iter()
            .find(|b| Rc::ptr_eq(&b.of, f) && b.types == types);
        if let Some(b) = known {
            let height = b.height;
            let call = Val::series(Node::Shared(b.body.clone(), args.into()), b.result.clone());
            self.reach(self.level + height)?;
            return Ok(call);
        }
        let slots: Vec<u32> = types.iter().map(|_| self.slot()).collect();
        let binds = slots
            .iter()
            .zip(&types)
            .map(|(s, t)| Bind::Slot(*s, t.clone()));
        let names = f.params.iter().map(|p| p.name.clone());
        self.locals.push(names.zip(binds).collect());
        let mut nodes = Vec::new();
        self.deep += 1;
        let peak = std::mem::replace(&mut self.peak, self.level);
        let made = self.stmts(&f.body, &mut nodes);
        let height = self.peak - self.level;
        self.peak = self.peak.max(peak);
        self.deep -= 1;
        let result = made?.ty;
        let body = Arc::new(Body { slots, nodes });
        self.bodies.push(Written {
            of: f.clone(),
            types,
            body: body.clone(),
            result: result.clone(),
            height,
        });
        Ok(Val::series(Node::Shared(body, args.into()), result))
    }

    /// Whether a function keeps nothing in mind from bar to bar and shows nothing, so that all its
    /// calls can run the same nodes.
    fn is_steady(&mut self, unit: usize, f: &Rc<Func>, open: &mut Vec<*const Func>) -> bool {
        let id = Rc::as_ptr(f);
        if let Some(known) = self.steady.get(&id) {
            return *known;
        }
        if open.contains(&id) {
            return false;
        }
        open.push(id);
        let mut own: HashSet<Name> = f.params.iter().map(|p| p.name.clone()).collect();
        let (mut calls, mut pasts) = (Vec::new(), Vec::new());
        let mut good = true;
        walk(&f.body, &mut |part| match part {
            Part::Stmt(s) => match &s.kind {
                St::Let { mode, name, .. } => {
                    good &= *mode == Mode::Fresh;
                    own.insert(name.clone());
                }
                St::Untuple(names, _) => own.extend(names.iter().cloned()),
                _ => {}
            },
            Part::Expr(e) => match &e.kind {
                Ex::Back(of, _) => pasts.push(of),
                Ex::Once(..) => good = false,
                Ex::Call { f, .. } => calls.push(f),
                Ex::For { name, .. } => {
                    own.insert(name.clone());
                }
                Ex::Each { index, name, .. } => own.extend(index.iter().chain([name]).cloned()),
                _ => {}
            },
        });
        // The past of prices and of variables outside is there for everybody.
        good &= pasts
            .iter()
            .all(|e| matches!(&e.kind, Ex::Name(n) if !own.contains(n)));
        for f in calls {
            good = good && self.is_steady_call(unit, f, &own, open);
        }
        open.pop();
        self.steady.insert(id, good);
        good
    }

    fn is_steady_call(
        &mut self,
        unit: usize,
        f: &Expr,
        own: &HashSet<Name>,
        open: &mut Vec<*const Func>,
    ) -> bool {
        let Some(path) = Self::path(f) else {
            // `f(x).g()`: only the method matters here.
            return matches!(&f.kind, Ex::Member(_, n) if self.is_steady_method(n, open));
        };
        if let Some(funcs) = self.units[unit].funcs.get(&*path).cloned() {
            return funcs.iter().all(|f| self.is_steady(unit, f, open));
        }
        let (root, last) = (
            path.split('.').next().unwrap_or(""),
            path.rsplit('.').next().unwrap_or(""),
        );
        if let Some(lib) = self.units[unit].imports.get(root).copied()
            && let Some((_, name)) = path.split_once('.')
            && let Some(funcs) = self.units[lib].funcs.get(name).cloned()
        {
            return funcs.iter().all(|f| self.is_steady(lib, f, open));
        }
        let version = self.units[unit].version;
        let known = names::renamed(&path, version).unwrap_or(&path);
        if self.prelude_name(known).is_some() {
            return false;
        }
        let sigs = names::sigs(known);
        if !sigs.is_empty() && !own.contains(root) {
            return known != "alert" && !sigs.iter().any(|s| s.keeps);
        }
        path.contains('.')
            && !matches!(root, "request" | "input")
            && self.is_steady_method(last, open)
    }

    fn is_steady_method(&mut self, name: &str, open: &mut Vec<*const Func>) -> bool {
        (PRELUDE + 1..self.units.len()).all(|unit| {
            let funcs = self.units[unit].funcs.get(name).cloned();
            funcs
                .iter()
                .flatten()
                .filter(|f| f.method)
                .all(|f| self.is_steady(unit, f, open))
        })
    }

    fn written_out(&mut self, f: &Func, values: Vec<Option<Val>>) -> Res<Val> {
        let mut nodes = Vec::new();
        let mut scope = HashMap::new();
        for (p, v) in f.params.iter().zip(values) {
            let (v, ty) = self.param(f, p, v)?;
            // Something fixed can go by a second name. A value of the caller can too, as long as this
            // runs on every bar: otherwise the past of the parameter is one of its own.
            let fixed = matches!(v.node, Node::Const(_) | Node::Input(_) | Node::Picked(_));
            let steady = matches!(v.node, Node::Var(_) | Node::Price(_)) && self.deep == 0;
            let b = if (fixed || steady) && !f.changed.contains(&p.name) {
                Bind::Alias(Val { ty, ..v })
            } else {
                let slot = self.slot();
                nodes.push(Node::Set(slot, Box::new(v.node)));
                Bind::Slot(slot, ty)
            };
            scope.insert(p.name.clone(), b);
        }
        self.locals.push(scope);
        let first = nodes.len();
        let made = self.stmts(&f.body, &mut nodes)?;
        if first == 0
            && nodes.len() <= 1
            && f.body.len() == 1
            && matches!(f.body[0].kind, St::Do(_))
        {
            return Ok(made);
        }
        Ok(Val::series(Node::Block(nodes), made.ty))
    }

    /// `object.name()`
    fn method(&mut self, of: Val, name: &Name, args: Vec<(Option<Name>, Val)>) -> Res<Val> {
        let ty = of.ty.clone();
        let mut all = vec![(None, of)];
        all.extend(args);
        let mut best: Option<(u32, usize, Rc<Func>)> = None;
        for unit in PRELUDE + 1..self.units.len() {
            let funcs = self.units[unit]
                .funcs
                .get(name)
                .cloned()
                .unwrap_or_default();
            for f in funcs.iter().filter(|f| f.method) {
                if self.runs(f) {
                    continue;
                }
                let score = self.suits(unit, f, &all)?;
                if score > 0 && best.as_ref().is_none_or(|b| score > b.0) {
                    best = Some((score, unit, f.clone()));
                }
            }
        }
        if let Some((_, unit, f)) = best {
            return self.inline(unit, &f, all);
        }
        match ty.space() {
            _ if matches!(ty, Ty::Rec(id) if id >= FIRST_OWN) && &**name == "copy" => {
                self.builtin("__copy", all)
            }
            Some(space) if !names::sigs(&format!("{space}.{name}")).is_empty() => {
                self.builtin(&format!("{space}.{name}"), all)
            }
            None if matches!(ty, Ty::Any | Ty::Na) => {
                if all.iter().any(|(n, _)| n.is_some()) {
                    return self.fail(format!(
                        "The type of the object before .{name}() is not clear"
                    ));
                }
                let site = self.site();
                let nodes = all.into_iter().map(|(_, v)| v.node).collect();
                Ok(Val::series(
                    Node::Method(name.clone(), site, nodes),
                    Ty::Any,
                ))
            }
            _ => self.fail(format!("A {} has no method called {name}()", ty.name())),
        }
    }

    fn site(&mut self) -> u32 {
        self.sites += 1;
        self.sites - 1
    }

    /// A function that comes with the language. Nothing when there is none with this name.
    fn known(
        &mut self,
        path: &str,
        types: &[TypeRef],
        args: &[Arg],
        name: Option<&Name>,
    ) -> Res<Option<Val>> {
        if let Some(v) = self.special(path, args, name)? {
            return Ok(Some(v));
        }
        if names::sigs(path).is_empty() && self.prelude_name(path).is_none() {
            return Ok(None);
        }
        let values = self.args(args)?;
        let mut v = self.builtin(path, values)?;
        if !types.is_empty() {
            let of = types
                .iter()
                .map(|t| self.ty_of(t))
                .collect::<Res<Vec<_>>>()?;
            v.ty = match (path, &of[..]) {
                ("array.new", [x]) => Ty::List(Box::new(x.clone())),
                ("matrix.new", [x]) => Ty::Grid(Box::new(x.clone())),
                ("map.new", [k, x]) => Ty::Dict(Box::new(k.clone()), Box::new(x.clone())),
                _ => return self.fail(format!("{path}() does not take a type like this")),
            };
        }
        Ok(Some(v))
    }

    /// Calls that need more than their values.
    fn special(&mut self, path: &str, args: &[Arg], name: Option<&Name>) -> Res<Option<Val>> {
        if let Some(v) = self.page(path, args, name)? {
            return Ok(Some(v));
        }
        Ok(Some(match path {
            "request.security" | "request.security_lower_tf" => {
                self.request(path.ends_with("tf"), args)?
            }
            _ if path.starts_with("request.") => {
                self.note(format!("This script asks for data that Wickit does not have ({path}), so that part stays empty."));
                Val::known(V::Na, Ty::Any)
            }
            // `line(na)`: only says which kind of nothing it is.
            "line" | "label" | "box" | "table" | "linefill" | "polyline" if args.len() == 1 => {
                let v = self.expr(&args[0].value)?;
                Val {
                    ty: Ty::built_in(path).unwrap_or(Ty::Any),
                    ..v
                }
            }
            "offset" if self.version() <= 4 && args.len() == 2 => {
                let (of, n) = (self.expr(&args[0].value)?, self.expr(&args[1].value)?);
                self.back(of, n)
            }
            "max_bars_back" => Val::nothing(),
            "alert" => {
                self.alert_output();
                return Ok(None);
            }
            _ => return Ok(None),
        }))
    }

    /// Arguments in the order of `params`, found by place or by name.
    pub fn arrange<'a>(
        &mut self,
        path: &str,
        params: &[&str],
        args: &'a [Arg],
    ) -> Vec<Option<&'a Expr>> {
        let mut out = vec![None; params.len()];
        for (i, a) in args.iter().enumerate() {
            let place = match &a.name {
                Some(n) => params.iter().position(|p| p.split('|').any(|p| *p == **n)),
                None => Some(i).filter(|i| *i < params.len()),
            };
            match (place, &a.name) {
                (Some(p), _) => out[p] = Some(&a.value),
                (None, Some(n)) => self.note(format!(
                    "{path}() has a setting called {n} that is not used here."
                )),
                (None, None) => {}
            }
        }
        out
    }

    fn request(&mut self, lower: bool, args: &[Arg]) -> Res<Val> {
        let params = [
            "symbol",
            "timeframe|resolution",
            "expression",
            "gaps",
            "lookahead",
        ];
        let mut args = self.arrange("request.security", &params, args);
        if lower {
            args.truncate(3);
            args.extend([None, None]);
            self.note("This script looks inside the bars at a shorter timeframe. It gets the chart's own bars instead.");
        }
        let [Some(symbol), Some(timeframe), Some(value), gaps, ahead] = args[..] else {
            return self.fail("request.security() needs a symbol, a timeframe and a value");
        };
        self.settles = true;
        let id = self.asks;
        self.asks += 1;
        let (symbol, timeframe) = (self.expr(symbol)?, self.expr(timeframe)?);
        let settled = is_settled(value);
        let value = self.expr(value)?;
        let or = |v: Option<Val>, other: bool| v.map_or(Node::Const(V::Bool(other)), |v| v.node);
        let gaps = gaps.map(|e| self.expr(e)).transpose()?;
        let ahead = ahead.map(|e| self.expr(e)).transpose()?;
        let size = match &value.ty {
            Ty::Tuple(t) => t.len(),
            _ => 1,
        };
        let ty = value.ty.clone();
        let ask = Ask {
            id,
            symbol: symbol.node,
            timeframe: timeframe.node,
            value: value.node,
            gaps: or(gaps, false),
            // Versions 1 and 2 looked ahead unless told otherwise.
            ahead: or(ahead, self.version() <= 2),
            settled,
            size,
        };
        let made = Val::series(Node::Ask(Box::new(ask)), ty);
        if !lower {
            return Ok(made);
        }
        // One bar inside each bar: the bar itself.
        match made.ty.clone() {
            Ty::Tuple(types) => {
                let slot = self.slot();
                let slots: Vec<u32> = types.iter().map(|_| self.slot()).collect();
                let mut lists = Vec::new();
                for (s, t) in slots.iter().zip(types) {
                    lists.push(
                        self.builtin("array.from", vec![(None, Val::series(Node::Var(*s), t))])?,
                    );
                }
                let ty = Ty::Tuple(lists.iter().map(|l| l.ty.clone()).collect());
                let body = vec![
                    Node::Set(slot, Box::new(made.node)),
                    Node::Untuple(slots, Box::new(Node::Var(slot))),
                    Node::Tuple(lists.into_iter().map(|l| l.node).collect()),
                ];
                Ok(Val::series(Node::Block(body), ty))
            }
            _ => self.builtin("array.from", vec![(None, made)]),
        }
    }

    /// Calls a built-in function with values that are ready.
    pub fn builtin(&mut self, path: &str, args: Vec<(Option<Name>, Val)>) -> Res<Val> {
        if let Some(n) = self.prelude_name(path) {
            let funcs = self.units[PRELUDE].funcs[&n].clone();
            return self.own(PRELUDE, &funcs, args, path);
        }
        const UNSETTLED: [&str; 12] = [
            "barstate.islast",
            "barstate.ishistory",
            "barstate.isrealtime",
            "barstate.isnew",
            "barstate.isconfirmed",
            "barstate.islastconfirmedhistory",
            "timenow",
            "last_bar_index",
            "last_bar_time",
            "chart.left_visible_bar_time",
            "chart.right_visible_bar_time",
            "alert",
        ];
        self.settles |= UNSETTLED.contains(&path);
        let mut best: Option<(u32, &'static names::Sig, Vec<Option<usize>>)> = None;
        'sigs: for sig in names::sigs(path) {
            let mut places = vec![None; sig.params.len()];
            let mut more = Vec::new();
            let mut score = 1;
            for (i, (name, v)) in args.iter().enumerate() {
                let many = sig.params.last().is_some_and(|p| p.many)
                    && i + 1 >= sig.params.len()
                    && name.is_none();
                let place = match name {
                    Some(n) => sig.params.iter().position(|p| p.is(n)),
                    None if many => Some(sig.params.len() - 1),
                    None => Some(i).filter(|i| *i < sig.params.len()),
                };
                let Some(place) = place else { continue 'sigs };
                if let Some(hint) = sig.params[place].hint {
                    let fit = v.ty.hinted(hint);
                    if fit == 0 {
                        continue 'sigs;
                    }
                    score += u32::from(fit);
                } else {
                    score += 2;
                }
                if places[place].is_some() && many {
                    more.push(Some(i));
                } else {
                    places[place] = Some(i);
                }
            }
            if sig
                .params
                .iter()
                .zip(&places)
                .any(|(p, given)| given.is_none() && !p.optional)
            {
                continue;
            }
            places.extend(more);
            if best.as_ref().is_none_or(|b| score > b.0) {
                best = Some((score, sig, places));
            }
        }
        let Some((_, sig, places)) = best else {
            // A setting that this function does not know must not stop the script.
            let known = |n: &Name| {
                names::sigs(path)
                    .iter()
                    .any(|s| s.params.iter().any(|p| p.is(n)))
            };
            let strange = args
                .iter()
                .find_map(|(n, _)| n.clone().filter(|n| !known(n)));
            if let Some(n) = strange {
                self.note(format!(
                    "{path}() has a setting called {n} that is not used here."
                ));
                let args = args
                    .into_iter()
                    .filter(|(name, _)| name.as_ref() != Some(&n))
                    .collect();
                return self.builtin(path, args);
            }
            let kinds: Vec<&str> = args.iter().map(|(_, v)| v.ty.name()).collect();
            return self.fail(format!(
                "{path}() does not take these arguments ({})",
                kinds.join(", ")
            ));
        };
        let types: Vec<Ty> = places
            .iter()
            .map(|p| p.map_or(Ty::Void, |i| args[i].1.ty.clone()))
            .collect();
        let level = args
            .iter()
            .map(|(_, v)| v.level)
            .max()
            .unwrap_or(Level::Const);
        let mut nodes: Vec<Node> = vec![Node::Const(V::Void); places.len()];
        let mut values: Vec<Option<Val>> = args.into_iter().map(|(_, v)| Some(v)).collect();
        for (node, place) in nodes.iter_mut().zip(&places) {
            if let Some(i) = place {
                *node = values[*i].take().expect("each argument has one place").node;
            }
        }
        let ty = Ty::result(sig.result, &types);
        let site = if sig.keeps { self.site() } else { NONE };
        let node = if path.starts_with("str.") {
            Node::Texts(sig.native, site, nodes.into())
        } else {
            Node::Call(sig.native, site, nodes.into())
        };
        if sig.pure {
            Ok(self.fold(node, ty, level))
        } else if sig.steady {
            Ok(Val { node, ty, level })
        } else {
            Ok(Val::series(node, ty))
        }
    }
}

fn blank() -> Arc<Program> {
    static BLANK: OnceLock<Arc<Program>> = OnceLock::new();
    Arc::clone(BLANK.get_or_init(|| Arc::new(Program::blank())))
}

/// A whole number where a fraction is wanted.
fn cast(v: Val, ty: &Ty) -> Val {
    match (&v.node, ty) {
        (Node::Const(V::Int(n)), Ty::Float) => Val::known(V::Num(*n as f64), Ty::Float),
        (_, Ty::Any) => v,
        _ => Val {
            ty: if v.ty == Ty::Na || v.ty == Ty::Any {
                ty.clone()
            } else {
                v.ty.clone()
            },
            ..v
        },
    }
}

/// Literals and what can be made of them.
fn is_plain(e: &Expr, known: &HashMap<Name, Bind>) -> bool {
    match &e.kind {
        Ex::Int(_) | Ex::Num(_) | Ex::Text(_) | Ex::Color(_) => true,
        Ex::Name(n) => known.contains_key(n) || &**n == "na",
        Ex::Member(..) => Compiler::path(e).is_some_and(|p| names::constant(&p, 6).is_some()),
        Ex::Un(_, x) => is_plain(x, known),
        Ex::Bin(_, a, b) => is_plain(a, known) && is_plain(b, known),
        Ex::Choose(all) => all.iter().all(|x| is_plain(x, known)),
        Ex::Call { f, args, .. } => {
            let pure =
                |p: String| !names::sigs(&p).is_empty() && names::sigs(&p).iter().all(|s| s.pure);
            Compiler::path(f).is_some_and(pure) && args.iter().all(|a| is_plain(&a.value, known))
        }
        _ => false,
    }
}

/// A value of a bar that is over: `close[1]`, or several of them.
fn is_settled(e: &Expr) -> bool {
    match &e.kind {
        Ex::Back(_, n) => !matches!(n.kind, Ex::Int(..=0)),
        Ex::Tuple(all) => all.iter().all(is_settled),
        Ex::Bin(_, a, b) => is_settled(a) && is_settled(b),
        Ex::Un(_, x) => is_settled(x),
        Ex::Int(_) | Ex::Num(_) | Ex::Text(_) | Ex::Color(_) => true,
        _ => false,
    }
}

fn mentions(e: &Expr, name: &str) -> bool {
    match &e.kind {
        Ex::Name(n) => &**n == name,
        Ex::Member(x, _) | Ex::Un(_, x) => mentions(x, name),
        Ex::Back(a, b) | Ex::Bin(_, a, b) => mentions(a, name) || mentions(b, name),
        Ex::Call { args, .. } => args.iter().any(|a| mentions(&a.value, name)),
        Ex::Choose(all) => all.iter().any(|x| mentions(x, name)),
        Ex::Tuple(all) => all.iter().any(|x| mentions(x, name)),
        _ => false,
    }
}
