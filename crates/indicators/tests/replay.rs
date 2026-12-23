//! Live updates must equal a full recompute, bit for bit, for every indicator.

mod common;

use common::{Rng, bars};
use serde_json::{Map, Value, json};
use wickit_indicators::{Instance, Kind, Meta, Plot, Source, all, registry};

fn random_settings(meta: &Meta, rng: &mut Rng) -> Map<String, Value> {
    let mut out = Map::new();
    for p in meta.params {
        let v = match p.kind {
            Kind::Int { min, max, .. } => {
                let top = max.min(40);
                json!(min.max(-10) + rng.below((top - min.max(-10) + 1) as u64) as i64)
            }
            Kind::Float { min, max, .. } => json!(min + rng.unit() * (max.min(5.0) - min)),
            Kind::Bool { .. } => json!(rng.below(2) == 0),
            Kind::Source { .. } => json!(Source::ALL[rng.below(8) as usize]),
            Kind::Choice { options, .. } => {
                json!(options[rng.below(options.len() as u64) as usize])
            }
            _ => continue,
        };
        out.insert(p.id.into(), v);
    }
    out
}

fn bits(x: &[f64]) -> Vec<u64> {
    x.iter().map(|x| x.to_bits()).collect()
}

fn column_at(cols: &[Vec<f64>], i: usize) -> Vec<f64> {
    cols.iter().map(|c| c[i]).collect()
}

#[test]
fn revised_bars_equal_a_full_recompute() {
    let mut rng = Rng(7);
    for meta in all() {
        for round in 0..24 {
            let tf = [300, 3600, 14_400, 86_400][round % 4];
            let data = bars(&mut rng, 400, tf);
            let settings = match round {
                0..4 => Map::new(),
                _ => random_settings(meta, &mut rng),
            };
            let make = || Instance::new(meta.id, &settings, tf).unwrap();
            let full = make().compute(&data);

            // Sometimes everything is live, sometimes history is loaded first.
            let loaded = if round % 2 == 0 { 0 } else { 250 };
            let mut live = make();
            live.compute(&data[..loaded]);
            for (i, bar) in data.iter().enumerate().skip(loaded) {
                for _ in 0..rng.below(4) {
                    let wild = 100.0 * (0.5 + rng.unit());
                    live.update(&rng.bar(bar.t, wild)).unwrap();
                }
                let got = bits(live.update(bar).unwrap());
                let want = bits(&column_at(&full, i));
                assert_eq!(got, want, "{} bar {i} {settings:?}", meta.id);
                // Sending the same bar again changes nothing.
                assert_eq!(bits(live.update(bar).unwrap()), want, "{}", meta.id);
            }
            assert!(live.update(&data[0]).is_none());
            let mut all = make();
            all.compute(&data);
            let drawn = |it: &Instance| serde_json::to_string(&it.shapes()).unwrap();
            assert_eq!(drawn(&live), drawn(&all), "{} {settings:?}", meta.id);
        }
    }
}

#[test]
fn a_forming_bar_equals_recomputing_with_it() {
    let mut rng = Rng(11);
    for meta in all() {
        let data = bars(&mut rng, 300, 3600);
        let mut live = Instance::new(meta.id, &Map::new(), 3600).unwrap();
        live.compute(&data[..299]);
        for _ in 0..10 {
            let forming = rng.bar(data[299].t, 120.0);
            let mut with = data[..299].to_vec();
            with.push(forming);
            let full = Instance::new(meta.id, &Map::new(), 3600)
                .unwrap()
                .compute(&with);
            let got = bits(live.update(&forming).unwrap());
            assert_eq!(got, bits(&column_at(&full, 299)), "{}", meta.id);
        }
    }
}

#[test]
fn defaults_produce_values_and_descriptions_are_consistent() {
    let mut rng = Rng(3);
    let data = bars(&mut rng, 3000, 900);
    let mut ids = std::collections::HashSet::new();
    for meta in all() {
        assert!(ids.insert(meta.id), "duplicate {}", meta.id);
        let mut it = Instance::new(meta.id, &Map::new(), 900).unwrap();
        let cols = it.compute(&data);
        assert_eq!(cols.len(), meta.outputs.len());
        assert_eq!(it.offsets().len(), meta.outputs.len());
        for (o, col) in meta.outputs.iter().zip(&cols) {
            let unused =
                o.plot == Plot::Shape || meta.id == "pivots" && ["r5", "s5"].contains(&o.id);
            assert!(
                unused || col.iter().any(|x| x.is_finite()),
                "{}.{}",
                meta.id,
                o.id
            );
            assert!(col.iter().all(|x| !x.is_infinite()));
        }
        for f in meta.fills {
            for id in [f.a, f.b] {
                assert!(meta.outputs.iter().any(|o| o.id == id));
            }
        }
        let has_segments = meta.outputs.iter().any(|o| o.plot == Plot::Segment);
        assert_eq!(has_segments, meta.segments.is_some());
    }
    let json = registry();
    assert_eq!(json["indicators"].as_array().unwrap().len(), ids.len());
    assert_eq!(json["indicators"][0]["params"][0]["type"], "int");
}

#[test]
fn settings_are_checked() {
    let err = |id: &str, s: Value| {
        Instance::new(id, s.as_object().unwrap(), 60)
            .err()
            .unwrap()
            .to_string()
    };
    assert_eq!(
        err("sma", json!({"length": 0})),
        "Length must be a whole number from 1 to 2000"
    );
    assert_eq!(
        err("sma", json!({"length": 2.5})),
        "Length must be a whole number from 1 to 2000"
    );
    assert_eq!(
        err("sma", json!({"len": 5})),
        "Simple moving average has no setting \"len\""
    );
    assert_eq!(err("nope", json!({})), "There is no indicator \"nope\"");
    assert!(err("sma", json!({"source": "median"})).starts_with("Source must be"));
    assert!(err("bb", json!({"ma": "ZZZ"})).contains("SMA, EMA"));
    assert!(Instance::new("sma", json!({"length": 5.0}).as_object().unwrap(), 60).is_ok());
}
