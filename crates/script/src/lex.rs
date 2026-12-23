//! Text to tokens. A line that carries on the one before it is joined to it here, so the parser
//! only sees whole statements, each with the depth it is indented by.

use std::sync::Arc;

use crate::Problem;

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    /// A new statement, indented by this many steps of four.
    Line(u32),
    Name(Arc<str>),
    Int(i64),
    Num(f64),
    Text(Arc<str>),
    /// 0xRRGGBBAA
    Color(u32),
    Op(&'static str),
    End,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
}

/// What the comments say about the script.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Header {
    pub version: u8,
    pub author: String,
    pub licence: String,
}

/// Longest first, so that `:=` is not read as `:`.
const OPS: &[&str] = &[
    "=>", "==", "!=", "<=", ">=", ":=", "+=", "-=", "*=", "/=", "%=", "+", "-", "*", "/", "%", "<",
    ">", "=", "?", ":", ",", ".", "(", ")", "[", "]",
];

pub fn header(source: &str) -> Header {
    let mut found = Header::default();
    for line in source.lines() {
        let Some((_, note)) = line.split_once("//") else {
            continue;
        };
        let note = note.trim();
        if let Some(rest) = note.strip_prefix('@') {
            let rest = rest.trim_start();
            if let Some(rest) = rest.strip_prefix("version") {
                let digits: String = rest.chars().filter(char::is_ascii_digit).take(2).collect();
                found.version = digits.parse().unwrap_or(0);
            }
        } else if let (Some(name), true) = (note.strip_prefix('©'), found.author.is_empty()) {
            found.author = name.trim().chars().take(60).collect();
        }
        if found.licence.is_empty() {
            if note.contains("Mozilla Public License") {
                found.licence = "MPL 2.0".into();
            } else if let Some((_, tail)) = note.split_once("creativecommons.org/licenses/") {
                let kind = tail.split('/').next().unwrap_or("").to_uppercase();
                found.licence = format!("CC {kind} 4.0");
            } else if note.contains("MIT License") {
                found.licence = "MIT".into();
            }
        }
    }
    if found.version == 0 {
        found.version = 1;
    }
    found
}

pub fn tokens(source: &str) -> Result<Vec<Token>, Problem> {
    let text: Vec<char> = source
        .replace("\r\n", "\n")
        .replace(['\r', '\u{2028}'], "\n")
        .chars()
        .collect();
    let mut lexer = Lexer {
        text,
        at: 0,
        line: 1,
        open: 0,
        out: Vec::new(),
    };
    lexer.run()?;
    Ok(lexer.out)
}

struct Lexer {
    text: Vec<char>,
    at: usize,
    line: u32,
    /// Brackets that are open. Inside them, line breaks mean nothing.
    open: usize,
    out: Vec<Token>,
}

impl Lexer {
    fn peek(&self, ahead: usize) -> char {
        self.text.get(self.at + ahead).copied().unwrap_or('\0')
    }

    fn push(&mut self, tok: Tok) {
        self.out.push(Token {
            tok,
            line: self.line,
        });
    }

    fn fail<T>(&self, why: impl Into<String>) -> Result<T, Problem> {
        Err(Problem::at(self.line, why))
    }

    fn run(&mut self) -> Result<(), Problem> {
        self.margin();
        while self.at < self.text.len() {
            let c = self.peek(0);
            match c {
                '\n' => {
                    self.at += 1;
                    self.line += 1;
                    self.margin();
                }
                '/' if self.peek(1) == '/' => self.comment(),
                c if c.is_whitespace() || c == '\u{feff}' || c == '\u{200b}' => self.at += 1,
                '"' | '\'' => self.string(c)?,
                '#' => self.color()?,
                c if c.is_ascii_digit() || (c == '.' && self.peek(1).is_ascii_digit()) => {
                    self.number()?
                }
                c if c.is_alphabetic() || c == '_' => {
                    let from = self.at;
                    while self.peek(0).is_alphanumeric() || self.peek(0) == '_' {
                        self.at += 1;
                    }
                    let name: String = self.text[from..self.at].iter().collect();
                    self.push(Tok::Name(name.into()));
                }
                _ => self.op(c)?,
            }
        }
        self.push(Tok::Line(0));
        self.push(Tok::End);
        Ok(())
    }

    fn comment(&mut self) {
        while self.at < self.text.len() && self.peek(0) != '\n' {
            self.at += 1;
        }
    }

