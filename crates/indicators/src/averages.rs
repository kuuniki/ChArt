use crate::{
    Format, Group, Meta, Output, Pane, Param, Params, Plot, Source, kernel,
    palette::*,
    ta::{Cell, Lag, Smooth, Vwma, Window, linreg, prev},
};

const BASE: Meta = Meta {
    group: Group::Averages,
    pane: Pane::Overlay,
    format: Format::Price,
    ..Meta::BASE
};

const fn line(color: &'static str) -> Output {
    Output::new("ma", "Average", Plot::Line, color)
}

const CLOSE: Param = Param::source(Source::Close);

/// An average of one source over one length.
fn simple(
    p: &Params,
    mut f: impl FnMut(f64, bool) -> f64 + Send + 'static,
) -> Box<dyn crate::Kernel> {
    let src = p.source();
    kernel(move |b, new, out| out[0] = f(src.of(b), new))
}

pub const ALL: &[Meta] = &[
    Meta {
        id: "sma",
        name: "Simple moving average",
        short: "SMA",
        params: &[Param::length("length", "Length", 9), CLOSE],
        outputs: &[line(SKY)],
        build: |p| {
            let mut w = Window::new(p.len("length"));
            simple(p, move |x, new| w.mean(x, new))
        },
        ..BASE
    },
    Meta {
        id: "ema",
        name: "Exponential moving average",
        short: "EMA",
        params: &[Param::length("length", "Length", 9), CLOSE],
        outputs: &[line(HONEY)],
        build: |p| {
            let mut e = Smooth::ema(p.len("length"));
            simple(p, move |x, new| e.step(x, new))
        },
        ..BASE
    },
    Meta {
        id: "rma",
        name: "Smoothed moving average (Wilder)",
        short: "RMA",
        params: &[Param::length("length", "Length", 7), CLOSE],
        outputs: &[line(CLAY)],
        build: |p| {
            let mut e = Smooth::rma(p.len("length"));
            simple(p, move |x, new| e.step(x, new))
        },
        ..BASE
    },
    Meta {
        id: "wma",
        name: "Weighted moving average",
        short: "WMA",
        params: &[Param::length("length", "Length", 9), CLOSE],
        outputs: &[line(TEAL)],
        build: |p| {
            let mut w = Window::new(p.len("length"));
            simple(p, move |x, new| w.weighted(x, new))
        },
        ..BASE
    },
    Meta {
        id: "hma",
        name: "Hull moving average",
        short: "HMA",
        params: &[
            Param::int("length", "Length", 9, 2, crate::MAX_LENGTH),
            CLOSE,
        ],
        outputs: &[line(PLUM)],
        build: |p| {
            let n = p.len("length");
            let mut half = Window::new(n / 2);
            let mut full = Window::new(n);
            let mut smooth = Window::new(n.isqrt());
            simple(p, move |x, new| {
                let raw = 2.0 * half.weighted(x, new) - full.weighted(x, new);
                smooth.weighted(raw, new)
            })
        },
        ..BASE
    },
    Meta {
        id: "vwma",
        name: "Volume weighted moving average",
        short: "VWMA",
        uses_volume: true,
        params: &[Param::length("length", "Length", 20), CLOSE],
        outputs: &[line(SKY)],
        build: |p| {
            let mut w = Vwma::new(p.len("length"));
            let src = p.source();
            kernel(move |b, new, out| out[0] = w.step(src.of(b), b.v, new))
        },
        ..BASE
    },
    Meta {
        id: "dema",
        name: "Double exponential moving average",
        short: "DEMA",
        params: &[Param::length("length", "Length", 9), CLOSE],
        outputs: &[line(PINK)],
        build: |p| {
            let mut e = [(); 2].map(|()| Smooth::ema(p.len("length")));
            simple(p, move |x, new| {
                let a = e[0].step(x, new);
                let b = e[1].step(a, new);
                2.0 * a - b
            })
        },
        ..BASE
    },
    Meta {
        id: "tema",
        name: "Triple exponential moving average",
        short: "TEMA",
        params: &[Param::length("length", "Length", 9), CLOSE],
        outputs: &[line(LINEN)],
        build: |p| {
            let mut e = [(); 3].map(|()| Smooth::ema(p.len("length")));
            simple(p, move |x, new| {
                let a = e[0].step(x, new);
                let b = e[1].step(a, new);
                let c = e[2].step(b, new);
                3.0 * (a - b) + c
            })
        },
        ..BASE
    },
    Meta {
        id: "kama",
        name: "Kaufman's adaptive moving average",
        short: "KAMA",
        params: &[
            Param::length("length", "Efficiency length", 10),
            Param::length("fast", "Fast length", 2),
            Param::length("slow", "Slow length", 30),
            CLOSE,
        ],
        outputs: &[line(TEAL)],
        build: |p| {
            let n = p.len("length");
            let fast = 2.0 / (p.len("fast") as f64 + 1.0);
            let slow = 2.0 / (p.len("slow") as f64 + 1.0);
            let (mut lag, mut path, mut last) = (Lag::new(n), Window::new(n), prev());
            let mut value: Cell<f64> = prev();
            simple(p, move |x, new| {
                let change = (x - lag.step(x, new)).abs();
                let travelled = path.sum((x - last.swap(x, new)).abs(), new);
                let before = value.begin(new);
                let er = if travelled == 0.0 {
                    0.0
                } else {
                    change / travelled
                };
                let k = er * (fast - slow) + slow;
                let k = k * k;
                let from = if before.is_nan() { x } else { before };
                value.set(k * x + (1.0 - k) * from)
            })
        },
        ..BASE
    },
    Meta {
        id: "lsma",
        name: "Least squares moving average",
        short: "LSMA",
        params: &[
            Param::length("length", "Length", 25),
            Param::int("offset", "Offset", 0, -500, 500),
            CLOSE,
        ],
        outputs: &[line(CLAY)],
        build: |p| {
            let n = p.len("length");
            let at = (n as i64 - 1 - p.int("offset")) as f64;
            let mut w = Window::new(n);
            simple(p, move |x, new| {
                w.step(x, new).map_or(f64::NAN, |w| {
                    let (first, slope) = linreg(w);
                    first + slope * at
                })
            })
        },
        ..BASE
    },
];
