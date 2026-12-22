//! `dump ID SETTINGS TF_SECS < bars.csv` prints one line per bar with every output. Used to compare
//! against other libraries and against the WASM build. Input lines: t,o,h,l,c,v.

use std::io::{Write, read_to_string, stdin, stdout};

use wickline_indicators::{Bar, Instance};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [id, settings, tf] = &args[..] else {
        panic!("usage: dump ID SETTINGS TF_SECS < bars.csv");
    };
    let bars: Vec<Bar> = read_to_string(stdin())
        .unwrap()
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
    let settings = serde_json::from_str(settings).unwrap();
    let cols = Instance::new(id, &settings, tf.parse().unwrap())
        .unwrap()
        .compute(&bars);
    let mut text = String::new();
    for i in 0..bars.len() {
        let row: Vec<String> = cols.iter().map(|c| c[i].to_string()).collect();
        text += &row.join(",");
        text.push('\n');
    }
    stdout().write_all(text.as_bytes()).unwrap();
}
