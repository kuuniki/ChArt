//! Zones and turning points: things that are drawn as shapes instead of lines.

use crate::{
    Bar, Extend, Form, Format, Group, Ink, Kernel, Meta, Output, Pane, Param, Params, Place, Plot,
    Shape, Sign, Stroke, Words,
    palette::*,
    ta::{Atr, Cell},
};

const BASE: Meta = Meta {
    group: Group::Structure,
    pane: Pane::Overlay,
    format: Format::Price,
    ..Meta::BASE
};

/// More than fit on a screen only cost time.
const MOST_SHAPES: usize = 200;

pub const ALL: &[Meta] = &[
    Meta {
        id: "fvg",
        name: "Fair value gaps",
        short: "FVG",
        params: &[
            Param::float(
                "size",
                "Smallest gap (times the ATR)",
                0.25,
                (0.0, 10.0, 0.05),
            ),
            Param::choice(
                "end",
                "A gap ends when a bar",
                "trades through it",
                &["touches it", "trades through it", "closes through it"],
            ),
            Param::switch("keep", "Keep gaps that have ended", false),
        ],
        outputs: &[
            Output::new("up", "Gap up", Plot::Shape, LEAF),
            Output::new("down", "Gap down", Plot::Shape, ROSE),
            Output::signal("new_up", "New gap up", LEAF, Sign::Up, Place::Below).off(),
            Output::signal("new_down", "New gap down", ROSE, Sign::Down, Place::Above).off(),
            Output::signal("back_up", "Back in a gap up", LEAF, Sign::Dot, Place::Below).off(),
            Output::signal(
                "back_down",
                "Back in a gap down",
                ROSE,
                Sign::Dot,
                Place::Above,
            )
            .off(),
        ],
        build: |p| Box::new(Gaps::new(p)),
        ..BASE
    },
    Meta {
        id: "structure",
        name: "Market structure",
        short: "Structure",
        params: &[
            Param::int("bars", "Bars on each side of a turn", 5, 1, 100),
            Param::choice(
                "by",
                "A level breaks when a bar",
                "closes past it",
                &["trades past it", "closes past it"],
            ),
            Param::switch("names", "Name the turns (HH, HL, LH, LL)", true),
        ],
        outputs: &[
            Output::new("break_up", "Break up", Plot::Shape, LEAF),
            Output::new("break_down", "Break down", Plot::Shape, ROSE),
            Output::new("turns", "Turns", Plot::Shape, ASH),
            Output::signal("up", "Broke up", LEAF, Sign::Up, Place::Below).off(),
            Output::signal("down", "Broke down", ROSE, Sign::Down, Place::Above).off(),
            // 1 after a break up, -1 after a break down.
            Output::new("trend", "Trend", Plot::Hidden, ASH),
        ],
        build: |p| Box::new(Structure::new(p)),
        ..BASE
    },
];

fn words(text: &str) -> Words {
    Words {
        text: text.into(),
        size: 10.0,
        ..Words::default()
    }
}

/// 1 where something happens, otherwise no value.
fn when(it: bool) -> f64 {
    if it { 1.0 } else { f64::NAN }
}

#[derive(Debug, Clone, Copy)]
struct Gap {
    up: bool,
    top: f64,
    bottom: f64,
    from: usize,
    ended: Option<usize>,
    /// The price has been inside since it left.
    visited: bool,
}

/// Three bars where the outer two do not overlap: the middle one moved so fast that nobody traded
/// both ways in between. Such a range often gets visited again.
struct Gaps {
    size: f64,
    /// 0 touches, 1 trades through, 2 closes through.
    end: usize,
    keep: bool,
    /// Bars so far.
    count: usize,
    atr: Atr,
    last: Cell<[Option<Bar>; 2]>,
    /// As of the bar before the newest one, and as of the newest one.
    before: Vec<Gap>,
    now: Vec<Gap>,
}

