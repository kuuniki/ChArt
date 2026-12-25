use crate::{
    Bar, Coloring, Fill, Format, Group, Level, Meta, Output, Pane, Param, Plot, Source,
    calendar::Period,
    kernel,
    palette::*,
    ta::{Anchor, Cell, Ma, Window, above, prev},
    trend::OPEN_HOUR,
};

const BASE: Meta = Meta {
    group: Group::Volume,
    uses_volume: true,
    ..Meta::BASE
};

const ZERO: &[Level] = &[Level {
    value: 0.0,
    name: "Zero",
}];

pub const ALL: &[Meta] = &[
    Meta {
        id: "volume",
        name: "Volume",
        short: "Vol",
        upright: true,
        format: Format::Volume,
        params: &[
            Param::length("length", "Average length", 20),
            Param::choice("ma", "Average", "SMA", &["SMA", "EMA", "RMA", "WMA"]),
        ],
        outputs: &[
            Output::new("volume", "Volume", Plot::Histogram, LEAF).colored(Coloring::Candle, ROSE),
            Output::new("ma", "Average", Plot::Line, HONEY),
        ],
        build: |p| {
            let mut ma = Ma::new(p.choice("ma"), p.len("length"));
            kernel(move |b, new, out| out.copy_from_slice(&[b.v, ma.step(b.v, b.v, new)]))
        },
        ..BASE
    },
    Meta {
        id: "vwap",
        name: "Volume weighted average price",
        short: "VWAP",
        pane: Pane::Overlay,
        format: Format::Price,
        params: &[
            Param::choice(
                "anchor",
                "Starts again every",
                "Session",
                &["Session", "Week", "Month", "Quarter", "Year"],
            ),
            Param::float("mult", "Band deviations", 1.0, (0.01, 100.0, 0.1)),
            Param::source(Source::Hlc3),
            OPEN_HOUR,
        ],
        outputs: &[
            // Neutral, so that it is never taken for one of the averages around it.
            Output::new("vwap", "VWAP", Plot::Line, LINEN),
            Output::new("upper", "Upper", Plot::Line, ASH),
            Output::new("lower", "Lower", Plot::Line, ASH),
        ],
        fills: &[Fill::new("upper", "lower", ASH, ASH)],
        build: |p| {
            let period = match p.choice("anchor") {
                "Week" => Period::Week,
                "Month" => Period::Month,
                "Quarter" => Period::Quarter,
                "Year" => Period::Year,
                _ => Period::Day,
            };
            let mut anchor = Anchor::new(period, p.days());
            let (mult, src) = (p.float("mult"), p.source());
            // Volume, mean and summed squared deviation (Welford's weighted update).
            let mut state = Cell::new([0.0; 3]);
            kernel(move |b, new, out| {
                let (opens, whole) = anchor.step(b.t, new);
                let before = state.begin(new);
                let [mut volume, mut mean, mut squares] = if opens { [0.0; 3] } else { before };
                let x = src.of(b);
                if volume == 0.0 {
                    // Exact, so the first bar's bands sit on the line instead of a rounding error away.
                    mean = x;
                }
                if b.v > 0.0 {
                    volume += b.v;
                    let d = x - mean;
                    mean += d * b.v / volume;
                    squares += b.v * d * (x - mean);
                }
                state.set([volume, mean, squares]);
                if !whole || volume == 0.0 {
                    return out.fill(f64::NAN);
                }
                let dev = mult * (squares.max(0.0) / volume).sqrt();
                out.copy_from_slice(&[mean, mean + dev, mean - dev]);
            })
        },
        ..BASE
    },
    Meta {
        id: "obv",
        name: "On balance volume",
        short: "OBV",
        format: Format::Volume,
        cumulative: true,
        outputs: &[Output::new("obv", "OBV", Plot::Line, SKY)],
        build: |_| {
            let (mut close, mut total) = (prev(), Cell::new(0.0));
            kernel(move |b, new, out| {
                let c = close.swap(b.c, new);
                let flow = if b.c > c {
                    b.v
                } else if b.c < c {
                    -b.v
                } else {
                    0.0
                };
                let before = total.begin(new);
                out[0] = total.set(before + flow);
            })
        },
        ..BASE
    },
    Meta {
        id: "mfi",
        name: "Money flow index",
        short: "MFI",
        params: &[
            Param::length("length", "Length", 14),
            Param::source(Source::Hlc3),
        ],
        outputs: &[Output::new("mfi", "MFI", Plot::Line, PLUM)],
        levels: &[
            Level {
                value: 80.0,
                name: "Overbought",
            },
            Level {
                value: 50.0,
                name: "Middle",
            },
            Level {
                value: 20.0,
                name: "Oversold",
            },
        ],
        build: |p| {
            let n = p.len("length");
            let (mut last, mut up, mut down) = (prev(), Window::new(n), Window::new(n));
            let src = p.source();
            kernel(move |b, new, out| {
                let x = src.of(b);
                let was = last.swap(x, new);
                let (gain, loss) = if was.is_nan() {
                    (was, was)
                } else if above(x, was, x) {
                    (x * b.v, 0.0)
                } else if above(was, x, x) {
                    (0.0, x * b.v)
                } else {
                    (0.0, 0.0)
                };
                let ratio = up.sum(gain, new) / down.sum(loss, new);
                out[0] = 100.0 - 100.0 / (1.0 + ratio);
            })
        },
        ..BASE
    },
    Meta {
        id: "cmf",
        name: "Chaikin money flow",
        short: "CMF",
        params: &[Param::length("length", "Length", 20)],
        outputs: &[Output::new("cmf", "CMF", Plot::Line, LEAF)],
        levels: ZERO,
        build: |p| {
            let n = p.len("length");
            let (mut flow, mut volume) = (Window::new(n), Window::new(n));
            kernel(move |b, new, out| {
                out[0] = flow.sum(money_flow(b), new) / volume.sum(b.v, new);
            })
        },
        ..BASE
    },
    Meta {
        id: "ad",
        name: "Accumulation/distribution",
        short: "A/D",
        format: Format::Volume,
        cumulative: true,
        outputs: &[Output::new("ad", "A/D", Plot::Line, TEAL)],
        build: |_| {
            let mut total = Cell::new(0.0);
            kernel(move |b, new, out| {
                let before = total.begin(new);
                out[0] = total.set(before + money_flow(b));
            })
        },
        ..BASE
    },
];

/// Volume weighted by where the close sits in the bar's range, -1 to 1.
fn money_flow(b: &Bar) -> f64 {
    if b.h == b.l {
        0.0
    } else {
        (2.0 * b.c - b.l - b.h) / (b.h - b.l) * b.v
    }
}
