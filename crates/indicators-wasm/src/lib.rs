//! Browser binding of `wickit-indicators`: a handful of plain functions over shared buffers, so the
//! build needs nothing but the compiler. `web/src/indicators/wasm.ts` is the other half.
//!
//! Numbers go in through `input`, come out through the pointer a call returns. Text goes both ways
//! through `text`. A buffer is only valid until the next call.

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
    items: Vec<Option<Instance>>,
}

impl Host {
    fn item(&mut self, handle: usize) -> Option<&mut Instance> {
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

fn bar(x: &[f64]) -> Bar {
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
}

/// Reads `{id, settings, tf, market}` from `text`. Returns a handle, or -1 minus the length of the reason in `text`.
#[unsafe(no_mangle)]
pub extern "C" fn create() -> i32 {
    host(|h| {
        let made = serde_json::from_slice::<Ask>(&h.text)
            .map_err(|e| e.to_string())
            .and_then(|a| {
                Instance::on_market(&a.id, &a.settings, a.tf, a.market).map_err(|e| e.to_string())
            });
        match made {
            Err(why) => -1 - h.say(why) as i32,
            Ok(item) => {
                let free = h.items.iter().position(Option::is_none);
                let at = free.unwrap_or_else(|| {
                    h.items.push(None);
                    h.items.len() - 1
                });
                h.items[at] = Some(item);
                at as i32
            }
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

/// Runs over the `n` bars in `input`, oldest first. The result holds the outputs one after another,
/// `n` numbers each; NaN means no value. Null when the handle or the order of the bars is wrong.
#[unsafe(no_mangle)]
pub extern "C" fn compute(handle: usize, n: usize) -> *const f64 {
    host(|h| {
        let Some(item) = h.items.get_mut(handle).and_then(Option::as_mut) else {
            return std::ptr::null();
        };
        h.output.clear();
        h.output.resize(n * item.meta().outputs.len(), f64::NAN);
        item.reset();
        for (i, x) in h.input.as_chunks::<FIELDS>().0.iter().take(n).enumerate() {
            let Some(values) = item.update(&bar(x)) else {
                return std::ptr::null();
            };
            for (k, value) in values.iter().enumerate() {
                h.output[k * n + i] = *value;
            }
        }
        h.output.as_ptr()
    })
}

/// Replaces the newest bar (same time) or adds one (later time), taken from `input`. Returns one
/// number per output, or null when the bar is older than the newest one: `compute` again.
#[unsafe(no_mangle)]
pub extern "C" fn update(handle: usize) -> *const f64 {
    host(|h| {
        let Some(item) = h.items.get_mut(handle).and_then(Option::as_mut) else {
            return std::ptr::null();
        };
        let Some(values) = h.input.get(..FIELDS).and_then(|x| item.update(&bar(x))) else {
            return std::ptr::null();
        };
        h.output.clear();
        h.output.extend_from_slice(values);
        h.output.as_ptr()
    })
}

/// Leaves `{offsets: number[], segments: [{output, bars_back, from, to}]}` in `text`. Offsets are
/// bars to shift an output by when drawing it; segments are lines that end at the newest bar.
#[unsafe(no_mangle)]
pub extern "C" fn extras(handle: usize) -> usize {
    host(|h| {
        let extras = h
            .item(handle)
            .map(|i| json!({ "offsets": i.offsets(), "segments": i.segments() }));
        h.say(extras.unwrap_or_default())
    })
}