impl Gaps {
    fn new(p: &Params) -> Self {
        Self {
            size: p.float("size"),
            end: p.index("end"),
            keep: p.bool("keep"),
            count: 0,
            atr: Atr::new(14),
            last: Cell::new([None; 2]),
            before: Vec::new(),
            now: Vec::new(),
        }
    }
}

impl Kernel for Gaps {
    fn step(&mut self, b: &Bar, new: bool, out: &mut [f64]) {
        if new {
            self.count += 1;
            std::mem::swap(&mut self.before, &mut self.now);
        }
        let at = self.count - 1;
        self.now.clone_from(&self.before);
        let atr = self.atr.step(b, new);
        let [two, one] = self.last.begin(new);
        self.last.set([one, Some(*b)]);

        let mut back = [false; 2];
        for gap in self.now.iter_mut().filter(|g| g.ended.is_none()) {
            let (edge, far) = if gap.up {
                (gap.top, gap.bottom)
            } else {
                (gap.bottom, gap.top)
            };
            let reach = if gap.up { b.l } else { b.h };
            let past = |price: f64, level: f64| if gap.up { price < level } else { price > level };
            if past(reach, edge) {
                back[usize::from(!gap.up)] |= !gap.visited;
                gap.visited = true;
            }
            let over = match self.end {
                0 => past(reach, edge),
                1 => past(reach, far),
                _ => past(b.c, far),
            };
            if over {
                gap.ended = Some(at);
            }
        }
        if !self.keep {
            self.now.retain(|g| g.ended.is_none());
        }

        let mut made = [false; 2];
        if let (Some(two), Some(_)) = (two, one)
            && atr.is_finite()
        {
            for (up, top, bottom) in [(true, b.l, two.h), (false, two.l, b.h)] {
                if top > bottom && top - bottom >= self.size * atr {
                    made[usize::from(!up)] = true;
                    self.now.push(Gap {
                        up,
                        top,
                        bottom,
                        from: at - 1,
                        ended: None,
                        visited: false,
                    });
                }
            }
        }
        if self.now.len() > MOST_SHAPES {
            self.now.drain(..self.now.len() - MOST_SHAPES);
        }
        let none = f64::NAN;
        out.copy_from_slice(&[
            none,
            none,
            when(made[0]),
            when(made[1]),
            when(back[0]),
            when(back[1]),
        ]);
    }

    fn shapes(&self) -> Vec<Shape> {
        let shape = |g: &Gap| Shape {
            output: if g.up { "up" } else { "down" },
            main: false,
            form: Form::Box {
                at: [
                    g.from as f64,
                    g.top,
                    g.ended.unwrap_or(self.count - 1) as f64,
                    g.bottom,
                ],
                stroke: None,
                fill: Some(Ink::Own),
                extend: if g.ended.is_some() {
                    Extend::None
                } else {
                    Extend::Right
                },
                words: None,
            },
        };
        self.now.iter().map(shape).collect()
    }
}

#[derive(Debug, Clone, Copy)]
struct Turn {
    at: usize,
    price: f64,
    broken: bool,
}

#[derive(Debug, Clone, Copy, Default)]
struct Swings {
    high: Option<Turn>,
    low: Option<Turn>,
    /// 1, -1, or 0 before the first break.
    trend: i8,
}

/// Highs and lows that stand out, and the moments when price closes past the latest one. A break in
/// the direction of the trend is a "BOS" (break of structure), the first one against it a "CHoCH"
/// (change of character).
struct Structure {
    side: usize,
    by_close: bool,
    names: bool,
    count: usize,
    /// The last `2 * side + 1` bars, the newest one at the end.
    bars: Vec<Bar>,
    swings: Cell<Swings>,
    before: Vec<Shape>,
    now: Vec<Shape>,
}

impl Structure {
    fn new(p: &Params) -> Self {
        Self {
            side: p.len("bars"),
            by_close: p.index("by") == 1,
            names: p.bool("names"),
            count: 0,
            bars: Vec::new(),
            swings: Cell::new(Swings::default()),
            before: Vec::new(),
            now: Vec::new(),
        }
    }

