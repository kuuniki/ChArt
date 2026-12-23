//! What scripts compute must equal Wickit's own indicators, which an independent program checks.

use crate::common::read_bars;
use serde_json::{Map, Value, json};
use wickit_indicators::{Bar, Instance};
use wickit_script::{Libraries, Origin, Symbol, compile};

fn bars() -> Vec<Bar> {
    read_bars(include_str!("../../../indicators/tests/bars.csv"))
}

fn run(source: &str) -> Vec<Vec<f64>> {
    let script = compile(source, &Origin::default(), &Libraries::new())
        .unwrap_or_else(|e| panic!("{e}\n{source}"));
    let mut it = script.instance(&Map::new(), Symbol::default()).unwrap();
    let out = it.compute(&bars());
    assert_eq!(it.error(), None, "{source}");
    out
}

fn own(id: &str, settings: &Value) -> Vec<Vec<f64>> {
    let mut it = Instance::new(id, settings.as_object().unwrap(), 3600).unwrap();
    it.compute(&bars())
}

/// Bars at the start that may differ: long averages begin in different ways in some of them.
fn same(what: &str, a: &[f64], b: &[f64], from: usize) {
    assert_eq!(a.len(), b.len());
    for i in from..a.len() {
        let (x, y) = (a[i], b[i]);
        let near = (x - y).abs() <= 1e-9 * x.abs().max(1.0);
        assert!(
            near || x.is_nan() && y.is_nan(),
            "{what} bar {i}: {x}, expected {y}"
        );
    }
}

#[test]
fn functions_equal_the_indicators_of_wickit() {
    let table: &[(&str, &str, Value, usize)] = &[
        ("ta.sma(close, 20)", "sma", json!({"length": 20}), 0),
        ("ta.ema(close, 20)", "ema", json!({"length": 20}), 0),
        ("ta.rma(close, 20)", "rma", json!({"length": 20}), 0),
        ("ta.wma(close, 20)", "wma", json!({"length": 20}), 0),
        ("ta.hma(close, 20)", "hma", json!({"length": 20}), 0),
        ("ta.vwma(close, 20)", "vwma", json!({"length": 20}), 0),
        ("ta.linreg(close, 20, 0)", "lsma", json!({"length": 20}), 0),
        ("ta.rsi(close, 14)", "rsi", json!({}), 0),
        ("ta.atr(14)", "atr", json!({}), 0),
        ("ta.cci(hlc3, 20)", "cci", json!({"length": 20}), 0),
        ("ta.wpr(14)", "willr", json!({}), 0),
        ("ta.roc(close, 9)", "roc", json!({"length": 9}), 0),
        ("ta.mom(close, 10)", "mom", json!({"length": 10}), 0),
        ("ta.obv", "obv", json!({}), 0),
        ("ta.mfi(hlc3, 14)", "mfi", json!({}), 0),
        ("ta.accdist", "ad", json!({}), 0),
        ("ta.sma(hl2, 5) - ta.sma(hl2, 34)", "ao", json!({}), 0),
        ("ta.highest(20)", "donchian", json!({"length": 20}), 1),
    ];
    for (code, id, settings, k) in table {
        let ours = run(&format!("//@version=5\nindicator('x')\nplot({code})"));
        // The first bar has no direction. Here it counts as up, there it does not count.
        let from = if *id == "mfi" { 14 } else { 0 };
        same(code, &ours[0], &own(id, settings)[*k], from);
    }
}

#[test]
fn functions_that_give_several_values() {
    let ours = run("//@version=6
indicator('x')
[m, s, h] = ta.macd(close, 12, 26, 9)
plot(m)
plot(s)
plot(h)
[mid, up, down] = ta.bb(close, 20, 2)
plot(mid)
plot(up)
plot(down)
[st, way] = ta.supertrend(3, 10)
plot(way < 0 ? st : na)
plot(way > 0 ? st : na)
[plus, minus, adx] = ta.dmi(14, 14)
plot(plus)
plot(minus)
plot(adx)
plot(ta.stoch(close, high, low, 14))
plot(ta.sar(0.02, 0.02, 0.2))
plot(ta.vwap(hlc3))
");
    let find = |id: &str, out: &str| {
        let i = wickit_indicators::find(id)
            .unwrap()
            .outputs
            .iter()
            .position(|o| o.id == out);
        own(id, &json!({}))[i.unwrap_or_else(|| panic!("{id}.{out}"))].clone()
    };
    for (i, (id, out)) in [
        ("macd", "macd"),
        ("macd", "signal"),
        ("macd", "hist"),
        ("bb", "basis"),
        ("bb", "upper"),
        ("bb", "lower"),
        ("supertrend", "up"),
        ("supertrend", "down"),
        ("adx", "plus"),
        ("adx", "minus"),
        ("adx", "adx"),
        ("stoch", "k"),
        ("psar", "sar"),
        ("vwap", "vwap"),
    ]
    .into_iter()
    .enumerate()
    {
        // Before it has a value, the trend of scripts is zero.
        let from = if id == "supertrend" { 10 } else { 0 };
        same(&format!("{id}.{out}"), &ours[i], &find(id, out), from);
    }
}
