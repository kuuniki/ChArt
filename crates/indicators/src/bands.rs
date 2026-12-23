use crate::{
    Fill, Format, Group, Meta, Output, Pane, Param, Plot, Segment, Source, kernel,
    palette::*,
    ta::{Atr, Donchian, Ma, Smooth, TrueRange, Window, linreg, mean, mean_stdev},
};

const BASE: Meta = Meta {
    group: Group::Bands,
    pane: Pane::Overlay,
    format: Format::Price,
    ..Meta::BASE
};

const MULT: (f64, f64, f64) = (0.01, 100.0, 0.1);

const fn band(plot: Plot, basis: &'static str, edge: &'static str) -> [Output; 3] {
    [
        Output::new("basis", "Basis", plot, basis),
        Output::new("upper", "Upper", plot, edge),
        Output::new("lower", "Lower", plot, edge),
    ]
}

const FILL: &[Fill] = &[Fill {
    a: "upper",
    b: "lower",
    color: SKY,
    color_down: SKY,
}];

pub const ALL: &[Meta] = &[
    Meta {
        id: "bb",
        name: "Bollinger Bands",
        short: "BB",
        params: &[
            Param::length("length", "Length", 20),
            Param::choice("ma", "Basis average", "SMA", Ma::NAMES),
            Param::float("mult", "Deviations", 2.0, MULT),
            Param::source(Source::Close),
        ],
        outputs: &band(Plot::Line, HONEY, SKY),
        fills: FILL,
        build: |p| {
            let n = p.len("length");
            let mut ma = Ma::new(p.choice("ma"), n);
            let mut w = Window::new(n);
            let (mult, src) = (p.float("mult"), p.source());
            kernel(move |b, new, out| {
                let x = src.of(b);
                let basis = ma.step(x, b.v, new);
                let dev = w.step(x, new).map_or(f64::NAN, |w| mult * mean_stdev(w).1);
                out.copy_from_slice(&[basis, basis + dev, basis - dev]);
            })
        },
        ..BASE
    },
    Meta {
        id: "kc",
        name: "Keltner Channels",
        short: "KC",
        params: &[
            Param::length("length", "Length", 20),
            Param::float("mult", "Multiplier", 2.0, MULT),
            Param::choice("ma", "Basis average", "EMA", &["EMA", "SMA"]),
            Param::choice(
                "range",
                "Band width",
                "Average true range",
                &["Average true range", "True range", "Range"],
            ),
            Param::length("atr", "ATR length", 10),
            Param::source(Source::Close),
        ],
        outputs: &band(Plot::Line, HONEY, SKY),
        fills: FILL,
        build: |p| {
            let n = p.len("length");
            let mut ma = Ma::new(p.choice("ma"), n);
            let (mult, src) = (p.float("mult"), p.source());
            let mut tr = TrueRange::new(true);
            let mut atr = Atr::new(p.len("atr"));
            let mut range = Smooth::rma(n);
            let style = p.choice("range");
            kernel(move |b, new, out| {
                let basis = ma.step(src.of(b), b.v, new);
                let width = mult
                    * match style {
                        "True range" => tr.step(b, new),
                        "Range" => range.step(b.h - b.l, new),
                        _ => atr.step(b, new),
                    };
                out.copy_from_slice(&[basis, basis + width, basis - width]);
            })
        },
        ..BASE
    },
    Meta {
        id: "donchian",
        name: "Donchian Channels",
        short: "DC",
        params: &[Param::length("length", "Length", 20)],
        outputs: &band(Plot::Line, HONEY, SKY),
        fills: FILL,
        build: |p| {
            let mut d = Donchian::new(p.len("length"));
            kernel(move |b, new, out| {
                let (h, l) = d.step(b, new);
                out.copy_from_slice(&[(h + l) / 2.0, h, l]);
            })
        },
        ..BASE
    },
    Meta {
        id: "linreg",
        name: "Linear regression channel",
        short: "LinReg",
        params: &[
            Param::int("length", "Length", 100, 2, crate::MAX_LENGTH),
            Param::float("upper", "Upper deviations", 2.0, MULT),
            Param::float("lower", "Lower deviations", 2.0, MULT),
            Param::source(Source::Close),
        ],
        outputs: &[
            Output::new("basis", "Basis", Plot::Segment, HONEY),
            Output::new("upper", "Upper", Plot::Segment, SKY),
            Output::new("lower", "Lower", Plot::Segment, SKY),
            Output::new("slope", "Slope per bar", Plot::Hidden, ASH),
            Output::new("r", "Pearson's R", Plot::Hidden, ASH),
        ],
        fills: FILL,
        build: |p| {
            let n = p.len("length");
            let (up, down, src) = (p.float("upper"), p.float("lower"), p.source());
            let mut w = Window::new(n);
            kernel(move |b, new, out| {
                let Some(w) = w.step(src.of(b), new) else {
                    return out.fill(f64::NAN);
                };
                let (first, slope) = linreg(w);
                let my = mean(w);
                let (mut rest, mut total) = (0.0, 0.0);
                for (i, y) in w.iter().enumerate() {
                    let e = y - (first + slope * i as f64);
                    rest += e * e;
                    total += (y - my) * (y - my);
                }
                // The channel divides by n - 1, unlike ta.stdev.
                let dev = (rest / (n as f64 - 1.0)).sqrt();
                let end = first + slope * (n as f64 - 1.0);
                let r = if total == 0.0 {
                    0.0
                } else {
                    (1.0 - rest / total).max(0.0).sqrt().copysign(slope)
                };
                out.copy_from_slice(&[end, end + up * dev, end - down * dev, slope, r]);
            })
        },
        segments: Some(|p, out| {
            let back = p.len("length") - 1;
            let line = |i: usize, output| Segment {
                output,
                bars_back: back,
                from: out[i] - out[3] * back as f64,
                to: out[i],
            };
            vec![line(0, "basis"), line(1, "upper"), line(2, "lower")]
        }),
        ..BASE
    },
];
