use crate::{
    Fill, Format, Group, Level, Meta, Output, Pane, Param, Plot,
    calendar::Period,
    kernel,
    palette::*,
    ta::{Anchor, Atr, Cell, Donchian, Smooth, TrueRange, Window, above, prev},
};

const BASE: Meta = Meta {
    group: Group::Trend,
    ..Meta::BASE
};

const OVERLAY: Meta = Meta {
    pane: Pane::Overlay,
    format: Format::Price,
    ..BASE
};

pub(crate) const OPEN_HOUR: Param =
    Param::int("open_hour", "Crypto day opens at (UTC hour)", 0, 0, 23);

pub const ALL: &[Meta] = &[
    Meta {
        id: "supertrend",
        name: "Supertrend",
        short: "Supertrend",
        params: &[
            Param::length("atr", "ATR length", 10),
            Param::float("factor", "Factor", 3.0, (0.01, 100.0, 0.1)),
        ],
        outputs: &[
            Output::new("up", "Up trend", Plot::Line, LEAF),
            Output::new("down", "Down trend", Plot::Line, ROSE),
            // As in Pine: -1 is an up trend, 1 a down trend.
            Output::new("direction", "Direction", Plot::Hidden, ASH),
        ],
        build: |p| {
            let mut atr = Atr::new(p.len("atr"));
            let factor = p.float("factor");
            let mut state = Cell::new(Super {
                close: f64::NAN,
                atr: f64::NAN,
                upper: 0.0,
                lower: 0.0,
                up: false,
            });
            kernel(move |b, new, out| {
                let atr = atr.step(b, new);
                let s = state.begin(new);
                let mid = (b.h + b.l) / 2.0;
                let (mut upper, mut lower) = (mid + factor * atr, mid - factor * atr);
                // A band only moves towards price, until the previous close breaks through it.
                if !(lower > s.lower || above(s.lower, s.close, b.h)) {
                    lower = s.lower;
                }
                if !(upper < s.upper || above(s.close, s.upper, b.h)) {
                    upper = s.upper;
                }
                let up = if s.atr.is_nan() {
                    false
                } else if s.up && (above(s.upper, s.lower, b.h) || above(s.lower, s.upper, b.h)) {
                    // When both bands meet, the script cannot tell which one it was on and takes the upper.
                    !above(lower, b.c, b.h)
                } else {
                    above(b.c, upper, b.h)
                };
                state.set(Super {
                    close: b.c,
                    atr,
                    upper: if upper.is_nan() { 0.0 } else { upper },
                    lower: if lower.is_nan() { 0.0 } else { lower },
                    up,
                });
                let none = f64::NAN;
                // The first bar has no direction yet, even when the ATR has a value on it.
                let values = match (atr.is_nan() || s.close.is_nan(), up) {
                    (true, _) => [none; 3],
                    (_, true) => [lower, none, -1.0],
                    (_, false) => [none, upper, 1.0],
                };
                out.copy_from_slice(&values);
            })
        },
        ..OVERLAY
    },
    Meta {
        id: "psar",
        name: "Parabolic SAR",
        short: "SAR",
        params: &[
            Param::float("start", "Start", 0.02, (0.001, 1.0, 0.01)),
            Param::float("step", "Increment", 0.02, (0.0, 1.0, 0.01)),
            Param::float("max", "Maximum", 0.2, (0.001, 1.0, 0.01)),
        ],
        outputs: &[Output::new("sar", "SAR", Plot::Dots, SKY)],
        build: |p| {
            let (start, inc, max) = (p.float("start"), p.float("step"), p.float("max"));
            let mut state: Cell<Sar> = Cell::new(Sar::default());
            kernel(move |b, new, out| {
                let mut s = state.begin(new);
                match s.bars {
                    0 => s.sar = f64::NAN,
                    n => {
                        let mut turned = n == 1;
                        if turned {
                            s.rising = b.c > s.close;
                            (s.extreme, s.sar) = if s.rising {
                                (b.h, s.low[0])
                            } else {
                                (b.l, s.high[0])
                            };
                            s.accel = start;
                        }
                        s.sar += s.accel * (s.extreme - s.sar);
                        if s.rising && above(s.sar, b.l, b.h) {
                            turned = true;
                            s.rising = false;
                            s.sar = b.h.max(s.extreme);
                            (s.extreme, s.accel) = (b.l, start);
                        } else if !s.rising && above(b.h, s.sar, b.h) {
                            turned = true;
                            s.rising = true;
                            s.sar = b.l.min(s.extreme);
                            (s.extreme, s.accel) = (b.h, start);
                        }
                        let further = if s.rising {
                            b.h > s.extreme
                        } else {
                            b.l < s.extreme
                        };
                        if !turned && further {
                            s.extreme = if s.rising { b.h } else { b.l };
                            s.accel = (s.accel + inc).min(max);
                        }
                        // The stop never enters the range of the two bars before. f64::min and max
                        // ignore the NaN that stands for a missing second bar.
                        s.sar = if s.rising {
                            s.sar.min(s.low[0]).min(s.low[1])
                        } else {
                            s.sar.max(s.high[0]).max(s.high[1])
                        };
                    }
                }
                out[0] = s.sar;
                s.bars = (s.bars + 1).min(2);
                s.close = b.c;
                s.high = [b.h, if s.bars == 1 { f64::NAN } else { s.high[0] }];
                s.low = [b.l, if s.bars == 1 { f64::NAN } else { s.low[0] }];
                state.set(s);
            })
        },
        ..OVERLAY
    },
    Meta {
        id: "ichimoku",
        name: "Ichimoku Cloud",
        short: "Ichimoku",
        params: &[
            Param::length("conversion", "Conversion length", 9),
            Param::length("base", "Base length", 26),
            Param::length("span", "Leading span B length", 52),
            Param::int("shift", "Displacement", 26, 1, 500),
        ],
        outputs: &[
            Output::new("conversion", "Conversion line", Plot::Line, SKY),
            Output::new("base", "Base line", Plot::Line, CLAY),
            Output::new("span_a", "Leading span A", Plot::Line, LEAF),
            Output::new("span_b", "Leading span B", Plot::Line, ROSE),
            Output::new("lagging", "Lagging span", Plot::Line, PLUM),
        ],
        fills: &[Fill {
            a: "span_a",
            b: "span_b",
            color: LEAF,
            color_down: ROSE,
        }],
        build: |p| {
            let mut conv = Donchian::new(p.len("conversion"));
            let mut base = Donchian::new(p.len("base"));
            let mut span = Donchian::new(p.len("span"));
            kernel(move |b, new, out| {
                let c = conv.mid(b, new);
                let k = base.mid(b, new);
                out.copy_from_slice(&[c, k, (c + k) / 2.0, span.mid(b, new), b.c]);
            })
        },
        offsets: Some(|p| {
            let ahead = p.int("shift") as i32 - 1;
            vec![0, 0, ahead, ahead, -ahead]
        }),
        ..OVERLAY
    },
    Meta {
        id: "pivots",
        name: "Pivot points",
        short: "Pivots",
        params: &[
            Param::choice(
                "type",
                "Type",
                "Traditional",
                &[
                    "Traditional",
                    "Fibonacci",
                    "Woodie",
                    "Classic",
                    "DM",
                    "Camarilla",
                ],
            ),
            Param::choice(
                "period",
                "Period",
                "Auto",
                &["Auto", "Day", "Week", "Month", "Quarter", "Year"],
            ),
            OPEN_HOUR,
        ],
        outputs: &[
            Output::new("p", "P", Plot::Step, HONEY),
            Output::new("r1", "R1", Plot::Step, ROSE),
            Output::new("r2", "R2", Plot::Step, ROSE),
            Output::new("r3", "R3", Plot::Step, ROSE),
            Output::new("r4", "R4", Plot::Step, ROSE),
            Output::new("r5", "R5", Plot::Step, ROSE),
            Output::new("s1", "S1", Plot::Step, LEAF),
            Output::new("s2", "S2", Plot::Step, LEAF),
            Output::new("s3", "S3", Plot::Step, LEAF),
            Output::new("s4", "S4", Plot::Step, LEAF),
            Output::new("s5", "S5", Plot::Step, LEAF),
        ],
        build: |p| {
            let period = match p.choice("period") {
                "Day" => Period::Day,
                "Week" => Period::Week,
                "Month" => Period::Month,
                "Quarter" => Period::Quarter,
                "Year" => Period::Year,
                _ if p.tf_secs <= 900 => Period::Day,
                _ if p.tf_secs < 86_400 => Period::Week,
                _ => Period::Month,
            };
            let kind = p.choice("type");
            let mut anchor = Anchor::new(period, p.days());
            let mut state = Cell::new(PivotState {
                whole: false,
                ohlc: [f64::NAN; 4],
                levels: [f64::NAN; 11],
            });
            kernel(move |b, new, out| {
                let (opens, whole) = anchor.step(b.t, new);
                let mut s = state.begin(new);
                if opens {
                    s.levels = if s.whole {
                        pivot_levels(kind, s.ohlc, b.o)
                    } else {
                        [f64::NAN; 11]
                    };
                    s.ohlc = [b.o, b.h, b.l, b.c];
                } else {
                    let [o, h, l, _] = s.ohlc;
                    s.ohlc = [o, h.max(b.h), l.min(b.l), b.c];
                }
                s.whole = whole;
                state.set(s);
                out.copy_from_slice(&s.levels);
            })
        },
        ..OVERLAY
    },
    Meta {
        id: "adx",
        name: "Directional movement (ADX, DMI)",
        short: "ADX",
        params: &[
            Param::length("smoothing", "ADX smoothing", 14),
            Param::length("length", "DI length", 14),
        ],
        outputs: &[
            Output::new("adx", "ADX", Plot::Line, HONEY),
            Output::new("plus", "+DI", Plot::Line, LEAF),
            Output::new("minus", "-DI", Plot::Line, ROSE),
        ],
        build: |p| {
            let n = p.len("length");
            let (mut high, mut low) = (prev(), prev());
            let mut tr = TrueRange::new(false);
            let mut avg = [(); 3].map(|()| Smooth::rma(n));
            let (mut plus, mut minus) = (prev(), prev());
            let mut adx = Smooth::rma(p.len("smoothing"));
            kernel(move |b, new, out| {
                let up = b.h - high.swap(b.h, new);
                let down = low.swap(b.l, new) - b.l;
                let only = |a: f64, other: f64| match a {
                    a if a.is_nan() => a,
                    a if above(a, other, b.h) && above(a, 0.0, b.h) => a,
                    _ => 0.0,
                };
                let range = avg[0].step(tr.step(b, new), new);
                let p = 100.0 * avg[1].step(only(up, down), new) / range;
                let m = 100.0 * avg[2].step(only(down, up), new) / range;
                // Without any range there is no direction; keep the last one (Pine's fixnan).
                let p = hold(&mut plus, p, new);
                let m = hold(&mut minus, m, new);
                let sum = p + m;
                let dx = (p - m).abs() / if sum == 0.0 { 1.0 } else { sum };
                out.copy_from_slice(&[100.0 * adx.step(dx, new), p, m]);
            })
        },
        ..BASE
    },
    Meta {
        id: "aroon",
        name: "Aroon",
        short: "Aroon",
        params: &[Param::length("length", "Length", 14)],
        outputs: &[
            Output::new("up", "Aroon up", Plot::Line, LEAF),
            Output::new("down", "Aroon down", Plot::Line, ROSE),
        ],
        levels: &[
            Level {
                value: 70.0,
                name: "Upper",
            },
            Level {
                value: 30.0,
                name: "Lower",
            },
        ],
        build: |p| {
            let n = p.len("length");
            let (mut high, mut low) = (Window::new(n + 1), Window::new(n + 1));
            kernel(move |b, new, out| {
                // Position of the newest extreme among the n + 1 bars = n minus the bars since it.
                let at = |w: Option<&[f64]>, beats: fn(f64, f64) -> bool| {
                    w.map_or(f64::NAN, |w| {
                        let best =
                            (1..w.len()).fold(0, |i, j| if beats(w[i], w[j]) { i } else { j });
                        100.0 * best as f64 / n as f64
                    })
                };
                out[0] = at(high.step(b.h, new), |a, b| a > b);
                out[1] = at(low.step(b.l, new), |a, b| a < b);
            })
        },
        ..BASE
    },
];