    /// Reads the space at the start of a line and decides whether a statement begins here.
    fn margin(&mut self) {
        let mut width = 0;
        loop {
            match self.peek(0) {
                ' ' | '\u{a0}' => width += 1,
                '\t' => width += 4,
                '\u{feff}' | '\u{200b}' => {}
                _ => break,
            }
            self.at += 1;
        }
        let blank =
            matches!(self.peek(0), '\n' | '\0') || (self.peek(0) == '/' && self.peek(1) == '/');
        if blank || self.open > 0 {
            return;
        }
        let begun = matches!(self.out.last(), Some(t) if !matches!(t.tok, Tok::Line(_)));
        // An operator at the end of a line, or at the start of this one, cannot stand alone.
        let hangs = match self.out.last().map(|t| &t.tok) {
            Some(Tok::Op(op)) => !matches!(*op, ")" | "]" | "=>" | ","),
            Some(Tok::Name(n)) => width > 0 && matches!(&**n, "and" | "or" | "not"),
            _ => false,
        };
        if begun && (width % 4 != 0 || (hangs && width > 0)) {
            return;
        }
        self.push(Tok::Line(width / 4));
    }

    fn op(&mut self, c: char) -> Result<(), Problem> {
        let here: String = self.text[self.at..].iter().take(2).collect();
        let Some(op) = OPS.iter().find(|op| here.starts_with(**op)) else {
            return self.fail(format!("The sign {c} is not part of the language"));
        };
        self.at += op.len();
        match *op {
            "(" | "[" => self.open += 1,
            ")" | "]" => self.open = self.open.saturating_sub(1),
            _ => {}
        }
        self.push(Tok::Op(op));
        Ok(())
    }

    fn color(&mut self) -> Result<(), Problem> {
        let hex: String = self.text[self.at + 1..]
            .iter()
            .take_while(|c| c.is_ascii_hexdigit())
            .take(9)
            .collect();
        let value = u32::from_str_radix(&hex, 16).ok();
        let packed = match (hex.len(), value) {
            (6, Some(v)) => v << 8 | 0xff,
            (8, Some(v)) => v,
            _ => return self.fail("A color needs six or eight digits, such as #2962ff"),
        };
        self.at += 1 + hex.len();
        self.push(Tok::Color(packed));
        Ok(())
    }

    fn number(&mut self) -> Result<(), Problem> {
        let mut digits = String::new();
        let mut whole = true;
        loop {
            match self.peek(0) {
                c if c.is_ascii_digit() => digits.push(c),
                '.' if whole && !self.peek(1).is_alphabetic() => {
                    digits.push('.');
                    whole = false;
                }
                'e' | 'E'
                    if self.peek(1).is_ascii_digit()
                        || (matches!(self.peek(1), '+' | '-') && self.peek(2).is_ascii_digit()) =>
                {
                    digits.push('e');
                    digits.push(self.peek(1));
                    self.at += 1;
                    whole = false;
                }
                _ => break,
            }
            self.at += 1;
        }
        let tok = match digits.parse::<i64>() {
            Ok(n) if whole => Tok::Int(n),
            _ => match digits.parse::<f64>() {
                Ok(x) => Tok::Num(x),
                Err(_) => return self.fail(format!("{digits} is not a number")),
            },
        };
        self.push(tok);
        Ok(())
    }

    fn string(&mut self, quote: char) -> Result<(), Problem> {
        let long = self.peek(1) == quote && self.peek(2) == quote;
        let line = self.line;
        self.at += if long { 3 } else { 1 };
        let mut text = String::new();
        loop {
            let c = self.peek(0);
            let wrapped = self.open > 0 || matches!(self.peek(1), ' ' | '\t' | '\n' | '\r');
            if self.at >= self.text.len() || (c == '\n' && !long && !wrapped) {
                return Err(Problem::at(line, "A text has no closing quote"));
            }
            if c == quote && (!long || (self.peek(1) == quote && self.peek(2) == quote)) {
                break;
            }
            self.at += 1;
            match c {
                '\\' => {
                    let next = self.peek(0);
                    self.at += 1;
                    match next {
                        'n' => text.push('\n'),
                        't' => text.push('\t'),
                        'r' => {}
                        '\n' => self.line += 1,
                        _ => text.push(next),
                    }
                }
                '\n' => {
                    self.line += 1;
                    if long {
                        text.push('\n');
                        continue;
                    }
                    while self.peek(0).is_whitespace() {
                        self.line += u32::from(self.peek(0) == '\n');
                        self.at += 1;
                    }
                    if !text.ends_with(' ') {
                        text.push(' ');
                    }
                }
                _ => text.push(c),
            }
        }
        self.at += if long { 3 } else { 1 };
        self.out.push(Token {
            tok: Tok::Text(text.into()),
            line,
        });
        Ok(())
    }
}
