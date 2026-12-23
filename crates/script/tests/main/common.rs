//! What the tests and `examples/run.rs` share.

use wickit_indicators::{Bar, Instance};

/// Lines of `t,o,h,l,c,v`
pub fn read_bars(text: &str) -> Vec<Bar> {
    let bar = |line: &str| {
        let f: Vec<f64> = line.split(',').map(|x| x.parse().unwrap()).collect();
        Bar {
            t: f[0] as i64,
            o: f[1],
            h: f[2],
            l: f[3],
            c: f[4],
            v: f[5],
        }
    };
    text.lines().map(bar).collect()
}

/// Sends the last bars one by one, with other prices in between. After each one everything must be as
/// if all bars had come at once.
pub fn stream(
    bars: &[Bar],
    live: usize,
    tf_secs: i64,
    make: impl Fn() -> Instance,
) -> Result<(), String> {
    let from = bars.len() - live;
    let mut it = make();
    it.set_now(bars[from - 1].t + tf_secs / 2);
    let start = it.compute(&bars[..from]);
    let mut before: Vec<f64> = start.iter().map(|c| c[from - 1]).collect();
    for i in from..bars.len() {
        let bar = bars[i];
        let now = bar.t + tf_secs / 2;
        it.set_now(now);
        for k in 0..3 {
            let c = bar.o + (bar.h - bar.l) * [1.5, -2.0, 0.3][k];
            let wild = Bar {
                h: bar.o.max(c),
                l: bar.o.min(c),
                c,
                v: bar.v / 2.0,
                ..bar
            };
            it.update(&wild);
            if let Some(row) = it.closed() {
                before = row.to_vec();
            }
        }
        let row = it.update(&bar).ok_or("too old")?.to_vec();
        let mut all = make();
        all.set_now(now);
        let full = all.compute(&bars[..=i]);
        for (k, c) in full.iter().enumerate() {
            let name = all.meta().outputs[k].id;
            if row[k].to_bits() != c[i].to_bits() {
                return Err(format!("{name} at {i}: {}, all at once {}", row[k], c[i]));
            }
            if before[k].to_bits() != c[i - 1].to_bits() {
                return Err(format!(
                    "{name} at {}, once over: {}, all at once {}",
                    i - 1,
                    before[k],
                    c[i - 1]
                ));
            }
        }
        let shown = |it: &Instance| {
            serde_json::to_string(&(it.shapes(), it.looks(), it.results())).unwrap_or_default()
        };
        if shown(&it) != shown(&all) {
            return Err(format!("drawings at {i}"));
        }
        before = row;
    }
    Ok(())
}
