//! Browser binding of `wickline-indicators`. Numbers cross as Float64Array, descriptions as JSON.

use wasm_bindgen::prelude::*;
use wickline_indicators::{self as core, Bar, Instance};

fn js_err(message: impl ToString) -> JsError {
    JsError::new(&message.to_string())
}

/// JSON: `{sources: string[], indicators: Meta[]}`.
#[wasm_bindgen]
pub fn registry() -> String {
    core::registry().to_string()
}

#[wasm_bindgen]
pub struct Indicator {
    inner: Instance,
}

#[wasm_bindgen]
impl Indicator {
    /// `settings` is a JSON object of parameter ids to values; missing ones take their defaults.
    /// `tf_secs` is the chart's bar length. Throws a readable Error when a setting is not valid.
    #[wasm_bindgen(constructor)]
    pub fn new(id: &str, settings: &str, tf_secs: f64) -> Result<Indicator, JsError> {
        let settings = serde_json::from_str(settings).map_err(js_err)?;
        let inner = Instance::new(id, &settings, tf_secs as i64).map_err(js_err)?;
        Ok(Self { inner })
    }

    /// Runs over the whole series (ascending; `t` in unix seconds). Returns the outputs one after
    /// another: output `k` is `result.subarray(k * n, (k + 1) * n)`. NaN means no value.
    pub fn compute(
        &mut self,
        t: &[f64],
        o: &[f64],
        h: &[f64],
        l: &[f64],
        c: &[f64],
        v: &[f64],
    ) -> Result<Vec<f64>, JsError> {
        let n = t.len();
        if [o, h, l, c, v].iter().any(|col| col.len() != n) {
            return Err(js_err("All columns must have the same length"));
        }
        let outputs = self.inner.meta().outputs.len();
        let mut result = vec![f64::NAN; n * outputs];
        self.inner.reset();
        for i in 0..n {
            let bar = Bar {
                t: t[i] as i64,
                o: o[i],
                h: h[i],
                l: l[i],
                c: c[i],
                v: v[i],
            };
            let Some(out) = self.inner.update(&bar) else {
                return Err(js_err("Bars must be in time order"));
            };
            for (k, x) in out.iter().enumerate() {
                result[k * n + i] = *x;
            }
        }
        Ok(result)
    }

    /// Replaces the newest bar (same `t`) or adds one (later `t`) and returns one value per output.
    /// Returns undefined when `t` is older than the newest bar: call `compute` again.
    pub fn update(&mut self, t: f64, o: f64, h: f64, l: f64, c: f64, v: f64) -> Option<Vec<f64>> {
        let t = t as i64;
        let out = self.inner.update(&Bar { t, o, h, l, c, v })?;
        Some(out.to_vec())
    }

    /// Bars to shift each output by when drawing; positive is into the future.
    pub fn offsets(&self) -> Vec<i32> {
        self.inner.offsets()
    }

    /// JSON: `[{output, bars_back, from, to}]`, the straight lines ending at the newest bar.
    pub fn segments(&self) -> String {
        serde_json::json!(self.inner.segments()).to_string()
    }
}