#[derive(Clone, Copy)]
struct Super {
    close: f64,
    atr: f64,
    upper: f64,
    lower: f64,
    up: bool,
}

#[derive(Clone, Copy, Default)]
struct Sar {
    /// Bars seen, up to 2.
    bars: u8,
    rising: bool,
    sar: f64,
    extreme: f64,
    accel: f64,
    close: f64,
    /// The last two bars, newest first.
    high: [f64; 2],
    low: [f64; 2],
}

#[derive(Clone, Copy)]
struct PivotState {
    whole: bool,
    ohlc: [f64; 4],
    levels: [f64; 11],
}

fn hold(last: &mut Cell<f64>, x: f64, new: bool) -> f64 {
    let before = last.begin(new);
    last.set(if x.is_finite() { x } else { before })
}

/// P, R1..R5, S1..S5 from the previous period's prices and this period's open. Formulas from
/// TradingView's help page "Pivot Points Standard".
fn pivot_levels(kind: &str, [o, h, l, c]: [f64; 4], open: f64) -> [f64; 11] {
    let range = h - l;
    let mid = (h + l + c) / 3.0;
    let mut out = [f64::NAN; 11];
    let mut put = |p: f64, r: &[f64], s: &[f64]| {
        out[0] = p;
        out[1..=r.len()].copy_from_slice(r);
        out[6..6 + s.len()].copy_from_slice(s);
    };
    match kind {
        "Fibonacci" => {
            let k = [0.382, 0.618, 1.0];
            put(
                mid,
                &k.map(|k| mid + k * range),
                &k.map(|k| mid - k * range),
            );
        }
        "Woodie" => {
            let p = (h + l + 2.0 * open) / 4.0;
            let (r3, s3) = (h + 2.0 * (p - l), l - 2.0 * (h - p));
            put(
                p,
                &[2.0 * p - l, p + range, r3, r3 + range],
                &[2.0 * p - h, p - range, s3, s3 - range],
            );
        }
        "Classic" => put(
            mid,
            &[
                2.0 * mid - l,
                mid + range,
                mid + 2.0 * range,
                mid + 3.0 * range,
            ],
            &[
                2.0 * mid - h,
                mid - range,
                mid - 2.0 * range,
                mid - 3.0 * range,
            ],
        ),
        "DM" => {
            let x = if o == c {
                h + l + 2.0 * c
            } else if c > o {
                2.0 * h + l + c
            } else {
                2.0 * l + h + c
            };
            put(x / 4.0, &[x / 2.0 - l], &[x / 2.0 - h]);
        }
        "Camarilla" => {
            let k = [12.0, 6.0, 4.0, 2.0].map(|d| 1.1 * range / d);
            let r5 = h / l * c;
            let [r1, r2, r3, r4] = k.map(|k| c + k);
            let [s1, s2, s3, s4] = k.map(|k| c - k);
            put(mid, &[r1, r2, r3, r4, r5], &[s1, s2, s3, s4, c - (r5 - c)]);
        }
        _ => put(
            mid,
            &[
                2.0 * mid - l,
                mid + range,
                2.0 * mid + (h - 2.0 * l),
                3.0 * mid + (h - 3.0 * l),
                4.0 * mid + (h - 4.0 * l),
            ],
            &[
                2.0 * mid - h,
                mid - range,
                2.0 * mid - (2.0 * h - l),
                3.0 * mid - (3.0 * h - l),
                4.0 * mid - (4.0 * h - l),
            ],
        ),
    }
    out
}
