//! Reads indicators written in Pine Script, versions 1 to 6, and runs them like Wickit's own ones.
//!
//! ```
//! use wickit_script::{Origin, Libraries, compile};
//! use wickit_indicators::Bar;
//! let source = "//@version=5\nindicator('Twice')\nplot(close * input.int(2, 'Times'))";
//! let script = compile(source, &Origin::default(), &Libraries::new()).unwrap();
//! let settings = serde_json::json!({ "in_0": 3 });
//! let mut it = script.instance(settings.as_object().unwrap(), Default::default()).unwrap();
//! let bar = Bar { t: 0, o: 1.0, h: 2.0, l: 1.0, c: 2.0, v: 1.0 };
//! assert_eq!(it.compute(&[bar])[0], [6.0]);
//! ```

mod ask;
mod base;
mod broker;
mod compile;
mod draw;
mod heap;
mod kernel;
mod lex;
mod list;
mod names;
mod parse;
mod plots;
mod program;
mod regex;
mod run;
mod ta;
mod text;
mod time;
mod types;
mod value;

use std::{
    collections::HashSet,
    fmt,
    sync::{Mutex, OnceLock},
};

pub use compile::{Libraries, imports};
pub use kernel::{Origin, Script, Symbol, compile};
pub use lex::{Header, header};

/// Why a script cannot run, and in which line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub line: u32,
    pub text: String,
}

impl Problem {
    pub fn at(line: u32, text: impl Into<String>) -> Self {
        Self {
            line,
            text: text.into(),
        }
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Line {}: {}", self.line, self.text)
    }
}

impl std::error::Error for Problem {}

/// Descriptions of indicators live as long as the program. Each text is kept once.
pub(crate) fn intern(s: &str) -> &'static str {
    static ALL: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut all = ALL
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(known) = all.get(s) {
        return known;
    }
    let kept: &'static str = Box::leak(s.into());
    all.insert(kept);
    kept
}
