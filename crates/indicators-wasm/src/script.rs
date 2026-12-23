//! Reading a script and saying what it became.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::json;
use wickit_indicators::Market;
use wickit_script::{Origin, Symbol, compile};

use crate::host;

/// What the page knows about the symbol of a chart.
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct About {
    ticker: String,
    exchange: String,
    kind: String,
    name: String,
    currency: String,
    base: String,
    tick: f64,
}

impl About {
    pub fn symbol(self, tf_secs: i64, market: Market) -> Symbol {
        Symbol {
            ticker: self.ticker,
            exchange: self.exchange,
            kind: self.kind,
            name: self.name,
            currency: self.currency,
            base: self.base,
            tick: if self.tick > 0.0 { self.tick } else { 0.01 },
            market,
            tf_secs,
        }
    }
}

#[derive(Deserialize)]
struct Code {
    id: String,
    name: String,
    author: String,
    link: String,
    source: String,
    libraries: HashMap<String, String>,
}

/// Reads `{id, name, author, link, source, libraries}` from `text`. Leaves `{meta, notes}` there, or
/// `{line, problem}` when the script cannot run.
#[unsafe(no_mangle)]
pub extern "C" fn learn() -> usize {
    host(|h| {
        let code: Code = match serde_json::from_slice(&h.text) {
            Ok(code) => code,
            Err(e) => return h.say(json!({ "line": 0, "problem": e.to_string() })),
        };
        let origin = Origin {
            id: code.id,
            name: code.name,
            author: code.author,
            link: code.link,
        };
        match compile(&code.source, &origin, &code.libraries) {
            Err(e) => h.say(json!({ "line": e.line, "problem": e.text })),
            Ok(script) => {
                let told = json!({ "meta": script.meta(), "notes": script.notes() });
                h.script = Some(script);
                h.say(told)
            }
        }
    })
}
