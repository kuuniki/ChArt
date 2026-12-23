//! `strategy.*`: orders a script places on paper. They fill on the next bar, along the path that
//! TradingView assumes too: first to the end of the bar that is closer to its open.

use wickit_indicators::{Bar, Results, Trade as Deal};

use crate::{names::Table, run::St, value::V};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SizeBy {
    #[default]
    Units,
    Cash,
    Percent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FeeBy {
    #[default]
    Percent,
    Unit,
    Order,
}

/// What `strategy()` says.
#[derive(Debug, Clone)]
pub struct Rules {
    pub capital: f64,
    pub size_by: SizeBy,
    pub size: f64,
    pub pyramiding: usize,
    pub fee_by: FeeBy,
    pub fee: f64,
    /// In ticks.
    pub slippage: f64,
    pub on_close: bool,
    /// Output columns: bought, sold short, closed a long, closed a short.
    pub columns: [u32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Turns an opposite position around and respects the limit on entries.
    Entry,
    /// Only adds and takes away.
    Plain,
    /// Never opens anything.
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Oca {
    None,
    Cancel,
    Reduce,
}

#[derive(Debug, Clone)]
struct Order {
    id: String,
    kind: Kind,
    /// 1 buys, -1 sells.
    way: f64,
    qty: f64,
    limit: f64,
    stop: f64,
    /// A stop-limit order whose stop was reached.
    armed: bool,
    oca: Oca,
    group: String,
    /// The entry that a `Close` closes; empty for all.
    from: String,
}

#[derive(Debug, Clone)]
struct Exit {
    id: String,
    from: String,
    qty: f64,
    percent: f64,
    /// In ticks from the entry.
    profit: f64,
    loss: f64,
    limit: f64,
    stop: f64,
    trail_price: f64,
    trail_points: f64,
    trail_offset: f64,
    /// Best price since the trail began.
    best: f64,
}

#[derive(Debug, Clone)]
struct Lot {
    id: String,
    way: f64,
    qty: f64,
    price: f64,
    bar: usize,
    time: i64,
    fee: f64,
}

#[derive(Debug, Clone)]
struct Trade {
    lot: Lot,
    exit_id: String,
    exit: f64,
    bar: usize,
    time: i64,
    fee: f64,
    profit: f64,
}

#[derive(Debug, Clone, Default)]
struct Book {
    orders: Vec<Order>,
    exits: Vec<Exit>,
    lots: Vec<Lot>,
    net: f64,
    gains: f64,
    losses: f64,
    won: i64,
    lost: i64,
    even: i64,
    peak: f64,
    trough: f64,
    drawdown: f64,
    /// The deepest one as a part of its peak.
    drawdown_part: f64,
    runup: f64,
    /// 0 both, 1 only long, -1 only short.
    allowed: f64,
}

pub struct Broker {
    rules: Rules,
    book: Book,
    trades: Vec<Trade>,
    saved: Option<(Box<Book>, usize)>,
    /// What happened on this bar, in the order of `Rules::columns`.
    marks: [bool; 4],
}

impl Broker {
    pub fn new(rules: Rules) -> Self {
        let book = Book {
            peak: rules.capital,
            trough: rules.capital,
            ..Book::default()
        };
        Self {
            rules,
            book,
            trades: Vec::new(),
            saved: None,
            marks: [false; 4],
        }
    }

    pub fn begin(&mut self, guarded: bool) {
        self.saved = guarded.then(|| (Box::new(self.book.clone()), self.trades.len()));
    }

    pub fn put_back(&mut self) {
        if let Some((book, trades)) = &self.saved {
            self.book = (**book).clone();
            self.trades.truncate(*trades);
        }
    }

    fn size(&self) -> f64 {
        self.book.lots.iter().map(|l| l.way * l.qty).sum()
    }

    fn average(&self) -> f64 {
        let qty: f64 = self.book.lots.iter().map(|l| l.qty).sum();
        self.book.lots.iter().map(|l| l.price * l.qty).sum::<f64>() / qty
    }

    fn open_profit(&self, price: f64) -> f64 {
        self.book
            .lots
            .iter()
            .map(|l| (price - l.price) * l.way * l.qty)
            .sum()
    }

    fn equity(&self, price: f64) -> f64 {
        self.rules.capital + self.book.net + self.open_profit(price)
    }

    fn fee(&self, qty: f64, price: f64) -> f64 {
        match self.rules.fee_by {
            FeeBy::Percent => qty * price * self.rules.fee / 100.0,
            FeeBy::Unit => qty * self.rules.fee,
            FeeBy::Order => self.rules.fee,
        }
    }

    fn default_size(&self, price: f64) -> f64 {
        match self.rules.size_by {
            SizeBy::Units => self.rules.size,
            SizeBy::Cash => self.rules.size / price,
            SizeBy::Percent => self.equity(price).max(0.0) * self.rules.size / 100.0 / price,
        }
    }

    /// Closes up to `qty` of the entries called `from`, oldest first.
    fn close(&mut self, from: &str, mut qty: f64, price: f64, exit_id: &str, at: (usize, i64)) {
        let mut i = 0;
        while i < self.book.lots.len() && qty > 1e-12 {
            if !from.is_empty() && self.book.lots[i].id != from {
                i += 1;
                continue;
            }
            let lot = self.book.lots[i].clone();
            let part = qty.min(lot.qty);
            let share = part / lot.qty;
            let fees = lot.fee * share + self.fee(part, price);
            let profit = (price - lot.price) * lot.way * part - fees;
            self.marks[if lot.way > 0.0 { 2 } else { 3 }] = true;
            self.book.net += profit;
            if profit > 1e-12 {
                self.book.won += 1;
                self.book.gains += profit;
            } else if profit < -1e-12 {
                self.book.lost += 1;
                self.book.losses -= profit;
            } else {
                self.book.even += 1;
            }
            self.trades.push(Trade {
                lot: Lot {
                    qty: part,
                    fee: lot.fee * share,
                    ..lot
                },
                exit_id: exit_id.into(),
                exit: price,
                bar: at.0,
                time: at.1,
                fee: fees,
                profit,
            });
            qty -= part;
            if share > 1.0 - 1e-9 {
                self.book.lots.remove(i);
            } else {
                let l = &mut self.book.lots[i];
                l.qty -= part;
                l.fee *= 1.0 - share;
                i += 1;
            }
        }
        let lots = &self.book.lots;
        self.book
            .exits
            .retain(|e| lots.iter().any(|l| e.from.is_empty() || l.id == e.from));
    }

    fn open(&mut self, id: &str, way: f64, qty: f64, price: f64, at: (usize, i64)) {
        if qty <= 1e-12 {
            return;
        }
        self.marks[if way > 0.0 { 0 } else { 1 }] = true;
        let fee = self.fee(qty, price);
        self.book.lots.push(Lot {
            id: id.into(),
            way,
            qty,
            price,
            bar: at.0,
            time: at.1,
            fee,
        });
    }

    fn execute(&mut self, order: &Order, price: f64, tick: f64, at: (usize, i64)) {
        let price = if order.limit.is_nan() {
            price + order.way * self.rules.slippage * tick
        } else {
            price
        };
        let size = self.size();
        let against = size * order.way < 0.0;
        match order.kind {
            Kind::Close => self.close(&order.from, order.qty, price, &order.id, at),
            Kind::Plain => {
                let closing = if against {
                    order.qty.min(size.abs())
                } else {
                    0.0
                };
                self.close("", closing, price, &order.id, at);
                self.open(&order.id, order.way, order.qty - closing, price, at);
            }
            Kind::Entry => {
                if against {
                    self.close("", f64::INFINITY, price, &order.id, at);
                }
                let forbidden = self.book.allowed * order.way < 0.0;
                if !forbidden && self.book.lots.len() < self.rules.pyramiding.max(1) {
                    self.open(&order.id, order.way, order.qty, price, at);
                }
            }
        }
        match order.oca {
            Oca::None => {}
            Oca::Cancel => self.book.orders.retain(|o| o.group != order.group),
            Oca::Reduce => {
                for o in self
                    .book
                    .orders
                    .iter_mut()
                    .filter(|o| o.group == order.group)
                {
                    o.qty -= order.qty;
                }
                self.book.orders.retain(|o| o.qty > 1e-12);
            }
        }
    }

    /// Fills what the last bar ordered. Runs before the script does.
    pub fn fill(&mut self, st: &mut St) {
        self.marks = [false; 4];
        let bar = *st.bar();
        let at = (st.at(), st.env.clock.opens(bar.t) * 1000);
        let tick = st.env.tick;
        self.walk(&bar, tick, at);
        self.measure(&bar);
    }

    fn walk(&mut self, bar: &Bar, tick: f64, at: (usize, i64)) {
        self.touch(bar.o, bar.o, true, tick, at);
        let (first, second) = if bar.h - bar.o <= bar.o - bar.l {
            (bar.h, bar.l)
        } else {
            (bar.l, bar.h)
        };
        self.touch(bar.o, first, false, tick, at);
        self.touch(first, second, false, tick, at);
        self.touch(second, bar.c, false, tick, at);
    }

    /// The price moves from `from` to `to`. Fills everything on its way, nearest first.
    fn touch(&mut self, from: f64, to: f64, opening: bool, tick: f64, at: (usize, i64)) {
        let mut price = from;
        for _ in 0..200 {
            let order = self
                .book
                .orders
                .iter()
                .enumerate()
                .filter_map(|(i, o)| Some((i, reach(o, price, to, opening)?)));
            let order = order.min_by(|a, b| (a.1 - price).abs().total_cmp(&(b.1 - price).abs()));
            let exit = self.next_exit(price, to, opening, tick);
            let gap = |p: Option<f64>| p.map_or(f64::INFINITY, |p| (p - price).abs());
            if exit
                .as_ref()
                .is_some_and(|e| gap(Some(e.0)) < gap(order.map(|o| o.1)))
            {
                let (p, id, from, qty) = exit.expect("checked just now");
                price = p;
                self.book.exits.retain(|e| e.id != id || e.from != from);
                self.close(&from, qty, p, &id, at);
                continue;
            }
            let Some((i, p)) = order else { break };
            price = p;
            let o = &mut self.book.orders[i];
            if !o.stop.is_nan() && !o.limit.is_nan() && !o.armed {
                o.armed = true;
                continue;
            }
            let order = self.book.orders.remove(i);
            self.execute(&order, p, tick, at);
        }
        for e in &mut self.book.exits {
            if !e.best.is_nan() {
                let way = self
                    .book
                    .lots
                    .iter()
                    .find(|l| e.from.is_empty() || l.id == e.from)
                    .map_or(1.0, |l| l.way);
                e.best = if way > 0.0 {
                    e.best.max(to)
                } else {
                    e.best.min(to)
                };
            }
        }
    }

    /// The exit that the price meets first: where, its id, the entry it closes, and how much.
    fn next_exit(
        &mut self,
        price: f64,
        to: f64,
        opening: bool,
        tick: f64,
    ) -> Option<(f64, String, String, f64)> {
        let mut best: Option<(f64, String, String, f64)> = None;
        for e in &mut self.book.exits {
            let lots = self
                .book
                .lots
                .iter()
                .filter(|l| e.from.is_empty() || l.id == e.from);
            let (mut qty, mut cost, mut way) = (0.0, 0.0, 0.0);
            for l in lots {
                qty += l.qty;
                cost += l.qty * l.price;
                way = l.way;
            }
            if qty == 0.0 {
                continue;
            }
            let entry = cost / qty;
            let or = |x: f64, ticks: f64, sign: f64| {
                if x.is_nan() {
                    entry + sign * way * ticks * tick
                } else {
                    x
                }
            };
            let target = or(e.limit, e.profit, 1.0);
            let mut stop = or(e.stop, e.loss, -1.0);
            let trail = or(e.trail_price, e.trail_points, 1.0);
            if !trail.is_nan() && !e.trail_offset.is_nan() {
                if e.best.is_nan()
                    && (price.max(to) >= trail && way > 0.0 || price.min(to) <= trail && way < 0.0)
                {
                    e.best = trail;
                }
                if !e.best.is_nan() {
                    let follow = e.best - way * e.trail_offset * tick;
                    stop = if stop.is_nan() {
                        follow
                    } else if way > 0.0 {
                        stop.max(follow)
                    } else {
                        stop.min(follow)
                    };
                }
            }
            let order = |limit: f64, stop: f64| Order {
                id: String::new(),
                kind: Kind::Close,
                way: -way,
                qty: 0.0,
                limit,
                stop,
                armed: false,
                oca: Oca::None,
                group: String::new(),
                from: String::new(),
            };
            let hits = [(target, f64::NAN), (f64::NAN, stop)]
                .into_iter()
                .filter(|(l, s)| !(l.is_nan() && s.is_nan()))
                .filter_map(|(l, s)| reach(&order(l, s), price, to, opening));
            for p in hits {
                if best
                    .as_ref()
                    .is_none_or(|b| (p - price).abs() < (b.0 - price).abs())
                {
                    let part = if e.qty.is_nan() {
                        qty * e.percent / 100.0
                    } else {
                        e.qty
                    };
                    best = Some((p, e.id.clone(), e.from.clone(), part));
                }
            }
        }
        best
    }

    pub fn score(&self) -> (f64, usize) {
        (self.book.net / self.rules.capital, self.trades.len())
    }

    /// Everything so far, with the open trades valued at `price`. The caller fills in what the bars say.
    pub fn results(&self, price: f64, now: i64) -> Results {
        let deal = |lot: &Lot, exit: f64, end: i64, profit: f64, exit_name: &str| Deal {
            long: lot.way > 0.0,
            qty: lot.qty,
            entry: lot.price,
            start: lot.time / 1000,
            exit,
            end,
            profit,
            part: profit / (lot.price * lot.qty).abs(),
            name: lot.id.clone(),
            exit_name: exit_name.into(),
        };
        let b = &self.book;
        let open = b.lots.iter().map(|l| {
            let profit = (price - l.price) * l.way * l.qty - l.fee;
            deal(l, price, now, profit, "")
        });
        let done = |t: &Trade| deal(&t.lot, t.exit, t.time / 1000, t.profit, &t.exit_id);
        Results {
            capital: self.rules.capital,
            net: b.net,
            gains: b.gains,
            losses: b.losses,
            won: b.won,
            lost: b.lost,
            fees: self.trades.iter().map(|t| t.fee).sum(),
            drawdown: b.drawdown,
            drawdown_part: b.drawdown_part,
            hold: 0.0,
            bars: 0,
            from: 0,
            open: open.collect(),
            trades: self.trades.iter().map(done).collect(),
        }
    }

    fn measure(&mut self, bar: &Bar) {
        let way = self.size();
        let (worst, top) = if way >= 0.0 {
            (bar.l, bar.h)
        } else {
            (bar.h, bar.l)
        };
        let (low, high) = (self.equity(worst), self.equity(top));
        let b = &mut self.book;
        b.peak = b.peak.max(high);
        b.trough = b.trough.min(low);
        b.drawdown = b.drawdown.max(b.peak - low);
        if b.peak > 0.0 {
            b.drawdown_part = b.drawdown_part.max(((b.peak - low) / b.peak).min(1.0));
        }
        b.runup = b.runup.max(high - b.trough);
    }

    /// After the script: orders that fill on the close of the bar that made them, and the marks.
    pub fn finish(&mut self, st: &mut St) {
        if self.rules.on_close {
            let bar = *st.bar();
            let at = (st.at(), st.env.clock.closes(bar.t) * 1000);
            self.touch(bar.c, bar.c, true, st.env.tick, at);
        }
        for (column, on) in self.rules.columns.iter().zip(self.marks) {
            if on {
                st.out[*column as usize] = 1.0;
            }
        }
    }
}

/// The price at which an order fills while the price moves, if it does.
fn reach(o: &Order, from: f64, to: f64, opening: bool) -> Option<f64> {
    let market = o.limit.is_nan() && (o.stop.is_nan() || o.armed);
    if market {
        return opening.then_some(from);
    }
    let waits_for_stop = !o.stop.is_nan() && !o.armed;
    let level = if waits_for_stop { o.stop } else { o.limit };
    // A buy stop and a sell limit wait above, the other two below.
    let above = (o.way > 0.0) == waits_for_stop;
    if if above { from >= level } else { from <= level } {
        return Some(from);
    }
    let met = if above { to >= level } else { to <= level };
    met.then_some(level)
}

fn way(v: &V) -> f64 {
    if v.str() == "long" || v.yes_flag() {
        1.0
    } else {
        -1.0
    }
}

/// `when=` of older versions.
fn wanted(v: &V) -> bool {
    !v.given() || v.yes()
}

fn with(st: &mut St, f: impl FnOnce(&mut Broker, f64)) -> V {
    let close = st.bar().c;
    if let Some(b) = &mut st.broker {
        f(b, close);
    }
    V::Na
}

fn read(st: &St, f: impl FnOnce(&Broker, f64) -> f64) -> V {
    let close = st.bar().c;
    st.broker
        .as_ref()
        .map_or(V::Num(0.0), |b| V::num(f(b, close)))
}

/// `a` is id, direction, qty, limit, stop, `oca_name`, `oca_type`, comment, `alert_message`,
/// `disable_alert`, when.
fn place(st: &mut St, a: &[V], kind: Kind) -> V {
    if !wanted(&a[10]) {
        return V::Na;
    }
    with(st, |b, close| {
        let id = a[0].str().to_string();
        b.book
            .orders
            .retain(|o| o.id != id || o.kind == Kind::Close);
        let qty = if a[2].is_na() {
            b.default_size(close)
        } else {
            a[2].f().abs()
        };
        let order = Order {
            kind,
            way: way(&a[1]),
            qty,
            limit: a[3].f(),
            stop: a[4].f(),
            armed: false,
            oca: match a[6].str() {
                "cancel" => Oca::Cancel,
                "reduce" => Oca::Reduce,
                _ => Oca::None,
            },
            group: a[5].str().into(),
            from: String::new(),
            id,
        };
        b.book.orders.push(order);
    })
}

fn close(b: &mut Broker, id: &str, from: &str, qty: &V, percent: &V) {
    let lots = b
        .book
        .lots
        .iter()
        .filter(|l| from.is_empty() || l.id == from);
    let (held, way) = lots.fold((0.0, 0.0), |(q, _), l| (q + l.qty, l.way));
    if held == 0.0 {
        return;
    }
    b.book
        .orders
        .retain(|o| o.kind != Kind::Close || o.from != from);
    b.book.orders.push(Order {
        id: id.into(),
        kind: Kind::Close,
        way: -way,
        qty: if qty.is_na() {
            held * percent.f_or(100.0) / 100.0
        } else {
            qty.f()
        },
        limit: f64::NAN,
        stop: f64::NAN,
        armed: false,
        oca: Oca::None,
        group: String::new(),
        from: from.into(),
    });
}

fn trade(st: &St, i: &V, f: impl Fn(&Trade) -> V) -> V {
    let found = st
        .broker
        .as_ref()
        .and_then(|b| b.trades.get(usize::try_from(i.i()?).ok()?));
    found.map_or(V::Na, f)
}

fn lot(st: &St, i: &V, f: impl Fn(&Lot) -> V) -> V {
    let found = st
        .broker
        .as_ref()
        .and_then(|b| b.book.lots.get(usize::try_from(i.i()?).ok()?));
    found.map_or(V::Na, f)
}

const fn nothing(_: &mut St, _: u32, _: &[V]) -> V {
    V::Na
}

pub const TABLE: Table = &[
    (
        "strategy.entry(id,direction|long,qty?,limit?,stop?,oca_name?,oca_type?,comment?,alert_message?,disable_alert?,when?):v",
        |st, _, a| place(st, a, Kind::Entry),
    ),
    (
        "strategy.order(id,direction|long,qty?,limit?,stop?,oca_name?,oca_type?,comment?,alert_message?,disable_alert?,when?):v",
        |st, _, a| place(st, a, Kind::Plain),
    ),
    (
        "strategy.exit(id,from_entry?,qty?,qty_percent?,profit?,limit?,loss?,stop?,trail_price?,trail_points?,trail_offset?,\
         oca_name?,comment?,comment_profit?,comment_loss?,comment_trailing?,alert_message?,alert_profit?,alert_loss?,\
         alert_trailing?,disable_alert?,when?):v",
        |st, _, a| {
            if !wanted(&a[21]) {
                return V::Na;
            }
            with(st, |b, _| {
                let (id, from) = (a[0].str().to_string(), a[1].str().to_string());
                let old = b
                    .book
                    .exits
                    .iter()
                    .position(|e| e.id == id && e.from == from);
                let best = old.map_or(f64::NAN, |i| b.book.exits.remove(i).best);
                let [
                    qty,
                    percent,
                    profit,
                    limit,
                    loss,
                    stop,
                    trail_price,
                    trail_points,
                    trail_offset,
                ] = [2, 3, 4, 5, 6, 7, 8, 9, 10].map(|i| a[i].f());
                if [profit, limit, loss, stop, trail_price, trail_points]
                    .iter()
                    .all(|x| x.is_nan())
                {
                    return;
                }
                b.book.exits.push(Exit {
                    id,
                    from,
                    qty,
                    percent: if percent.is_nan() { 100.0 } else { percent },
                    profit,
                    loss,
                    limit,
                    stop,
                    trail_price,
                    trail_points,
                    trail_offset,
                    best,
                });
            })
        },
    ),
    (
        "strategy.close(id,when:b,comment?,qty?,qty_percent?,alert_message?):v",
        |st, _, a| {
            if !wanted(&a[1]) {
                return V::Na;
            }
            with(st, |b, _| close(b, "close", a[0].str(), &a[3], &a[4]))
        },
    ),
    (
        "strategy.close(id,comment?,qty?,qty_percent?,alert_message?,immediately?,disable_alert?,when?):v",
        |st, _, a| {
            if !wanted(&a[7]) {
                return V::Na;
            }
            with(st, |b, _| close(b, "close", a[0].str(), &a[2], &a[3]))
        },
    ),
    (
        "strategy.close_all(when:b,comment?,alert_message?):v",
        |st, _, a| {
            if !wanted(&a[0]) {
                return V::Na;
            }
            with(st, |b, _| close(b, "close all", "", &V::Na, &V::Na))
        },
    ),
    (
        "strategy.close_all(comment?,alert_message?,immediately?,disable_alert?,when?):v",
        |st, _, a| {
            if !wanted(&a[4]) {
                return V::Na;
            }
            with(st, |b, _| close(b, "close all", "", &V::Na, &V::Na))
        },
    ),
    ("strategy.cancel(id,when?):v", |st, _, a| {
        if !wanted(&a[1]) {
            return V::Na;
        }
        with(st, |b, _| {
            b.book.orders.retain(|o| o.id != a[0].str());
            b.book.exits.retain(|e| e.id != a[0].str());
        })
    }),
    ("strategy.cancel_all(when?):v", |st, _, a| {
        if !wanted(&a[0]) {
            return V::Na;
        }
        with(st, |b, _| {
            b.book.orders.clear();
            b.book.exits.clear();
        })
    }),
    ("strategy.position_size():f", |st, _, _| {
        read(st, |b, _| b.size())
    }),
    ("strategy.position_avg_price():f", |st, _, _| {
        read(st, |b, _| b.average())
    }),
    ("strategy.position_entry_name():s", |st, _, _| {
        let lot = st.broker.as_ref().and_then(|b| b.book.lots.first());
        V::text(lot.map_or("", |l| &*l.id))
    }),
    ("strategy.equity():f", |st, _, _| read(st, Broker::equity)),
    ("strategy.initial_capital():f", |st, _, _| {
        read(st, |b, _| b.rules.capital)
    }),
    ("strategy.netprofit():f", |st, _, _| {
        read(st, |b, _| b.book.net)
    }),
    ("strategy.netprofit_percent():f", |st, _, _| {
        read(st, |b, _| 100.0 * b.book.net / b.rules.capital)
    }),
    ("strategy.openprofit():f", |st, _, _| {
        read(st, Broker::open_profit)
    }),
    ("strategy.openprofit_percent():f", |st, _, _| {
        read(st, |b, p| {
            100.0 * b.open_profit(p) / (b.rules.capital + b.book.net)
        })
    }),
    ("strategy.grossprofit():f", |st, _, _| {
        read(st, |b, _| b.book.gains)
    }),
    ("strategy.grossprofit_percent():f", |st, _, _| {
        read(st, |b, _| 100.0 * b.book.gains / b.rules.capital)
    }),
    ("strategy.grossloss():f", |st, _, _| {
        read(st, |b, _| b.book.losses)
    }),
    ("strategy.grossloss_percent():f", |st, _, _| {
        read(st, |b, _| 100.0 * b.book.losses / b.rules.capital)
    }),
    ("strategy.max_drawdown():f", |st, _, _| {
        read(st, |b, _| b.book.drawdown)
    }),
    ("strategy.max_drawdown_percent():f", |st, _, _| {
        read(st, |b, _| 100.0 * b.book.drawdown / b.book.peak)
    }),
    ("strategy.max_runup():f", |st, _, _| {
        read(st, |b, _| b.book.runup)
    }),
    ("strategy.max_runup_percent():f", |st, _, _| {
        read(st, |b, _| 100.0 * b.book.runup / b.rules.capital)
    }),
    ("strategy.avg_trade():f", |st, _, _| {
        read(st, |b, _| b.book.net / b.trades.len() as f64)
    }),
    ("strategy.avg_winning_trade():f", |st, _, _| {
        read(st, |b, _| b.book.gains / b.book.won as f64)
    }),
    ("strategy.avg_losing_trade():f", |st, _, _| {
        read(st, |b, _| b.book.losses / b.book.lost as f64)
    }),
    ("strategy.account_currency():s", |st, _, _| {
        V::text(&*st.env.currency)
    }),
    ("strategy.margin_liquidation_price():f", nothing),
    ("strategy.opentrades():i", |st, _, _| {
        V::Int(st.broker.as_ref().map_or(0, |b| b.book.lots.len()) as i64)
    }),
    ("strategy.closedtrades():i", |st, _, _| {
        V::Int(st.broker.as_ref().map_or(0, |b| b.trades.len()) as i64)
    }),
    ("strategy.closedtrades.first_index():i", |_, _, _| V::Int(0)),
    ("strategy.wintrades():i", |st, _, _| {
        V::Int(st.broker.as_ref().map_or(0, |b| b.book.won))
    }),
    ("strategy.losstrades():i", |st, _, _| {
        V::Int(st.broker.as_ref().map_or(0, |b| b.book.lost))
    }),
    ("strategy.eventrades():i", |st, _, _| {
        V::Int(st.broker.as_ref().map_or(0, |b| b.book.even))
    }),
    ("strategy.default_entry_qty(fill_price):f", |st, _, a| {
        read(st, |b, _| b.default_size(a[0].f()))
    }),
    ("strategy.convert_to_account(value):f", |_, _, a| {
        a[0].clone()
    }),
    ("strategy.convert_to_symbol(value):f", |_, _, a| {
        a[0].clone()
    }),
    (
        "strategy.opentrades.entry_price(trade_num):f",
        |st, _, a| lot(st, &a[0], |l| V::num(l.price)),
    ),
    (
        "strategy.opentrades.entry_bar_index(trade_num):i",
        |st, _, a| lot(st, &a[0], |l| V::Int(l.bar as i64)),
    ),
    ("strategy.opentrades.entry_time(trade_num):i", |st, _, a| {
        lot(st, &a[0], |l| V::Int(l.time))
    }),
    ("strategy.opentrades.entry_id(trade_num):s", |st, _, a| {
        lot(st, &a[0], |l| V::text(&*l.id))
    }),
    (
        "strategy.opentrades.entry_comment(trade_num):s",
        |st, _, a| lot(st, &a[0], |l| V::text(&*l.id)),
    ),
    ("strategy.opentrades.size(trade_num):f", |st, _, a| {
        lot(st, &a[0], |l| V::num(l.way * l.qty))
    }),
    ("strategy.opentrades.commission(trade_num):f", |st, _, a| {
        lot(st, &a[0], |l| V::num(l.fee))
    }),
    ("strategy.opentrades.profit(trade_num):f", |st, _, a| {
        let close = st.bar().c;
        lot(st, &a[0], |l| {
            V::num((close - l.price) * l.way * l.qty - l.fee)
        })
    }),
    (
        "strategy.opentrades.profit_percent(trade_num):f",
        |st, _, a| {
            let close = st.bar().c;
            lot(st, &a[0], |l| {
                V::num(100.0 * (close / l.price - 1.0) * l.way)
            })
        },
    ),
    (
        "strategy.closedtrades.entry_price(trade_num):f",
        |st, _, a| trade(st, &a[0], |t| V::num(t.lot.price)),
    ),
    (
        "strategy.closedtrades.entry_bar_index(trade_num):i",
        |st, _, a| trade(st, &a[0], |t| V::Int(t.lot.bar as i64)),
    ),
    (
        "strategy.closedtrades.entry_time(trade_num):i",
        |st, _, a| trade(st, &a[0], |t| V::Int(t.lot.time)),
    ),
    ("strategy.closedtrades.entry_id(trade_num):s", |st, _, a| {
        trade(st, &a[0], |t| V::text(&*t.lot.id))
    }),
    (
        "strategy.closedtrades.entry_comment(trade_num):s",
        |st, _, a| trade(st, &a[0], |t| V::text(&*t.lot.id)),
    ),
    (
        "strategy.closedtrades.exit_price(trade_num):f",
        |st, _, a| trade(st, &a[0], |t| V::num(t.exit)),
    ),
    (
        "strategy.closedtrades.exit_bar_index(trade_num):i",
        |st, _, a| trade(st, &a[0], |t| V::Int(t.bar as i64)),
    ),
    (
        "strategy.closedtrades.exit_time(trade_num):i",
        |st, _, a| trade(st, &a[0], |t| V::Int(t.time)),
    ),
    ("strategy.closedtrades.exit_id(trade_num):s", |st, _, a| {
        trade(st, &a[0], |t| V::text(&*t.exit_id))
    }),
    (
        "strategy.closedtrades.exit_comment(trade_num):s",
        |st, _, a| trade(st, &a[0], |t| V::text(&*t.exit_id)),
    ),
    ("strategy.closedtrades.size(trade_num):f", |st, _, a| {
        trade(st, &a[0], |t| V::num(t.lot.way * t.lot.qty))
    }),
    (
        "strategy.closedtrades.commission(trade_num):f",
        |st, _, a| trade(st, &a[0], |t| V::num(t.fee)),
    ),
    ("strategy.closedtrades.profit(trade_num):f", |st, _, a| {
        trade(st, &a[0], |t| V::num(t.profit))
    }),
    (
        "strategy.closedtrades.profit_percent(trade_num):f",
        |st, _, a| {
            trade(st, &a[0], |t| {
                V::num(100.0 * t.profit / (t.lot.price * t.lot.qty))
            })
        },
    ),
    ("strategy.risk.allow_entry_in(value):v", |st, _, a| {
        with(st, |b, _| {
            b.book.allowed = match a[0].str() {
                "long" => 1.0,
                "short" => -1.0,
                _ => 0.0,
            };
        })
    }),
    ("strategy.risk.max_position_size(contracts):v", nothing),
    (
        "strategy.risk.max_drawdown(value,type,alert_message?):v",
        nothing,
    ),
    (
        "strategy.risk.max_intraday_loss(value,type,alert_message?):v",
        nothing,
    ),
    (
        "strategy.risk.max_intraday_filled_orders(count,alert_message?):v",
        nothing,
    ),
    (
        "strategy.risk.max_cons_loss_days(count,alert_message?):v",
        nothing,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn broker(rules: Rules) -> Broker {
        Broker::new(rules)
    }

    fn rules() -> Rules {
        Rules {
            capital: 1000.0,
            size_by: SizeBy::Units,
            size: 1.0,
            pyramiding: 0,
            fee_by: FeeBy::Percent,
            fee: 0.0,
            slippage: 0.0,
            on_close: false,
            columns: [0; 4],
        }
    }

    fn order(id: &str, way: f64, limit: f64, stop: f64) -> Order {
        Order {
            id: id.into(),
            kind: Kind::Entry,
            way,
            qty: 1.0,
            limit,
            stop,
            armed: false,
            oca: Oca::Cancel,
            group: "g".into(),
            from: String::new(),
        }
    }

    const fn bar(o: f64, h: f64, l: f64, c: f64) -> Bar {
        Bar {
            t: 0,
            o,
            h,
            l,
            c,
            v: 1.0,
        }
    }

    const NONE: f64 = f64::NAN;

    #[test]
    fn market_orders_fill_at_the_open_and_turn_around() {
        let mut b = broker(rules());
        b.book.orders.push(order("a", 1.0, NONE, NONE));
        b.walk(&bar(10.0, 12.0, 9.0, 11.0), 0.01, (1, 0));
        assert_eq!((b.size(), b.average()), (1.0, 10.0));
        b.book.orders.push(order("b", -1.0, NONE, NONE));
        b.walk(&bar(13.0, 14.0, 12.0, 12.5), 0.01, (2, 0));
        assert_eq!((b.size(), b.average(), b.book.net), (-1.0, 13.0, 3.0));
        assert_eq!((b.book.won, b.trades.len()), (1, 1));
    }

    #[test]
    fn of_two_stops_only_the_first_one_met_fills() {
        let mut b = broker(rules());
        b.book.orders = vec![
            order("long", 1.0, NONE, 11.0),
            order("short", -1.0, NONE, 9.5),
        ];
        // The low is closer to the open, so the price goes there first.
        b.walk(&bar(10.0, 12.0, 9.0, 11.5), 0.01, (1, 0));
        assert_eq!((b.size(), b.average()), (-1.0, 9.5));
        assert!(b.book.orders.is_empty());
    }

    #[test]
    fn a_gap_fills_at_the_open() {
        let mut b = broker(rules());
        b.book.orders.push(order("long", 1.0, NONE, 11.0));
        b.walk(&bar(12.0, 13.0, 11.5, 12.0), 0.01, (1, 0));
        assert_eq!(b.average(), 12.0);
        let mut b = broker(rules());
        b.book.orders.push(order("long", 1.0, 11.0, NONE));
        b.walk(&bar(12.0, 13.0, 10.0, 12.0), 0.01, (1, 0));
        assert_eq!(b.average(), 11.0);
    }

    #[test]
    fn exits_wait_for_their_entry() {
        let mut b = broker(rules());
        b.book.orders.push(order("long", 1.0, NONE, 11.0));
        b.book.exits.push(Exit {
            id: "x".into(),
            from: "long".into(),
            qty: NONE,
            percent: 100.0,
            profit: 100.0,
            loss: NONE,
            limit: NONE,
            stop: 9.0,
            trail_price: NONE,
            trail_points: NONE,
            trail_offset: NONE,
            best: NONE,
        });
        // Down to 9.5 first, then up through the entry at 11 and the target at 12.
        b.walk(&bar(10.0, 13.0, 9.5, 12.5), 0.01, (1, 0));
        assert_eq!((b.size(), b.book.net), (0.0, 1.0));
        assert_eq!(b.marks, [true, false, true, false]);
    }
}
