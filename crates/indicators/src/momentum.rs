use crate::{
    Coloring, Format, Group, Level, Meta, Output, Param, Plot, Source, kernel,
    palette::*,
    ta::{Atr, Donchian, Lag, Ma, Rsi, Smooth, Stoch, TrueRange, Window, mean, mean_stdev, prev},
};

const BASE: Meta = Meta {
    group: Group::Momentum,
    ..Meta::BASE
};

const VOLATILITY: Meta = Meta {
    group: Group::Volatility,
    ..Meta::BASE
};

const ZERO: &[Level] = &[level(0.0, "Zero")];
const CLOSE: Param = Param::source(Source::Close);

const fn level(value: f64, name: &'static str) -> Level {
    Level { value, name }
}

const fn line(id: &'static str, name: &'static str, color: &'static str) -> Output {
    Output::new(id, name, Plot::Line, color)
}

pub const ALL: &[Meta] = &[
    Meta {
        id: "rsi",
        name: "Relative strength index",
        short: "RSI",
        params: &[
            Param::length("length", "Length", 14),
            CLOSE,
            Param::choice("ma", "Smoothing average", "SMA", Ma::NAMES),
            Param::length("ma_length", "Smoothing length", 14),
        ],
        outputs: &[line("rsi", "RSI", PLUM), line("ma", "Average", HONEY)],
        levels: &[
            level(70.0, "Overbought"),
            level(50.0, "Middle"),
            level(30.0, "Oversold"),
        ],
        build: |p| {
            let mut rsi = Rsi::new(p.len("length"));
            let mut ma = Ma::new(p.choice("ma"), p.len("ma_length"));
            let src = p.source();
            kernel(move |b, new, out| {
                out[0] = rsi.step(src.of(b), new);
                out[1] = ma.step(out[0], b.v, new);
            })
        },
        ..BASE
    },
    Meta {
        id: "stoch",
        name: "Stochastic",
        short: "Stoch",
        params: &[
            Param::length("k", "%K length", 14),
            Param::length("smooth", "%K smoothing", 1),
            Param::length("d", "%D smoothing", 3),
        ],
        outputs: &[line("k", "%K", SKY), line("d", "%D", CLAY)],
        levels: &[
            level(80.0, "Overbought"),
            level(50.0, "Middle"),
            level(20.0, "Oversold"),
        ],
        build: |p| {
            let mut stoch = Stoch::new(p.len("k"));
            let mut k = Window::new(p.len("smooth"));
            let mut d = Window::new(p.len("d"));
            kernel(move |b, new, out| {
                out[0] = k.mean(stoch.step(b.c, b.h, b.l, new), new);
                out[1] = d.mean(out[0], new);
            })
        },
        ..BASE
    },
    Meta {
        id: "stochrsi",
        name: "Stochastic RSI",
        short: "Stoch RSI",
        params: &[
            Param::length("k", "%K smoothing", 3),
            Param::length("d", "%D smoothing", 3),
            Param::length("rsi", "RSI length", 14),
            Param::length("stoch", "Stochastic length", 14),
            CLOSE,
        ],
        outputs: &[line("k", "%K", SKY), line("d", "%D", CLAY)],
        levels: &[
            level(80.0, "Overbought"),
            level(50.0, "Middle"),
            level(20.0, "Oversold"),
        ],
        build: |p| {
            let mut rsi = Rsi::new(p.len("rsi"));
            let mut stoch = Stoch::new(p.len("stoch"));
            let mut k = Window::new(p.len("k"));
            let mut d = Window::new(p.len("d"));
            let src = p.source();
            kernel(move |b, new, out| {
                let r = rsi.step(src.of(b), new);
                out[0] = k.mean(stoch.step(r, r, r, new), new);
                out[1] = d.mean(out[0], new);
            })
        },
        ..BASE
    },
    Meta {
        id: "macd",
        name: "MACD",
        short: "MACD",
        format: Format::Price,
        params: &[
            Param::length("fast", "Fast length", 12),
            Param::length("slow", "Slow length", 26),
            Param::length("signal", "Signal length", 9),
            Param::choice("ma", "Oscillator average", "EMA", &["EMA", "SMA"]),
            Param::choice("signal_ma", "Signal average", "EMA", &["EMA", "SMA"]),
            CLOSE,
        ],
        outputs: &[
            Output::new("hist", "Histogram", Plot::Histogram, LEAF).colored(Coloring::Sign, ROSE),
            line("macd", "MACD", SKY),
            line("signal", "Signal", CLAY),
        ],
        levels: ZERO,
        build: |p| {
            let mut fast = Ma::new(p.choice("ma"), p.len("fast"));
            let mut slow = Ma::new(p.choice("ma"), p.len("slow"));
            let mut signal = Ma::new(p.choice("signal_ma"), p.len("signal"));
            let src = p.source();
            kernel(move |b, new, out| {
                let x = src.of(b);
                let m = fast.step(x, b.v, new) - slow.step(x, b.v, new);
                let s = signal.step(m, b.v, new);
                out.copy_from_slice(&[m - s, m, s]);
            })
        },
        ..BASE
    },
    Meta {
        id: "cci",
        name: "Commodity channel index",
        short: "CCI",
        params: &[
            Param::length("length", "Length", 20),
            Param::source(Source::Hlc3),
        ],
        outputs: &[line("cci", "CCI", SKY)],
        levels: &[
            level(100.0, "Upper"),
            level(0.0, "Zero"),
            level(-100.0, "Lower"),
        ],
        build: |p| {
            let mut w = Window::new(p.len("length"));
            let src = p.source();
            kernel(move |b, new, out| {
                let x = src.of(b);
                out[0] = w.step(x, new).map_or(f64::NAN, |w| {
                    if w.iter().all(|y| *y == x) {
                        return f64::NAN;
                    }
                    let m = mean(w);
                    let dev = w.iter().map(|y| (y - m).abs()).sum::<f64>() / w.len() as f64;
                    (x - m) / (0.015 * dev)
                });
            })
        },
        ..BASE
    },
    Meta {
        id: "willr",
        name: "Williams %R",
        short: "%R",
        params: &[Param::length("length", "Length", 14), CLOSE],
        outputs: &[line("r", "%R", PLUM)],
        levels: &[
            level(-20.0, "Overbought"),
            level(-50.0, "Middle"),
            level(-80.0, "Oversold"),
        ],
        build: |p| {
            let mut d = Donchian::new(p.len("length"));
            let src = p.source();
            kernel(move |b, new, out| {
                let (h, l) = d.step(b, new);
                out[0] = 100.0 * (src.of(b) - h) / (h - l);
            })
        },
        ..BASE
    },
    Meta {
        id: "roc",
        name: "Rate of change",
        short: "ROC",
        params: &[Param::length("length", "Length", 9), CLOSE],
        outputs: &[line("roc", "ROC", SKY)],
        levels: ZERO,
        build: |p| {
            let mut lag = Lag::new(p.len("length"));
            let src = p.source();
            kernel(move |b, new, out| {
                let x = src.of(b);
                let then = lag.step(x, new);
                out[0] = 100.0 * (x - then) / then;
            })
        },
        ..BASE
    },
    Meta {
        id: "mom",
        name: "Momentum",
        short: "Mom",
        format: Format::Price,
        params: &[Param::length("length", "Length", 10), CLOSE],
        outputs: &[line("mom", "Momentum", SKY)],
        levels: ZERO,
        build: |p| {
            let mut lag = Lag::new(p.len("length"));
            let src = p.source();
            kernel(move |b, new, out| {
                let x = src.of(b);
                out[0] = x - lag.step(x, new);
            })
        },
        ..BASE
    },
    Meta {
        id: "ao",
        name: "Awesome oscillator",
        short: "AO",
        format: Format::Price,
        params: &[
            Param::length("fast", "Fast length", 5),
            Param::length("slow", "Slow length", 34),
        ],
        outputs: &[Output::new("ao", "AO", Plot::Histogram, LEAF).colored(Coloring::Change, ROSE)],
        levels: ZERO,
        build: |p| {
            let mut fast = Window::new(p.len("fast"));
            let mut slow = Window::new(p.len("slow"));
            kernel(move |b, new, out| {
                let x = Source::Hl2.of(b);
                out[0] = fast.mean(x, new) - slow.mean(x, new);
            })
        },
        ..BASE
    },
    Meta {
        id: "trix",
        name: "TRIX",
        short: "TRIX",
        params: &[Param::length("length", "Length", 18)],
        outputs: &[line("trix", "TRIX", PINK)],
        levels: ZERO,
        build: |p| {
            let mut e = [(); 3].map(|()| Smooth::ema(p.len("length")));
            let mut last = prev();
            kernel(move |b, new, out| {
                let x = e.iter_mut().fold(libm::log(b.c), |x, e| e.step(x, new));
                out[0] = 10_000.0 * (x - last.swap(x, new));
            })
        },
        ..BASE
    },
    Meta {
        id: "uo",
        name: "Ultimate oscillator",
        short: "UO",
        params: &[
            Param::length("fast", "Fast length", 7),
            Param::length("middle", "Middle length", 14),
            Param::length("slow", "Slow length", 28),
        ],
        outputs: &[line("uo", "UO", TEAL)],
        levels: &[
            level(70.0, "Overbought"),
            level(50.0, "Middle"),
            level(30.0, "Oversold"),
        ],
        build: |p| {
            let mut sums = ["fast", "middle", "slow"]
                .map(|id| (Window::new(p.len(id)), Window::new(p.len(id))));
            let mut close = prev();
            kernel(move |b, new, out| {
                let c = close.swap(b.c, new);
                let (pressure, range) = if c.is_nan() {
                    (c, c)
                } else {
                    let low = b.l.min(c);
                    (b.c - low, b.h.max(c) - low)
                };
                let [f, m, s] = sums
                    .each_mut()
                    .map(|(bp, tr)| bp.sum(pressure, new) / tr.sum(range, new));
                out[0] = 100.0 * (4.0 * f + 2.0 * m + s) / 7.0;
            })
        },
        ..BASE
    },
    Meta {
        id: "atr",
        name: "Average true range",
        short: "ATR",
        upright: true,
        format: Format::Price,
        params: &[
            Param::length("length", "Length", 14),
            Param::choice("ma", "Smoothing", "RMA", &["RMA", "SMA", "EMA", "WMA"]),
        ],
        outputs: &[line("atr", "ATR", HONEY)],
        build: |p| {
            let mut tr = TrueRange::new(true);
            let mut ma = Ma::new(p.choice("ma"), p.len("length"));
            kernel(move |b, new, out| out[0] = ma.step(tr.step(b, new), b.v, new))
        },
        ..VOLATILITY
    },
    Meta {
        id: "chop",
        name: "Choppiness index",
        short: "CHOP",
        upright: true,
        params: &[Param::int("length", "Length", 14, 2, crate::MAX_LENGTH)],
        outputs: &[line("chop", "CHOP", SKY)],
        levels: &[
            level(61.8, "Choppy"),
            level(50.0, "Middle"),
            level(38.2, "Trending"),
        ],
        build: |p| {
            let n = p.len("length");
            let mut atr = Atr::new(1);
            let mut sum = Window::new(n);
            let mut range = Donchian::new(n);
            let scale = 100.0 / libm::log10(n as f64);
            kernel(move |b, new, out| {
                let travelled = sum.sum(atr.step(b, new), new);
                let (h, l) = range.step(b, new);
                out[0] = scale * libm::log10(travelled / (h - l));
            })
        },
        ..VOLATILITY
    },
    Meta {
        id: "zscore",
        name: "Z-score",
        short: "Z",
        params: &[
            Param::int("length", "Length", 20, 2, crate::MAX_LENGTH),
            CLOSE,
        ],
        outputs: &[line("z", "Z-score", TEAL)],
        levels: &[
            level(2.0, "Upper"),
            level(0.0, "Mean"),
            level(-2.0, "Lower"),
        ],
        build: |p| {
            let mut w = Window::new(p.len("length"));
            let src = p.source();
            kernel(move |b, new, out| {
                let x = src.of(b);
                out[0] = w.step(x, new).map_or(f64::NAN, |w| {
                    let (m, dev) = mean_stdev(w);
                    (x - m) / dev
                });
            })
        },
        ..VOLATILITY
    },
];
