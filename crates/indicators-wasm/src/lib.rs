//! Browser binding of `wickit-indicators`: a handful of plain functions over shared buffers, so the
//! build needs nothing but the compiler. `web/src/indicators/wasm.ts` is the other half.
//!
//! Numbers go in through `input`, come out through the pointer a call returns. Text goes both ways
//! through `text`. A buffer is only valid until the next call.
//!
//! It is built twice: without scripts for Wickit's own indicators, and with them for the engine that
//! runs what came from TradingView. The page starts that one anew for every script, so that a script
//! that breaks takes nothing else with it.

#[cfg(feature = "scripts")]
mod script;

use std::cell::RefCell;

use serde::Deserialize;
use serde_json::{Map, Value, json};
use wickit_indicators::{self as core, Bar, Instance, Market};

/// Numbers per bar in `input`: t, o, h, l, c, v.
const FIELDS: usize = 6;

#[derive(Default)]
struct Host {
    input: Vec<f64>,
    output: Vec<f64>,
    text: Vec<u8>,
    items: Vec<Option<Item>>,
    #[cfg(feature = "scripts")]
    script: Option<wickit_script::Script>,
}

struct Item {
    instance: Instance,
    job: Option<Job>,
}

/// A run over all bars that is done in parts, so that the page stays smooth meanwhile.
struct Job {
    bars: Vec<Bar>,
    at: usize,
    /// The outputs one after another, one number per bar each.
    out: Vec<f64>,
}

impl Host {
    fn item(&mut self, handle: usize) -> Option<&mut Item> {
        self.items.get_mut(handle)?.as_mut()
    }

    fn say(&mut self, text: impl ToString) -> usize {
        self.text = text.to_string().into_bytes();
        self.text.len()
    }
}

thread_local! {
    static HOST: RefCell<Host> = RefCell::default();
}

fn host<T>(f: impl FnOnce(&mut Host) -> T) -> T {
    HOST.with_borrow_mut(f)
}

fn bar(x: &[f64; FIELDS]) -> Bar {
    Bar {
        t: x[0] as i64,
        o: x[1],
        h: x[2],
        l: x[3],
        c: x[4],
        v: x[5],
    }
}

/// Makes room for `n` bars and returns where to write them.
#[unsafe(no_mangle)]
pub extern "C" fn input(n: usize) -> *mut f64 {
    host(|h| {
        h.input.clear();
        h.input.resize(n * FIELDS, 0.0);
        h.input.as_mut_ptr()
    })
}