    /// The bar in the middle, when its `price` is beyond that of all others. Of equal highs the
    /// last one counts, as with Pine's `ta.pivothigh`.
    fn turn(&self, price: impl Fn(&Bar) -> f64) -> Option<Turn> {
        let middle = self.bars.get(self.side)?;
        if self.bars.len() < 2 * self.side + 1 {
            return None;
        }
        let top = price(middle);
        let (left, right) = (&self.bars[..self.side], &self.bars[self.side + 1..]);
        let stands = left.iter().all(|b| price(b) <= top) && right.iter().all(|b| price(b) < top);
        stands.then_some(Turn {
            at: self.count - 1 - self.side,
            price: top,
            broken: false,
        })
    }

    fn name(&mut self, turn: Turn, above: bool, text: &'static str) {
        if self.names {
            self.now.push(Shape {
                output: "turns",
                main: false,
                form: Form::Label {
                    x: turn.at as f64,
                    y: turn.price,
                    place: if above { Place::Above } else { Place::Below },
                    style: "none".into(),
                    ink: None,
                    words: words(text),
                    tip: String::new(),
                },
            });
        }
    }
}

impl Kernel for Structure {
    fn step(&mut self, b: &Bar, new: bool, out: &mut [f64]) {
        if new {
            self.count += 1;
            std::mem::swap(&mut self.before, &mut self.now);
            if self.bars.len() == 2 * self.side + 1 {
                self.bars.remove(0);
            }
        } else {
            self.bars.pop();
        }
        self.bars.push(*b);
        self.now.clone_from(&self.before);
        let mut s = self.swings.begin(new);

        let (up, down) = if self.by_close {
            (b.c, b.c)
        } else {
            (b.h, b.l)
        };
        let mut broke = [false; 2];
        for (i, rising) in [true, false].into_iter().enumerate() {
            let swing = if rising { &mut s.high } else { &mut s.low };
            let Some(turn) = swing.filter(|t| !t.broken) else {
                continue;
            };
            if if rising {
                up > turn.price
            } else {
                down < turn.price
            } {
                *swing = Some(Turn {
                    broken: true,
                    ..turn
                });
                broke[i] = true;
                let way = if rising { 1 } else { -1 };
                self.now.push(Shape {
                    output: if rising { "break_up" } else { "break_down" },
                    main: false,
                    form: Form::Line {
                        at: [
                            turn.at as f64,
                            turn.price,
                            (self.count - 1) as f64,
                            turn.price,
                        ],
                        stroke: Stroke {
                            width: 1.0,
                            ..Stroke::default()
                        },
                        extend: Extend::None,
                        heads: [false; 2],
                        words: Some(Words {
                            down: way,
                            ..words(if s.trend == -way { "CHoCH" } else { "BOS" })
                        }),
                    },
                });
                s.trend = way;
            }
        }

        if let Some(turn) = self.turn(|b| b.h) {
            let higher = s.high.is_none_or(|h| turn.price > h.price);
            if s.high.is_some() {
                self.name(turn, true, if higher { "HH" } else { "LH" });
            }
            s.high = Some(turn);
        }
        if let Some(turn) = self.turn(|b| -b.l) {
            let turn = Turn {
                price: -turn.price,
                ..turn
            };
            let lower = s.low.is_none_or(|l| turn.price < l.price);
            if s.low.is_some() {
                self.name(turn, false, if lower { "LL" } else { "HL" });
            }
            s.low = Some(turn);
        }
        self.swings.set(s);
        if self.now.len() > MOST_SHAPES {
            self.now.drain(..self.now.len() - MOST_SHAPES);
        }
        let none = f64::NAN;
        out.copy_from_slice(&[
            none,
            none,
            none,
            when(broke[0]),
            when(broke[1]),
            f64::from(s.trend),
        ]);
    }

    fn shapes(&self) -> Vec<Shape> {
        self.now.clone()
    }
}
