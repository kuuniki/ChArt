//! 16 charts x 10 indicators x 5000 bars: full load, and one tick on every chart.

use std::{hint::black_box, time::Instant};

use serde_json::{Map, json};
use wickline_indicators::{Bar, Instance, all};

const CHARTS: usize = 16;
const BARS: usize = 5000;
const IDS: [&str; 10] = [
    "ema",
    "sma",
    "bb",
    "supertrend",
    "vwap",
    "ichimoku",
    "rsi",
    "macd",
    "stochrsi",
    "adx",
];

fn main() {
    let bars: Vec<Bar> = (0..BARS)
        .map(|i| {
            let c = 100.0 + (i as f64 * 0.05).sin() * 10.0 + (i as f64 * 1.7).cos();
            let o = c - (i as f64 * 0.9).sin();
            Bar {
                t: i as i64 * 900,
                o,
                h: o.max(c) + 0.5,
                l: o.min(c) - 0.5,
                c,
                v: 5.0,
            }
        })
        .collect();
    let mut set: Vec<Instance> = (0..CHARTS)
        .flat_map(|_| IDS)
        .map(|id| {
            let settings = if id == "sma" {
                json!({"length": 200})
            } else {
                json!({})
            };
            Instance::new(id, settings.as_object().unwrap(), 900).unwrap()
        })
        .collect();
    let start = Instant::now();
    for i in &mut set {
        black_box(i.compute(&bars));
    }
    println!("load {} indicators: {:?}", set.len(), start.elapsed());

    let last = bars[BARS - 1];
    let ticks = 10_000u32;
    let start = Instant::now();
    for n in 0..ticks {
        let bar = Bar {
            c: last.c + f64::from(n % 7) * 0.01,
            ..last
        };
        for i in &mut set {
            black_box(i.update(&bar));
        }
    }
    println!(
        "one tick on all {} : {:?}",
        set.len(),
        start.elapsed() / ticks
    );

    println!("each indicator, defaults, load of {BARS} bars / one tick:");
    for meta in all() {
        let mut i = Instance::new(meta.id, &Map::new(), 900).unwrap();
        let start = Instant::now();
        black_box(i.compute(&bars));
        let load = start.elapsed();
        let start = Instant::now();
        for _ in 0..ticks {
            black_box(i.update(black_box(&last)));
        }
        println!(
            "  {:<11}{load:>10.1?}{:>10.1?}",
            meta.id,
            start.elapsed() / ticks
        );
    }
}