/// Makes room for `n` bytes of text and returns where to write them.
#[unsafe(no_mangle)]
pub extern "C" fn text(n: usize) -> *mut u8 {
    host(|h| {
        h.text.clear();
        h.text.resize(n, 0);
        h.text.as_mut_ptr()
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn text_ptr() -> *const u8 {
    host(|h| h.text.as_ptr())
}

/// Leaves the list of indicators in `text` as JSON and returns its length.
#[unsafe(no_mangle)]
pub extern "C" fn registry() -> usize {
    host(|h| h.say(core::registry()))
}

#[derive(Deserialize)]
struct Ask {
    id: String,
    settings: Map<String, Value>,
    tf: i64,
    #[serde(default)]
    market: Market,
    /// Only scripts ask about it.
    #[cfg(feature = "scripts")]
    #[serde(default)]
    symbol: script::About,
}

impl Host {
    fn make(&self) -> Result<Instance, String> {
        let ask: Ask = serde_json::from_slice(&self.text).map_err(|e| e.to_string())?;
        #[cfg(feature = "scripts")]
        if let Some(script) = &self.script
            && script.meta().id == ask.id
        {
            let symbol = ask.symbol.symbol(ask.tf, ask.market);
            return script
                .instance(&ask.settings, symbol)
                .map_err(|e| e.to_string());
        }
        Instance::on_market(&ask.id, &ask.settings, ask.tf, ask.market).map_err(|e| e.to_string())
    }
}

/// Reads `{id, settings, tf, market, symbol}` from `text`. Returns a handle, or -1 minus the length
/// of the reason in `text`.
#[unsafe(no_mangle)]
pub extern "C" fn create() -> i32 {
    host(|h| match h.make() {
        Err(why) => -1 - h.say(why) as i32,
        Ok(instance) => {
            let free = h.items.iter().position(Option::is_none);
            let at = free.unwrap_or_else(|| {
                h.items.push(None);
                h.items.len() - 1
            });
            h.items[at] = Some(Item {
                instance,
                job: None,
            });
            at as i32
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn release(handle: usize) {
    host(|h| {
        if let Some(slot) = h.items.get_mut(handle) {
            *slot = None;
        }
    });
}

/// Gets ready to run over the `n` bars in `input`, oldest first. `now` is the time in seconds; it tells
/// scripts whether the newest bar is over. Returns 0 when there is no such indicator.
#[unsafe(no_mangle)]
pub extern "C" fn begin(handle: usize, n: usize, now: f64) -> u32 {
    host(|h| {
        let Some(item) = h.items.get_mut(handle).and_then(Option::as_mut) else {
            return 0;
        };
        let bars: Vec<Bar> = h
            .input
            .as_chunks::<FIELDS>()
            .0
            .iter()
            .take(n)
            .map(bar)
            .collect();
        item.instance.set_now(now as i64);
        item.instance.begin(&bars);
        let size = bars.len() * item.instance.meta().outputs.len();
        item.job = Some(Job {
            bars,
            at: 0,
            out: vec![f64::NAN; size],
        });
        1
    })
}

/// Runs over the next `count` bars. Returns how many are left, or -1 when their order is wrong.
#[unsafe(no_mangle)]
pub extern "C" fn advance(handle: usize, count: usize) -> i32 {
    host(|h| {
        let Some(Item {
            instance,
            job: Some(job),
        }) = h.item(handle)
        else {
            return -1;
        };
        let n = job.bars.len();
        let to = n.min(job.at + count);
        for i in job.at..to {
            let Some(values) = instance.update(&job.bars[i]) else {
                return -1;
            };
            for (k, value) in values.iter().enumerate() {
                job.out[k * n + i] = *value;
            }
        }
        job.at = to;
        (n - to) as i32
    })
}

/// What a finished run found: the outputs one after another, one number per bar each. NaN means no
/// value.
#[unsafe(no_mangle)]
pub extern "C" fn result(handle: usize) -> *const f64 {
    host(|h| {
        let Some(job) = h.item(handle).and_then(|i| i.job.take()) else {
            return std::ptr::null();
        };
        h.output = job.out;
        h.output.as_ptr()
    })
}

/// Replaces the newest bar (same time) or adds one (later time), taken from `input`. Returns one
/// number per output, then 1 if the bar before changed because it is over now, and its numbers. Null
/// when the bar is older than the newest one: `begin` again.
#[unsafe(no_mangle)]
pub extern "C" fn update(handle: usize, now: f64) -> *const f64 {
    host(|h| {
        let Some(item) = h.items.get_mut(handle).and_then(Option::as_mut) else {
            return std::ptr::null();
        };
        let Some(bar) = h.input.first_chunk().map(bar) else {
            return std::ptr::null();
        };
        item.instance.set_now(now as i64);
        let Some(values) = item.instance.update(&bar) else {
            return std::ptr::null();
        };
        h.output.clear();
        h.output.extend_from_slice(values);
        match item.instance.closed() {
            Some(row) => {
                h.output.push(1.0);
                h.output.extend_from_slice(row);
            }
            None => {
                let n = h.output.len();
                h.output.resize(2 * n + 1, 0.0);
            }
        }
        h.output.as_ptr()
    })
}

/// Leaves what came of a strategy in `text` as JSON: `Results`, or null for everything else.
#[unsafe(no_mangle)]
pub extern "C" fn results(handle: usize) -> usize {
    host(|h| {
        let found = h.item(handle).and_then(|i| i.instance.results());
        h.say(json!(found))
    })
}

/// Leaves what belongs to the whole run in `text` as JSON. `offsets`: bars to shift an output by when
/// drawing it. `segments`: lines that end at the newest bar. The rest is as in `Kernel`.
#[unsafe(no_mangle)]
pub extern "C" fn extras(handle: usize) -> usize {
    host(|h| {
        let extras = h.item(handle).map(|i| {
            let i = &i.instance;
            json!({
                "offsets": i.offsets(),
                "segments": i.segments(),
                "shapes": i.shapes(),
                "looks": i.looks(),
                "error": i.error(),
                "notes": i.notes(),
                "score": i.score(),
            })
        });
        h.say(extras.unwrap_or_default())
    })
}
