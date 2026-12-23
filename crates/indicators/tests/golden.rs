//! Values computed by tools/check.py, an independent rewrite of the documented formulas.
//! `bars.csv` is synthetic.

use serde_json::{Value, json};
use wickit_indicators::{Bar, Instance, Market, all};

#[test]
fn values_match_the_independent_reference() {
    let bars: Vec<Bar> = include_str!("bars.csv")
        .lines()
        .map(|line| {
            let f: Vec<f64> = line.split(',').map(|x| x.parse().unwrap()).collect();
            Bar {
                t: f[0] as i64,
                o: f[1],
                h: f[2],
                l: f[3],
                c: f[4],
                v: f[5],
            }
        })
        .collect();
    let golden: Value = serde_json::from_str(include_str!("golden.json")).unwrap();
    for meta in all() {
        let settings = match meta.id {
            "pivots" => json!({ "period": "Week" }),
            _ => json!({}),
        };
        let mut it = Instance::new(meta.id, settings.as_object().unwrap(), 3600).unwrap();
        let cols = it.compute(&bars);
        for (row, i) in [300, bars.len() - 1].into_iter().enumerate() {
            for (k, col) in cols.iter().enumerate() {
                let (got, want) = (col[i], &golden[meta.id][row][k]);
                let name = format!("{}.{} bar {i}", meta.id, meta.outputs[k].id);
                match want.as_f64() {
                    None => assert!(want.is_null() && got.is_nan(), "{name}: {got}"),
                    Some(w) => {
                        let off = (got - w).abs() / w.abs().max(1.0);
                        assert!(off < 1e-9, "{name}: {got}, expected {w}");
                    }
                }
            }
        }
    }
}

#[test]
fn channel_lines_end_at_the_newest_bar() {
    let settings = json!({ "length": 3 });
    let mut it = Instance::new("linreg", settings.as_object().unwrap(), 60).unwrap();
    assert!(it.segments().is_empty());
    for i in 0..5 {
        let c = 10.0 + 2.0 * f64::from(i);
        it.update(&Bar {
            t: i64::from(i) * 60,
            o: c,
            h: c,
            l: c,
            c,
            v: 1.0,
        });
    }
    let lines = it.segments();
    assert_eq!(lines.len(), 3);
    assert_eq!(
        (lines[0].bars_back, lines[0].from, lines[0].to),
        (2, 14.0, 18.0)
    );
}

#[test]
fn unfinished_first_periods_have_no_value() {
    // Hourly bars from 05:00: the first UTC day is incomplete, the second is whole.
    let bar = |i: i64| Bar {
        t: (5 + i) * 3600,
        o: 10.0,
        h: 12.0,
        l: 9.0,
        c: 10.0 + i as f64 / 50.0,
        v: 2.0,
    };
    let bars: Vec<Bar> = (0..70).map(bar).collect();
    let none = json!({});
    let vwap = Instance::new("vwap", none.as_object().unwrap(), 3600)
        .unwrap()
        .compute(&bars);
    assert!(vwap[0][18].is_nan() && vwap[0][19].is_finite());
    let day = json!({ "period": "Day" });
    let p = Instance::new("pivots", day.as_object().unwrap(), 3600)
        .unwrap()
        .compute(&bars);
    assert!(p[0][42].is_nan() && p[0][43].is_finite());
}

/// `reference.json` comes from tools/verify.py, a second rewrite made from the Pine manual: every
/// indicator with several settings on made-up series with flat stretches, missing prices and five-digit
/// forex steps. The web tests run the same file through the WebAssembly build.
#[test]
fn values_match_the_second_reference() {
    let series: Value = serde_json::from_str(include_str!("reference.json")).unwrap();
    let mut wrong = Vec::new();
    for s in series.as_array().unwrap() {
        let number = |v: &Value| v.as_f64().unwrap_or(f64::NAN);
        let bars: Vec<Bar> = s["bars"]
            .as_array()
            .unwrap()
            .iter()
            .map(|b| Bar {
                t: b[0].as_i64().unwrap(),
                o: number(&b[1]),
                h: number(&b[2]),
                l: number(&b[3]),
                c: number(&b[4]),
                v: number(&b[5]),
            })
            .collect();
        for check in s["checks"].as_array().unwrap() {
            let id = check[0].as_str().unwrap();
            let mut it =
                Instance::new(id, check[1].as_object().unwrap(), s["tf"].as_i64().unwrap())
                    .unwrap();
            let cols = it.compute(&bars);
            for (at, want) in s["at"]
                .as_array()
                .unwrap()
                .iter()
                .zip(check[2].as_array().unwrap())
            {
                let at = at.as_u64().unwrap() as usize;
                for (k, col) in cols.iter().enumerate() {
                    let (a, b) = (col[at], number(&want[k]));
                    let same = a.is_nan() && b.is_nan()
                        || (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0);
                    if !same {
                        wrong.push(format!(
                            "{} {id} {} [{k}][{at}]: {a} is not {b}",
                            s["name"], check[1]
                        ));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn vwap_restarts_with_the_trading_day_of_its_market() {
    let settings = json!({});
    let settings = settings.as_object().unwrap();
    // Hourly bars around the end of a New York forex day in summer: 17:00 there is 21:00 UTC.
    let bars: Vec<Bar> = (0..72)
        .map(|i| Bar {
            t: 1_751_328_000 + i * 3600, // Tue 2025-07-01 00:00
            o: i as f64,
            h: i as f64,
            l: i as f64,
            c: i as f64,
            v: 1.0,
        })
        .collect();
    let restarts = |market| {
        let mut vwap = Instance::on_market("vwap", settings, 3600, market).unwrap();
        let line = vwap.compute(&bars).swap_remove(0);
        // On its first bar, the average is the price itself.
        let first = |i: &usize| line[*i] == bars[*i].c;
        (0..72).filter(first).collect::<Vec<_>>()
    };
    assert_eq!(restarts(Market::Always), [0, 24, 48]);
    assert_eq!(restarts(Market::Forex), [21, 45, 69]);
}
