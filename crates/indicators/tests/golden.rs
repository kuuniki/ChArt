//! Values computed by tools/check.py, an independent rewrite of the documented formulas.
//! `bars.csv` is synthetic.

use serde_json::{Value, json};
use wickline_indicators::{Bar, Instance, all};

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
