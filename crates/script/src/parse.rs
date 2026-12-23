//! Tokens to a tree. Nothing is looked up here: names and types are the compiler's business.

use std::{collections::HashSet, rc::Rc, sync::Arc};

use crate::{
    Problem,
    lex::{Tok, Token},
};

pub type Name = Arc<str>;

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: Ex,
    pub line: u32,
}

#[derive(Debug, Clone)]
pub enum Ex {
    Int(i64),
    Num(f64),
    Text(Name),
    Color(u32),
    Name(Name),
    Member(Box<Expr>, Name),
    /// `x[n]`
    Back(Box<Expr>, Box<Expr>),
    Call {
        f: Box<Expr>,
        /// `array.new<float>`
        types: Vec<TypeRef>,
        args: Vec<Arg>,
    },
    Un(&'static str, Box<Expr>),
    Bin(&'static str, Box<Expr>, Box<Expr>),
    Choose(Box<[Expr; 3]>),
    Tuple(Vec<Expr>),
    If(Vec<(Expr, Block)>, Option<Block>),
    Switch(Option<Box<Expr>>, Vec<(Option<Expr>, Block)>),
    For {
        name: Name,
        from: Box<Expr>,
        to: Box<Expr>,
        by: Option<Box<Expr>>,
        body: Block,
    },
    Each {
        index: Option<Name>,
        name: Name,
        list: Box<Expr>,
        body: Block,
    },
    While(Box<Expr>, Block),
    Once(Box<Expr>, Block),
}

#[derive(Debug, Clone)]
pub struct Arg {
    pub name: Option<Name>,
    pub value: Expr,
}

pub type Block = Rc<Vec<Stmt>>;

#[derive(Debug, Clone)]
pub struct Stmt {
    pub kind: St,
    pub line: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Starts anew on every bar.
    Fresh,
    /// `var`: keeps its value from bar to bar.
    Kept,
    /// `varip`: also within a bar.
    Live,
}

#[derive(Debug, Clone)]
pub enum St {
    Let {
        mode: Mode,
        ty: Option<TypeRef>,
        name: Name,
        value: Expr,
    },
    Untuple(Vec<Name>, Expr),
    Set {
        target: Expr,
        /// Empty for `:=`, otherwise the sign before the `=`.
        op: &'static str,
        value: Expr,
    },
    Do(Expr),
    Break,
    Continue,
    Func(Rc<Func>),
    Type(Name, Vec<Param>),
    Enum(Name, Vec<(Name, Option<Name>)>),
    Import(Name, Name),
}

#[derive(Debug, Clone)]
pub struct Func {
    pub name: Name,
    pub method: bool,
    pub params: Vec<Param>,
    pub body: Block,
    /// Names that `:=` changes somewhere inside.
    pub changed: HashSet<Name>,
}

#[derive(Debug, Clone)]
pub struct Param {
    pub name: Name,
    pub ty: Option<TypeRef>,
    pub default: Option<Expr>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeRef {
    pub name: String,
    pub of: Vec<TypeRef>,
}

impl TypeRef {
    fn plain(name: String) -> Self {
        Self {
            name,
            of: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Module {
    pub body: Vec<Stmt>,
    /// Names that `:=` changes somewhere outside functions.
    pub changed: HashSet<Name>,
}

/// Deeper nesting than anyone writes; protects the stack from hostile input.
const DEEPEST: usize = 120;
/// The same for `a + b + c + …`, where every sign adds one more level.
const TALLEST: usize = 600;
const LONGEST_CHOICE: usize = 30;

pub fn module(tokens: Vec<Token>) -> Result<Module, Problem> {
    let mut p = Parser {
        tokens,
        at: 0,
        depth: 0,
        nesting: 0,
        tall: 0,
        changed: vec![HashSet::new()],
    };
    let mut body = Vec::new();
    while p.peek() != &Tok::End {
        p.line_of_statements(&mut body)?;
    }
    Ok(Module {
        body,
        changed: p.changed.pop().unwrap_or_default(),
    })
}

/// One part of a function's body.
pub enum Part<'a> {
    Stmt(&'a Stmt),
    Expr(&'a Expr),
}

/// Shows `see` everything in these statements.
pub fn walk<'a>(body: &'a [Stmt], see: &mut dyn FnMut(Part<'a>)) {
    for s in body {
        see(Part::Stmt(s));
        match &s.kind {
            St::Let { value: e, .. } | St::Untuple(_, e) | St::Do(e) => walk_expr(e, see),
            St::Set { target, value, .. } => {
                walk_expr(target, see);
                walk_expr(value, see);
            }
            St::Break
            | St::Continue
            | St::Func(_)
            | St::Type(..)
            | St::Enum(..)
            | St::Import(..) => {}
        }
    }
}

fn walk_expr<'a>(e: &'a Expr, see: &mut dyn FnMut(Part<'a>)) {
    see(Part::Expr(e));
    match &e.kind {
        Ex::Int(_) | Ex::Num(_) | Ex::Text(_) | Ex::Color(_) | Ex::Name(_) => {}
        Ex::Member(x, _) | Ex::Un(_, x) => walk_expr(x, see),
        Ex::Back(a, b) | Ex::Bin(_, a, b) => {
            walk_expr(a, see);
            walk_expr(b, see);
        }
        Ex::Call { f, args, .. } => {
            walk_expr(f, see);
            args.iter().for_each(|a| walk_expr(&a.value, see));
        }
        Ex::Choose(all) => all.iter().for_each(|x| walk_expr(x, see)),
        Ex::Tuple(all) => all.iter().for_each(|x| walk_expr(x, see)),
        Ex::If(arms, rest) => {
            for (test, body) in arms {
                walk_expr(test, see);
                walk(body, see);
            }
            rest.iter().for_each(|b| walk(b, see));
        }
        Ex::Switch(subject, arms) => {
            subject.iter().for_each(|x| walk_expr(x, see));
            for (test, body) in arms {
                test.iter().for_each(|x| walk_expr(x, see));
                walk(body, see);
            }
        }
        Ex::For {
            from, to, by, body, ..
        } => {
            [Some(from), Some(to), by.as_ref()]
                .into_iter()
                .flatten()
                .for_each(|x| walk_expr(x, see));
            walk(body, see);
        }
        Ex::Each { list, body, .. } => {
            walk_expr(list, see);
            walk(body, see);
        }
        Ex::While(test, body) | Ex::Once(test, body) => {
            walk_expr(test, see);
            walk(body, see);
        }
    }
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    /// Depth of the statement being read.
    depth: u32,
    nesting: usize,
    /// Levels in the part being read, up to here.
    tall: usize,
    changed: Vec<HashSet<Name>>,
}

const QUALIFIERS: [&str; 4] = ["series", "simple", "input", "const"];

impl Parser {
    fn peek(&self) -> &Tok {
        self.ahead(0)
    }

    fn ahead(&self, n: usize) -> &Tok {
        self.tokens.get(self.at + n).map_or(&Tok::End, |t| &t.tok)
    }

    fn line(&self) -> u32 {
        self.tokens
            .get(self.at.min(self.tokens.len() - 1))
            .map_or(1, |t| t.line)
    }

    fn is(&self, op: &str) -> bool {
        matches!(self.peek(), Tok::Op(o) if *o == op)
    }

    fn word(&self, w: &str) -> bool {
        matches!(self.peek(), Tok::Name(n) if &**n == w)
    }

    fn eat(&mut self, op: &str) -> bool {
        let yes = self.is(op);
        self.at += usize::from(yes);
        yes
    }

    fn eat_word(&mut self, w: &str) -> bool {
        let yes = self.word(w);
        self.at += usize::from(yes);
        yes
    }

    fn fail<T>(&self, why: impl Into<String>) -> Result<T, Problem> {
        Err(Problem::at(self.line(), why))
    }

    fn need(&mut self, op: &str) -> Result<(), Problem> {
        if self.eat(op) {
            return Ok(());
        }
        let found = self.shown();
        self.fail(format!("Expected “{op}” but found {found}"))
    }

    /// Something after a value inside of brackets that neither goes on nor ends them. When that
    /// stands on a later line, the mistake is on the one before.
    fn open_end<T>(&self, close: &str) -> Result<T, Problem> {
        let before = self.at.checked_sub(1).map_or(1, |k| self.tokens[k].line);
        if before < self.line() || matches!(self.peek(), Tok::Line(_) | Tok::End) {
            return Err(Problem::at(before, format!("A “{close}” is missing here")));
        }
        let found = self.shown();
        self.fail(format!("Expected “,” or “{close}” but found {found}"))
    }

    fn shown(&self) -> String {
        match self.peek() {
            Tok::Name(n) => format!("“{n}”"),
            Tok::Op(o) => format!("“{o}”"),
            Tok::Int(n) => n.to_string(),
            Tok::Num(n) => n.to_string(),
            Tok::Text(_) => "a text".into(),
            Tok::Color(_) => "a color".into(),
            Tok::Line(_) | Tok::End => "the end of the line".into(),
        }
    }

    fn name(&mut self) -> Result<Name, Problem> {
        if let Tok::Name(n) = self.peek() {
            let n = n.clone();
            self.at += 1;
            return Ok(n);
        }
        let found = self.shown();
        self.fail(format!("Expected a name but found {found}"))
    }

    /// One line, which may hold several statements with commas between them.
    fn line_of_statements(&mut self, out: &mut Vec<Stmt>) -> Result<(), Problem> {
        if let Tok::Line(depth) = self.peek() {
            self.depth = *depth;
            self.at += 1;
        }
        if matches!(self.peek(), Tok::Line(_) | Tok::End) {
            return Ok(());
        }
        loop {
            let line = self.line();
            let kind = self.statement()?;
            out.push(Stmt { kind, line });
            // A comma may also end the line.
            if !self.eat(",") || matches!(self.peek(), Tok::Line(_) | Tok::End) {
                break;
            }
        }
        if matches!(self.peek(), Tok::Line(_) | Tok::End) {
            return Ok(());
        }
        let found = self.shown();
        self.fail(format!("Did not expect {found} here"))
    }

    /// One more level on top of what was read last.
    fn taller(&mut self) -> Result<(), Problem> {
        self.tall += 1;
        if self.tall > TALLEST {
            return self.fail("This part of the code is too long. Split it into several lines");
        }
        Ok(())
    }

    /// The lines under a header, or the rest of its own line.
    fn block(&mut self) -> Result<Block, Problem> {
        self.nesting += 1;
        if self.nesting > DEEPEST {
            return self.fail("The code is nested too deeply");
        }
        let outer = self.depth;
        let before = std::mem::take(&mut self.tall);
        let mut body = Vec::new();
        match *self.peek() {
            Tok::Line(depth) if depth > outer => {
                while matches!(*self.peek(), Tok::Line(d) if d >= depth) {
                    self.line_of_statements(&mut body)?;
                }
            }
            Tok::Line(_) | Tok::End => return self.fail("Expected an indented line here"),
            _ => loop {
                let line = self.line();
                let kind = self.statement()?;
                body.push(Stmt { kind, line });
                if !self.eat(",") || matches!(self.peek(), Tok::Line(_) | Tok::End) {
                    break;
                }
            },
        }
        self.depth = outer;
        self.nesting -= 1;
        self.taller()?;
        self.tall = self.tall.max(before);
        Ok(Rc::new(body))
    }

    fn statement(&mut self) -> Result<St, Problem> {
        if let Tok::Name(word) = self.peek().clone() {
            let next = self.ahead(1).clone();
            let named = matches!(next, Tok::Name(_));
            match &*word {
                "break" if !matches!(next, Tok::Op(_)) => {
                    self.at += 1;
                    return Ok(St::Break);
                }
                "continue" if !matches!(next, Tok::Op(_)) => {
                    self.at += 1;
                    return Ok(St::Continue);
                }
                "import" if named => return self.import(),
                "export" if named => {
                    self.at += 1;
                    return self.statement();
                }
                "type" if named && matches!(self.ahead(2), Tok::Line(_)) => return self.record(),
                "enum" if named && matches!(self.ahead(2), Tok::Line(_)) => return self.choices(),
                "method" if named && matches!(self.ahead(2), Tok::Op("(")) => {
                    self.at += 1;
                    return self.function(true);
                }
                _ => {}
            }
            if self.is_function() {
                return self.function(false);
            }
        }
        if self.is("[")
            && let Some(names) = self.tuple_names()
        {
            let value = self.expr()?;
            return Ok(St::Untuple(names, value));
        }
        if let Some((mode, ty, name)) = self.declaration() {
            let value = self.expr()?;
            return Ok(St::Let {
                mode,
                ty,
                name,
                value,
            });
        }
        let target = self.expr()?;
        for (sign, op) in [
            (":=", ""),
            ("+=", "+"),
            ("-=", "-"),
            ("*=", "*"),
            ("/=", "/"),
            ("%=", "%"),
        ] {
            if self.eat(sign) {
                if let Ex::Name(n) = &target.kind {
                    for set in &mut self.changed {
                        set.insert(n.clone());
                    }
                }
                let value = self.expr()?;
                return Ok(St::Set { target, op, value });
            }
        }
        Ok(St::Do(target))
    }

    /// `[a, b] =`, or nothing when the bracket is a plain tuple.
    fn tuple_names(&mut self) -> Option<Vec<Name>> {
        let start = self.at;
        self.at += 1;
        let mut names = Vec::new();
        while let Tok::Name(n) = self.peek() {
            names.push(n.clone());
            self.at += 1;
            if !self.eat(",") {
                break;
            }
        }
        if !names.is_empty() && self.eat("]") && self.eat("=") {
            return Some(names);
        }
        self.at = start;
        None
    }

    /// `var float x =` and all shorter forms. Moves only when it is one.
    fn declaration(&mut self) -> Option<(Mode, Option<TypeRef>, Name)> {
        let start = self.at;
        let found = self.try_declaration();
        if found.is_none() {
            self.at = start;
        }
        found
    }

    fn try_declaration(&mut self) -> Option<(Mode, Option<TypeRef>, Name)> {
        if matches!(self.peek(), Tok::Name(n) if matches!(&**n, "if" | "for" | "while" | "switch" | "once" | "not"))
        {
            return None;
        }
        let mut mode = Mode::Fresh;
        if matches!(self.ahead(1), Tok::Name(_)) {
            if self.eat_word("var") {
                mode = Mode::Kept;
            } else if self.eat_word("varip") {
                mode = Mode::Live;
            }
        }
        if let (Tok::Name(n), Tok::Op("=")) = (self.peek().clone(), self.ahead(1)) {
            self.at += 2;
            return Some((mode, None, n));
        }
        let ty = self.type_ref()?;
        let Tok::Name(name) = self.peek().clone() else {
            return None;
        };
        self.at += 1;
        self.eat("=").then_some((mode, ty.into(), name))
    }

    /// `series float`, `array<float>`, `float[]`, `lib.Pivot`. The answer without a name is "any".
    fn type_ref(&mut self) -> Option<TypeRef> {
        if self.nesting > DEEPEST {
            return None;
        }
        self.nesting += 1;
        let ty = self.type_parts();
        self.nesting -= 1;
        ty
    }

    fn type_parts(&mut self) -> Option<TypeRef> {
        while let Tok::Name(n) = self.peek() {
            // `series x` names no type; `float` may itself be a variable's name.
            if QUALIFIERS.contains(&&**n) && matches!(self.ahead(1), Tok::Name(_)) {
                self.at += 1;
                if matches!(self.ahead(1), Tok::Op("=" | "," | ")")) {
                    return Some(TypeRef::plain(String::new()));
                }
            } else {
                break;
            }
        }
        let Tok::Name(first) = self.peek().clone() else {
            return None;
        };
        self.at += 1;
        let mut name = first.to_string();
        while self.is(".") {
            let Tok::Name(part) = self.ahead(1).clone() else {
                return None;
            };
            self.at += 2;
            name = format!("{name}.{part}");
        }
        let mut ty = TypeRef::plain(name);
        if self.is("<") {
            self.at += 1;
            loop {
                ty.of.push(self.type_ref()?);
                if !self.eat(",") {
                    break;
                }
            }
            if !self.eat(">") {
                return None;
            }
        }
        let mut lists = 0;
        while self.is("[") && matches!(self.ahead(1), Tok::Op("]")) {
            lists += 1;
            if lists > DEEPEST {
                return None;
            }
            self.at += 2;
            ty = TypeRef {
                name: "array".into(),
                of: vec![ty],
            };
        }
        Some(ty)
    }

    /// Whether `name(...) =>` starts here.
    fn is_function(&self) -> bool {
        if !matches!(self.ahead(1), Tok::Op("(")) {
            return false;
        }
        let mut open = 0;
        for i in 1.. {
            match self.ahead(i) {
                Tok::Op("(" | "[") => open += 1,
                Tok::Op(")" | "]") => {
                    open -= 1;
                    if open == 0 {
                        return matches!(self.ahead(i + 1), Tok::Op("=>"));
                    }
                }
                Tok::Line(_) | Tok::End => return false,
                _ => {}
            }
        }
        false
    }

    fn function(&mut self, method: bool) -> Result<St, Problem> {
        let name = self.name()?;
        self.need("(")?;
        let mut params = Vec::new();
        while !self.eat(")") {
            let start = self.at;
            let mut ty = self.type_ref();
            if ty.is_none() || !matches!(self.peek(), Tok::Name(_)) {
                self.at = start;
                ty = None;
            }
            let name = self.name()?;
            let default = if self.eat("=") {
                Some(self.expr()?)
            } else {
                None
            };
            params.push(Param { name, ty, default });
            if !self.is(")") {
                self.need(",")?;
            }
        }
        self.need("=>")?;
        self.changed.push(HashSet::new());
        let body = self.block()?;
        let changed = self.changed.pop().unwrap_or_default();
        Ok(St::Func(Rc::new(Func {
            name,
            method,
            params,
            body,
            changed,
        })))
    }

    fn import(&mut self) -> Result<St, Problem> {
        self.at += 1;
        let mut path = self.name()?.to_string();
        while self.eat("-") {
            // Names of authors may have dashes.
            path = format!("{path}-{}", self.name()?);
        }
        let mut last = path.clone();
        while self.eat("/") {
            let part = match self.peek() {
                Tok::Int(n) => n.to_string(),
                Tok::Name(n) => n.to_string(),
                _ => return self.fail("Expected a library such as TradingView/ta/7"),
            };
            if self.peek_is_name() {
                last.clone_from(&part);
            }
            self.at += 1;
            path = format!("{path}/{part}");
        }
        let alias = if self.eat_word("as") {
            self.name()?
        } else {
            last.into()
        };
        Ok(St::Import(path.into(), alias))
    }

    fn peek_is_name(&self) -> bool {
        matches!(self.peek(), Tok::Name(_))
    }

    /// The indented lines below `type X` or `enum X`.
    fn members<T>(
        &mut self,
        mut read: impl FnMut(&mut Self) -> Result<T, Problem>,
    ) -> Result<Vec<T>, Problem> {
        let mut all = Vec::new();
        while matches!(*self.peek(), Tok::Line(d) if d > self.depth) {
            self.at += 1;
            all.push(read(self)?);
        }
        Ok(all)
    }

    fn record(&mut self) -> Result<St, Problem> {
        self.at += 1;
        let name = self.name()?;
        let fields = self.members(|p| {
            if matches!(p.ahead(1), Tok::Name(_)) && !p.eat_word("varip") {
                p.eat_word("var");
            }
            let Some(ty) = p.type_ref() else {
                return p.fail("Expected a type and a name");
            };
            let name = p.name()?;
            let default = if p.eat("=") { Some(p.expr()?) } else { None };
            Ok(Param {
                name,
                ty: Some(ty),
                default,
            })
        })?;
        Ok(St::Type(name, fields))
    }

    fn choices(&mut self) -> Result<St, Problem> {
        self.at += 1;
        let name = self.name()?;
        let items = self.members(|p| {
            let name = p.name()?;
            let title = if p.eat("=") {
                match p.peek().clone() {
                    Tok::Text(t) => {
                        p.at += 1;
                        Some(t)
                    }
                    _ => return p.fail("Expected a title in quotes"),
                }
            } else {
                None
            };
            Ok((name, title))
        })?;
        Ok(St::Enum(name, items))
    }

    // Expressions, loosest first.

    fn expr(&mut self) -> Result<Expr, Problem> {
        self.nesting += 1;
        if self.nesting > DEEPEST {
            return self.fail("The code is nested too deeply");
        }
        let before = std::mem::take(&mut self.tall);
        let line = self.line();
        let mut last = self.binary(0)?;
        let mut arms = Vec::new();
        while self.eat("?") {
            let yes = self.expr()?;
            self.need(":")?;
            arms.push((last, yes));
            last = self.binary(0)?;
        }
        let done = if arms.len() > LONGEST_CHOICE {
            // Hundreds of `a ? b : c ? d : …` one in the other would be too deep.
            let alone = |e: Expr| {
                Rc::new(vec![Stmt {
                    line: e.line,
                    kind: St::Do(e),
                }])
            };
            let mut all: Vec<_> = arms
                .into_iter()
                .map(|(test, yes)| (Some(test), alone(yes)))
                .collect();
            all.push((None, alone(last)));
            Expr {
                kind: Ex::Switch(None, all),
                line,
            }
        } else {
            arms.into_iter().rev().fold(last, |no, (test, yes)| Expr {
                kind: Ex::Choose(Box::new([test, yes, no])),
                line,
            })
        };
        self.nesting -= 1;
        self.taller()?;
        self.tall = self.tall.max(before);
        Ok(done)
    }

    fn binary(&mut self, level: usize) -> Result<Expr, Problem> {
        const LEVELS: [&[&str]; 6] = [
            &["or"],
            &["and"],
            &["==", "!="],
            &["<", ">", "<=", ">="],
            &["+", "-"],
            &["*", "/", "%"],
        ];
        let before = std::mem::take(&mut self.tall);
        let Some(ops) = LEVELS.get(level) else {
            let one = self.unary()?;
            self.tall = self.tall.max(before);
            return Ok(one);
        };
        let mut left = self.binary(level + 1)?;
        loop {
            let line = self.line();
            let found = ops.iter().find(|op| self.is(op) || self.word(op));
            let Some(op) = found else {
                self.tall = self.tall.max(before);
                return Ok(left);
            };
            self.at += 1;
            let right = self.binary(level + 1)?;
            self.taller()?;
            left = Expr {
                kind: Ex::Bin(op, Box::new(left), Box::new(right)),
                line,
            };
        }
    }

    fn unary(&mut self) -> Result<Expr, Problem> {
        let line = self.line();
        for op in ["-", "+", "not"] {
            if self.is(op) || self.word(op) {
                self.at += 1;
                self.nesting += 1;
                if self.nesting > DEEPEST {
                    return self.fail("The code is nested too deeply");
                }
                let inner = self.unary()?;
                self.nesting -= 1;
                return Ok(Expr {
                    kind: Ex::Un(op, Box::new(inner)),
                    line,
                });
            }
        }
        self.postfix()
    }

    fn postfix(&mut self) -> Result<Expr, Problem> {
        let mut e = self.primary()?;
        loop {
            let line = self.line();
            let kind = if self.is(".") {
                self.at += 1;
                Ex::Member(Box::new(e), self.name()?)
            } else if self.is("(") {
                Ex::Call {
                    f: Box::new(e),
                    types: Vec::new(),
                    args: self.args()?,
                }
            } else if self.is("[") {
                self.at += 1;
                let n = self.expr()?;
                self.need("]")?;
                Ex::Back(Box::new(e), Box::new(n))
            } else if self.is("<") && matches!(e.kind, Ex::Member(..)) {
                let Some(types) = self.type_args() else {
                    return Ok(e);
                };
                Ex::Call {
                    f: Box::new(e),
                    types,
                    args: self.args()?,
                }
            } else {
                return Ok(e);
            };
            self.taller()?;
            e = Expr { kind, line };
        }
    }

    /// `<float>` right before a call. A comparison looks the same up to the bracket.
    fn type_args(&mut self) -> Option<Vec<TypeRef>> {
        let start = self.at;
        self.at += 1;
        let mut types = Vec::new();
        while let Some(t) = self.type_ref() {
            types.push(t);
            if !self.eat(",") {
                break;
            }
        }
        if self.eat(">") && self.is("(") && !types.is_empty() {
            return Some(types);
        }
        self.at = start;
        None
    }

    fn args(&mut self) -> Result<Vec<Arg>, Problem> {
        self.need("(")?;
        let mut args = Vec::new();
        while !self.eat(")") {
            let name = match (self.peek().clone(), self.ahead(1)) {
                (Tok::Name(n), Tok::Op("=")) => {
                    self.at += 2;
                    Some(n)
                }
                _ => None,
            };
            let value = self.expr()?;
            args.push(Arg { name, value });
            if !self.is(")") && !self.eat(",") {
                return self.open_end(")");
            }
        }
        Ok(args)
    }

    fn primary(&mut self) -> Result<Expr, Problem> {
        let line = self.line();
        let kind = match self.peek().clone() {
            Tok::Int(n) => Ex::Int(n),
            Tok::Num(n) => Ex::Num(n),
            Tok::Text(t) => Ex::Text(t),
            Tok::Color(c) => Ex::Color(c),
            Tok::Op("(") => {
                self.at += 1;
                let inner = self.expr()?;
                if !self.eat(")") {
                    return self.open_end(")");
                }
                return Ok(inner);
            }
            Tok::Op("[") => {
                self.at += 1;
                let mut items = Vec::new();
                while !self.eat("]") {
                    items.push(self.expr()?);
                    if !self.is("]") && !self.eat(",") {
                        return self.open_end("]");
                    }
                }
                return Ok(Expr {
                    kind: Ex::Tuple(items),
                    line,
                });
            }
            Tok::Name(n) => {
                let called = matches!(self.ahead(1), Tok::Op("=" | "." | ")" | "," | ":=" | "]"));
                self.at += 1;
                let kind = match &*n {
                    "if" if !called => self.choice()?,
                    "switch" if !called => self.switch()?,
                    "for" if !called => self.count()?,
                    "while" if !called => {
                        let test = self.expr()?;
                        Ex::While(Box::new(test), self.block()?)
                    }
                    "once" if !called && matches!(self.peek(), Tok::Name(_)) => {
                        let test = self.expr()?;
                        Ex::Once(Box::new(test), self.block()?)
                    }
                    _ => Ex::Name(n),
                };
                return Ok(Expr { kind, line });
            }
            _ => {
                let found = self.shown();
                return self.fail(format!("Expected a value but found {found}"));
            }
        };
        self.at += 1;
        Ok(Expr { kind, line })
    }

    fn choice(&mut self) -> Result<Ex, Problem> {
        let test = self.expr()?;
        let mut arms = vec![(test, self.block()?)];
        let mut other = None;
        while matches!(*self.peek(), Tok::Line(d) if d == self.depth)
            && matches!(self.ahead(1), Tok::Name(n) if &**n == "else")
        {
            self.at += 2;
            if self.eat_word("if") {
                let test = self.expr()?;
                arms.push((test, self.block()?));
            } else {
                other = Some(self.block()?);
                break;
            }
        }
        Ok(Ex::If(arms, other))
    }

    fn switch(&mut self) -> Result<Ex, Problem> {
        let subject = match self.peek() {
            Tok::Line(_) => None,
            _ => Some(Box::new(self.expr()?)),
        };
        let outer = self.depth;
        let mut arms = Vec::new();
        while let Tok::Line(d) = *self.peek() {
            if d <= outer {
                break;
            }
            self.at += 1;
            self.depth = d;
            let test = if self.is("=>") {
                None
            } else {
                Some(self.expr()?)
            };
            self.need("=>")?;
            arms.push((test, self.block()?));
        }
        self.depth = outer;
        Ok(Ex::Switch(subject, arms))
    }

    fn count(&mut self) -> Result<Ex, Problem> {
        if self.eat("[") {
            let index = self.name()?;
            self.need(",")?;
            let name = self.name()?;
            self.need("]")?;
            if !self.eat_word("in") {
                return self.fail("Expected in");
            }
            let list = Box::new(self.expr()?);
            let body = self.block()?;
            return Ok(Ex::Each {
                index: Some(index),
                name,
                list,
                body,
            });
        }
        // The counter may carry a type.
        if matches!(self.ahead(1), Tok::Name(n) if &**n != "in") {
            self.at += 1;
        }
        let name = self.name()?;
        if self.eat_word("in") {
            let list = Box::new(self.expr()?);
            let body = self.block()?;
            return Ok(Ex::Each {
                index: None,
                name,
                list,
                body,
            });
        }
        self.need("=")?;
        let from = Box::new(self.expr()?);
        if !self.eat_word("to") {
            return self.fail("Expected to");
        }
        let to = Box::new(self.expr()?);
        let by = if self.eat_word("by") {
            Some(Box::new(self.expr()?))
        } else {
            None
        };
        let body = self.block()?;
        Ok(Ex::For {
            name,
            from,
            to,
            by,
            body,
        })
    }
}
