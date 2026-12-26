//! The live tail of one (symbol, native timeframe). Pure: time comes in as an argument.
//!
//! Bars are ordered and compared by their labels; when a bar ends is asked of the calendar.

use std::collections::{BTreeMap, VecDeque};

use wickit_core::{Bar, Calendar, Timeframe};

/// Shortest time between two forming updates of a series: at most 25 a second.
const MIN_GAP_MS: i64 = 40;
/// How long after its end a bar stays open for stragglers.
const GRACE_MS: i64 = 1_500;
/// Closed bars built from trades are compared with REST twice: quickly, and once REST has settled.
const CHECKS_MS: [(i64, bool); 2] = [(3_000, false), (30_000, true)];
const MAX_BUFFER: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Update {
    pub tf: Timeframe,
    pub bar: Bar,
    pub closed: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Trade {
    pub time: i64,
    pub price: f64,
    pub size: f64,
    pub id: u64,
}

#[derive(Debug, Default)]
struct Target {
    /// Start of the bar currently shown as forming.
    current: Option<i64>,
    /// Bars that start before this have been sent as closed.
    done: i64,
    dirty: bool,
    sent_at: i64,
}

#[derive(Debug)]
pub struct Live {
    base: Timeframe,
    calendar: Calendar,
    /// How many closed bars to hold: enough for the current and previous bar of any target.
    keep: usize,
    closed: VecDeque<Bar>,
    forming: Option<Bar>,
    /// Nothing before this may change through live data any more.
    closed_through: i64,
    last_trade_time: i64,
    last_id: Option<u64>,
    /// The forming bar was seen from its first trade on, with none missing.
    whole: bool,
    /// The provider sends finished bars; trades are not needed.
    bar_fed: bool,
    synced: bool,
    syncing: bool,
    buffer: Vec<Trade>,
    checks: Vec<(i64, bool)>,
    targets: BTreeMap<Timeframe, Target>,
    finished: Vec<Bar>,
}

fn same(a: &Bar, b: &Bar) -> bool {
    (a.o, a.h, a.l, a.c) == (b.o, b.h, b.l, b.c) && (a.v - b.v).abs() <= 1e-9 * a.v.abs().max(1.0)
}

impl Live {
    pub fn new(base: Timeframe, keep: usize, calendar: Calendar) -> Self {
        Self {
            base,
            calendar,
            keep,
            closed: VecDeque::new(),
            forming: None,
            closed_through: 0,
            last_trade_time: 0,
            last_id: None,
            whole: false,
            bar_fed: false,
            synced: false,
            syncing: false,
            buffer: Vec::new(),
            checks: Vec::new(),
            targets: BTreeMap::new(),
            finished: Vec::new(),
        }
    }

    pub fn add_target(&mut self, tf: Timeframe) {
        if self.targets.contains_key(&tf) {
            return;
        }
        let current = self
            .newest()
            .filter(|_| self.ready(tf))
            .map(|b| self.label(tf, b.t));
        self.targets.insert(
            tf,
            Target {
                current,
                done: current.unwrap_or(0),
                ..Target::default()
            },
        );
    }

    /// Label of the `tf` bar that one of our own bars belongs to.
    fn label(&self, tf: Timeframe, t: i64) -> i64 {
        self.calendar.rebucket(self.base, tf, t)
    }

    /// Milliseconds at which the bar labelled `label` ends.
    fn end_ms(&self, tf: Timeframe, label: i64) -> i64 {
        self.calendar.span(tf, label).1 * 1000
    }

    /// Whether everything that belongs to the `tf` bar labelled `label` is held.
    fn covers(&self, tf: Timeframe, label: i64) -> bool {
        self.closed
            .front()
            .is_some_and(|b| b.t <= label || self.label(tf, b.t) < label)
    }

    pub fn remove_target(&mut self, tf: Timeframe) {
        self.targets.remove(&tf);
    }

    pub fn synced(&self) -> bool {
        self.synced
    }

    /// Current bar of `tf`, if it can be trusted.
    pub fn snapshot(&self, tf: Timeframe) -> Option<Bar> {
        if !self.ready(tf) {
            return None;
        }
        self.fold(tf, self.targets.get(&tf)?.current?)
    }

    /// Trusted native bars, ascending.
    pub fn tail(&self) -> Vec<Bar> {
        if !self.synced {
            return Vec::new();
        }
        self.closed.iter().chain(&self.forming).copied().collect()
    }

    /// Bars finished by an authoritative feed since the last call, ready to be stored.
    pub fn take_finished(&mut self) -> Vec<Bar> {
        std::mem::take(&mut self.finished)
    }

    /// The upstream connection is gone, so nothing held here can be trusted.
    pub fn disconnect(&mut self) {
        let targets = std::mem::take(&mut self.targets);
        *self = Self {
            targets: targets
                .into_keys()
                .map(|tf| (tf, Target::default()))
                .collect(),
            finished: std::mem::take(&mut self.finished),
            ..Self::new(self.base, self.keep, self.calendar.clone())
        };
    }

    /// Call right before asking REST for bars. Trades from here on are replayed on top of them.
    pub fn begin_sync(&mut self) {
        self.syncing = true;
        self.buffer.clear();
    }

    pub fn abort_sync(&mut self) {
        self.syncing = false;
        self.buffer = Vec::new();
    }

    /// Takes over the answer of a sync.
    pub fn adopt(&mut self, page: &[Bar], now_ms: i64, out: &mut Vec<Update>) {
        let step = self.base.secs();
        let page_end = page.last().map_or(0, |b| b.t);
        // Our own copy of the newest bars is fresher than the page when it is known to be complete.
        let ours: Vec<Bar> = if self.bar_fed {
            self.closed
                .iter()
                .chain(&self.forming)
                .filter(|b| b.t >= page_end)
                .copied()
                .collect()
        } else if self.synced && self.whole {
            let fresher = |b: &&Bar| {
                b.t > page_end || (b.t == page_end && page.last().is_some_and(|p| b.v >= p.v))
            };
            self.closed
                .iter()
                .chain(&self.forming)
                .filter(fresher)
                .copied()
                .collect()
        } else {
            Vec::new()
        };
        let keep_forming = !self.bar_fed && self.forming.is_some_and(|f| ours.last() == Some(&f));
        let cut = ours.first().map_or(i64::MAX, |b| b.t);
        let bars = page.iter().filter(|b| b.t < cut).chain(&ours);

        self.closed.clear();
        let mut forming = None;
        for bar in bars {
            if self.end_ms(self.base, bar.t) <= now_ms {
                self.closed.push_back(*bar);
            } else {
                forming = Some(*bar);
            }
        }
        while self.closed.len() > self.keep {
            self.closed.pop_front();
        }
        self.forming = forming;
        self.closed_through = self.closed.back().map_or(0, |b| b.t + step);
        self.whole = keep_forming;
        self.synced = true;
        self.syncing = false;
        let buffer = std::mem::take(&mut self.buffer);
        if !self.bar_fed && !keep_forming {
            self.last_trade_time = 0;
            for trade in buffer {
                self.apply(&trade, now_ms);
            }
        }

        let newest = self.newest().map(|b| b.t);
        let tfs: Vec<Timeframe> = self.targets.keys().copied().collect();
        for tf in tfs {
            let current = newest.map(|t| self.label(tf, t));
            if let Some(start) = current {
                let labels = self.closed.iter().rev().map(|b| self.label(tf, b.t));
                if let Some(previous) = labels.into_iter().find(|label| *label < start)
                    && self.covers(tf, previous)
                    && let Some(bar) = self.fold(tf, previous)
                {
                    out.push(Update {
                        tf,
                        bar,
                        closed: true,
                    });
                }
            }
            self.targets.insert(
                tf,
                Target {
                    current,
                    done: current.unwrap_or(0),
                    dirty: current.is_some(),
                    sent_at: 0,
                },
            );
        }
        self.tick(now_ms, out);
    }

    /// Returns true when trades were missed and a sync is needed.
    pub fn trade(&mut self, trade: Trade, now_ms: i64, out: &mut Vec<Update>) -> bool {
        if self.bar_fed || self.last_id.is_some_and(|last| trade.id <= last) {
            return false;
        }
        let missed = self.last_id.is_some_and(|last| trade.id > last + 1);
        self.last_id = Some(trade.id);
        if missed {
            self.whole = false;
        }
        if self.syncing && self.buffer.len() < MAX_BUFFER {
            self.buffer.push(trade);
        }
        if self.synced {
            if self.apply(&trade, now_ms) {
                self.whole = !missed;
            }
            self.advance(now_ms, out);
        }
        missed
    }

    /// Adds a trade to the forming bar. Returns true when it opened a new one.
    fn apply(&mut self, trade: &Trade, now_ms: i64) -> bool {
        let start = self.calendar.bucket(self.base, trade.time.div_euclid(1000));
        if start < self.closed_through {
            return false;
        }
        match &mut self.forming {
            Some(f) if start < f.t => false,
            Some(f) if start == f.t => {
                f.h = f.h.max(trade.price);
                f.l = f.l.min(trade.price);
                f.v += trade.size;
                if trade.time >= self.last_trade_time {
                    f.c = trade.price;
                    self.last_trade_time = trade.time;
                }
                false
            }
            _ => {
                self.close_forming(now_ms);
                self.forming = Some(Bar::from_trade(start, trade.price, trade.size));
                self.last_trade_time = trade.time;
                true
            }
        }
    }

    pub fn bar(&mut self, bar: Bar, now_ms: i64, out: &mut Vec<Update>) {
        self.bar_fed = true;
        let newest = self.forming.map_or(self.closed_through, |f| f.t);
        if bar.t < newest {
            self.correct(&[bar], true, out);
            return;
        }
        if self.forming.is_some_and(|f| f.t < bar.t) {
            self.close_forming(now_ms);
        }
        self.forming = Some(bar);
        self.advance(now_ms, out);
    }

    /// Compares closed bars with what REST says now. Early answers can lag behind, so a copy with
    /// less volume than ours only counts when `last_word` is set.
    pub fn check(&mut self, page: &[Bar], last_word: bool, now_ms: i64, out: &mut Vec<Update>) {
        if !self.synced {
            return;
        }
        let step = self.base.secs();
        let done: Vec<Bar> = page
            .iter()
            .filter(|b| {
                self.end_ms(self.base, b.t) <= now_ms && self.forming.is_none_or(|f| b.t < f.t)
            })
            .copied()
            .collect();
        self.correct(&done, last_word, out);
        if let Some(last) = self.closed.back() {
            self.closed_through = self.closed_through.max(last.t + step);
        }
        self.advance(now_ms, out);
    }

    fn correct(&mut self, bars: &[Bar], last_word: bool, out: &mut Vec<Update>) {
        let mut changed: Vec<i64> = Vec::new();
        for bar in bars {
            let full = self.closed.len() >= self.keep;
            let at = self.closed.partition_point(|b| b.t < bar.t);
            match self.closed.get_mut(at) {
                Some(mine) if mine.t == bar.t => {
                    if same(mine, bar) || (!last_word && bar.v < mine.v) {
                        continue;
                    }
                    *mine = *bar;
                }
                // Older than anything kept: no target shows it as current or previous.
                _ if at == 0 && full => continue,
                _ => self.closed.insert(at, *bar),
            }
            changed.push(bar.t);
        }
        while self.closed.len() > self.keep {
            self.closed.pop_front();
        }
        let tfs: Vec<Timeframe> = self.targets.keys().copied().collect();
        for tf in tfs {
            if !self.ready(tf) {
                continue;
            }
            let mut last = None;
            for t in &changed {
                let start = self.label(tf, *t);
                if last == Some(start) {
                    continue;
                }
                last = Some(start);
                let target = self.targets.get_mut(&tf).unwrap();
                if target.current == Some(start) {
                    target.dirty = true;
                } else if start < target.done
                    && self.covers(tf, start)
                    && let Some(bar) = self.fold(tf, start)
                {
                    out.push(Update {
                        tf,
                        bar,
                        closed: true,
                    });
                }
            }
        }
    }

    /// Closes bars whose time is up and sends what is due. Call it regularly.
    pub fn tick(&mut self, now_ms: i64, out: &mut Vec<Update>) {
        if self.synced
            && let Some(f) = self.forming
            && now_ms >= self.end_ms(self.base, f.t) + GRACE_MS
        {
            self.close_forming(now_ms);
        }
        for tf in self.targets.keys().copied().collect::<Vec<_>>() {
            let Some(current) = self.targets[&tf].current else {
                continue;
            };
            if self.synced && now_ms >= self.end_ms(tf, current) + GRACE_MS {
                self.finish(tf, current, out);
                continue;
            }
            let target = &self.targets[&tf];
            if target.dirty
                && now_ms - target.sent_at >= MIN_GAP_MS
                && let Some(bar) = self.fold(tf, current)
            {
                let target = self.targets.get_mut(&tf).unwrap();
                target.dirty = false;
                target.sent_at = now_ms;
                out.push(Update {
                    tf,
                    bar,
                    closed: false,
                });
            }
        }
    }

    /// Whether a REST comparison is due, and if its answer is final.
    pub fn due_check(&mut self, now_ms: i64) -> Option<bool> {
        let mut due = None;
        self.checks.retain(|(at, last_word)| {
            let hit = *at <= now_ms;
            if hit {
                due = Some(due.unwrap_or(false) | last_word);
            }
            !hit
        });
        due
    }

    fn advance(&mut self, now_ms: i64, out: &mut Vec<Update>) {
        let Some(newest) = self.newest() else { return };
        for tf in self.targets.keys().copied().collect::<Vec<_>>() {
            if !self.ready(tf) {
                continue;
            }
            let start = self.label(tf, newest.t);
            if let Some(current) = self.targets[&tf].current
                && current < start
            {
                self.finish(tf, current, out);
            }
            let target = self.targets.get_mut(&tf).unwrap();
            if start >= target.done {
                target.current = Some(start);
                target.dirty = true;
            }
        }
        self.tick(now_ms, out);
    }

    fn finish(&mut self, tf: Timeframe, start: i64, out: &mut Vec<Update>) {
        if let Some(bar) = self.fold(tf, start) {
            out.push(Update {
                tf,
                bar,
                closed: true,
            });
        }
        let target = self.targets.get_mut(&tf).unwrap();
        target.current = None;
        target.dirty = false;
        target.done = start + tf.secs();
    }

    fn close_forming(&mut self, now_ms: i64) {
        let Some(bar) = self.forming.take() else {
            return;
        };
        self.closed_through = bar.t + self.base.secs();
        self.closed.push_back(bar);
        if self.closed.len() > self.keep {
            self.closed.pop_front();
        }
        if !self.synced {
            return;
        }
        if self.bar_fed {
            self.finished.push(bar);
        } else {
            self.checks
                .extend(CHECKS_MS.map(|(after, last_word)| (now_ms + after, last_word)));
        }
    }

    /// Wider bars need the synced past; a native bar from an authoritative feed stands alone.
    fn ready(&self, tf: Timeframe) -> bool {
        self.synced || (self.bar_fed && tf == self.base)
    }

    fn newest(&self) -> Option<Bar> {
        self.forming.or_else(|| self.closed.back().copied())
    }

    fn fold(&self, tf: Timeframe, start: i64) -> Option<Bar> {
        let mut out: Option<Bar> = None;
        for bar in self.closed.iter().chain(&self.forming) {
            if self.label(tf, bar.t) != start {
                continue;
            }
            match &mut out {
                Some(sum) => sum.absorb(bar),
                None => out = Some(Bar { t: start, ..*bar }),
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Timeframe::*;

    /// Monday 2024-01-01 00:00 UTC.
    const T0: i64 = 1_704_067_200;

    fn trade(id: u64, t: i64, price: f64) -> Trade {
        Trade {
            time: t * 1000,
            price,
            size: 1.0,
            id,
        }
    }

    fn synced(base: Timeframe, targets: &[Timeframe], page: &[Bar], now: i64) -> Live {
        let mut live = Live::new(base, 24, Calendar::Utc);
        for tf in targets {
            live.add_target(*tf);
        }
        live.begin_sync();
        live.adopt(page, now * 1000, &mut Vec::new());
        live
    }

    fn flat(t: i64, p: f64) -> Bar {
        Bar::new(t, p, p, p, p, 10.0)
    }

    #[test]
    fn nothing_is_sent_before_the_first_sync() {
        let mut live = Live::new(M1, 24, Calendar::Utc);
        live.add_target(M1);
        let mut out = Vec::new();
        live.trade(trade(1, T0 + 5, 10.0), (T0 + 5) * 1000, &mut out);
        live.tick((T0 + 300) * 1000, &mut out);
        assert!(out.is_empty() && live.tail().is_empty());
    }

    #[test]
    fn trades_during_a_sync_are_replayed_on_top() {
        let mut live = Live::new(M1, 24, Calendar::Utc);
        live.add_target(M1);
        let mut out = Vec::new();
        live.trade(trade(1, T0 + 1, 99.0), (T0 + 1) * 1000, &mut out);
        live.begin_sync();
        live.trade(trade(2, T0 + 5, 12.0), (T0 + 5) * 1000, &mut out);
        let page = [flat(T0 - 60, 9.0), Bar::new(T0, 10.0, 11.0, 9.0, 10.0, 4.0)];
        live.adopt(&page, (T0 + 6) * 1000, &mut out);
        assert_eq!(
            out,
            [
                Update {
                    tf: M1,
                    bar: flat(T0 - 60, 9.0),
                    closed: true
                },
                Update {
                    tf: M1,
                    bar: Bar::new(T0, 10.0, 12.0, 9.0, 12.0, 5.0),
                    closed: false
                },
            ]
        );
    }

    #[test]
    fn bucket_roll_closes_at_once() {
        let mut live = synced(M1, &[M1], &[flat(T0, 10.0)], T0 + 50);
        let mut out = Vec::new();
        live.trade(trade(1, T0 + 59, 11.0), (T0 + 59) * 1000, &mut out);
        out.clear();
        live.trade(trade(2, T0 + 60, 12.0), (T0 + 60) * 1000, &mut out);
        assert!(out[0].closed && out[0].bar.t == T0 && out[0].bar.c == 11.0);
        live.tick((T0 + 61) * 1000, &mut out);
        assert_eq!(out.last().unwrap().bar, Bar::from_trade(T0 + 60, 12.0, 1.0));
    }

    #[test]
    fn a_quiet_bar_closes_by_the_clock() {
        let mut live = synced(M1, &[M1], &[flat(T0, 10.0)], T0 + 50);
        let mut out = Vec::new();
        live.tick((T0 + 60) * 1000, &mut out);
        assert!(out.iter().all(|u| !u.closed), "grace period");
        live.tick((T0 + 62) * 1000, &mut out);
        assert!(out.last().unwrap().closed);
        let n = out.len();
        live.tick((T0 + 63) * 1000, &mut out);
        assert_eq!(out.len(), n, "closed only once");
    }

    #[test]
    fn late_trades_never_touch_the_forming_bar() {
        let mut live = synced(M1, &[M1], &[flat(T0, 10.0)], T0 + 50);
        let mut out = Vec::new();
        live.trade(trade(1, T0 + 61, 20.0), (T0 + 61) * 1000, &mut out);
        live.trade(trade(2, T0 + 58, 5.0), (T0 + 62) * 1000, &mut out);
        assert_eq!(live.snapshot(M1), Some(Bar::from_trade(T0 + 60, 20.0, 1.0)));
        assert_eq!(live.tail()[0], flat(T0, 10.0));
    }

    #[test]
    fn older_trade_inside_the_bar_keeps_the_close() {
        let mut live = synced(M1, &[M1], &[], T0);
        let mut out = Vec::new();
        live.trade(trade(1, T0 + 10, 10.0), (T0 + 10) * 1000, &mut out);
        live.trade(trade(2, T0 + 30, 11.0), (T0 + 30) * 1000, &mut out);
        live.trade(trade(3, T0 + 20, 15.0), (T0 + 31) * 1000, &mut out);
        let bar = live.snapshot(M1).unwrap();
        assert_eq!((bar.h, bar.c, bar.v), (15.0, 11.0, 3.0));
    }

    #[test]
    fn duplicates_are_ignored_and_gaps_ask_for_a_sync() {
        let mut live = synced(M1, &[M1], &[], T0);
        let mut out = Vec::new();
        let now = (T0 + 10) * 1000;
        assert!(!live.trade(trade(7, T0 + 1, 10.0), now, &mut out));
        assert!(!live.trade(trade(7, T0 + 1, 10.0), now, &mut out));
        assert_eq!(live.snapshot(M1).unwrap().v, 1.0);
        assert!(live.trade(trade(9, T0 + 2, 10.0), now, &mut out));
        assert!(!live.trade(trade(10, T0 + 3, 10.0), now, &mut out));
    }

    #[test]
    fn updates_are_limited_to_25_per_second() {
        let mut live = synced(M1, &[M1], &[flat(T0, 10.0)], T0);
        let mut out = Vec::new();
        for i in 0..200 {
            let now = T0 * 1000 + 1000 + i * 5;
            let t = Trade {
                time: now,
                price: 10.0 + i as f64,
                size: 1.0,
                id: i as u64,
            };
            live.trade(t, now, &mut out);
            live.tick(now, &mut out);
        }
        // Trades every 5 ms for a second: one update every 40 ms.
        assert_eq!(out.len(), 25);
        live.tick(T0 * 1000 + 2300, &mut out);
        assert_eq!(out.len(), 26);
        assert_eq!(out.last().unwrap().bar.c, 209.0, "the latest value arrives");
    }

    #[test]
    fn a_second_trade_waits_for_the_gap() {
        let mut live = synced(M1, &[M1], &[flat(T0, 10.0)], T0);
        let mut out = Vec::new();
        let first = T0 * 1000 + 1000;
        // A trade ticks at once, so this is the first tick after it.
        live.trade(trade(1, T0 + 1, 11.0), first, &mut out);
        let sent = |bar| Update {
            tf: M1,
            bar,
            closed: false,
        };
        assert_eq!(out, [sent(Bar::new(T0, 10.0, 11.0, 10.0, 11.0, 11.0))]);
        out.clear();
        live.trade(trade(2, T0 + 1, 12.0), first + 10, &mut out);
        live.tick(first + 39, &mut out);
        assert!(out.is_empty(), "too soon: {out:?}");
        live.tick(first + 40, &mut out);
        assert_eq!(out, [sent(Bar::new(T0, 10.0, 12.0, 10.0, 12.0, 12.0))]);
    }

    #[test]
    fn wide_bars_fold_closed_and_forming() {
        let page: Vec<Bar> = (-10..3)
            .map(|i| {
                let p = 100.0 + i as f64;
                Bar::new(T0 + i * 3600, p, p + 0.5, p - 0.5, p, 1.0)
            })
            .collect();
        let now = T0 + 2 * 3600 + 100;
        let mut live = synced(H1, &[H1, H2, H4], &page, now);
        assert_eq!(
            live.snapshot(H4),
            Some(Bar::new(T0, 100.0, 102.5, 99.5, 102.0, 3.0))
        );
        assert_eq!(live.snapshot(H2).unwrap().t, T0 + 7200);
        let mut out = Vec::new();
        live.trade(
            trade(1, T0 + 3 * 3600, 90.0),
            (T0 + 3 * 3600) * 1000,
            &mut out,
        );
        assert_eq!(out.iter().filter(|u| u.closed).count(), 1, "only 1h closed");
        assert_eq!(live.snapshot(H4).unwrap().l, 90.0);
        out.clear();
        live.trade(
            trade(2, T0 + 4 * 3600, 91.0),
            (T0 + 4 * 3600) * 1000,
            &mut out,
        );
        let closed: Vec<_> = out.iter().filter(|u| u.closed).map(|u| u.tf).collect();
        assert_eq!(closed, [H1, H2, H4]);
        let h4 = out.iter().find(|u| u.tf == H4).unwrap().bar;
        assert_eq!((h4.o, h4.c, h4.v), (100.0, 90.0, 4.0));
    }

    #[test]
    fn a_wide_bar_closes_even_if_its_last_hours_were_silent() {
        let mut live = synced(H1, &[H4], &[flat(T0, 5.0)], T0 + 100);
        let mut out = Vec::new();
        live.tick((T0 + 3602) * 1000, &mut out);
        assert!(out.iter().all(|u| !u.closed));
        live.tick((T0 + 4 * 3600 + 2) * 1000, &mut out);
        assert_eq!(out.last().unwrap().bar.t, T0);
        assert!(out.last().unwrap().closed);
    }

    #[test]
    fn weekly_starts_on_monday() {
        let day = 86_400;
        let page: Vec<Bar> = (-8..1)
            .map(|i| flat(T0 + i * day, 50.0 + i as f64))
            .collect();
        let mut live = synced(D1, &[W1], &page, T0 + 60);
        assert_eq!(live.snapshot(W1).unwrap().t, T0);
        assert_eq!(live.snapshot(W1).unwrap().o, 50.0);
        let mut out = Vec::new();
        live.trade(trade(1, T0 + 7 * day, 1.0), (T0 + 7 * day) * 1000, &mut out);
        assert!(out[0].closed && out[0].bar.t == T0);
        assert_eq!(live.snapshot(W1).unwrap().t, T0 + 7 * day);
    }

    #[test]
    fn rest_corrects_a_closed_bar() {
        let mut live = synced(M1, &[M1], &[flat(T0, 10.0)], T0 + 50);
        let mut out = Vec::new();
        live.trade(trade(1, T0 + 60, 12.0), (T0 + 60) * 1000, &mut out);
        assert_eq!(live.due_check((T0 + 61) * 1000), None);
        assert_eq!(live.due_check((T0 + 63) * 1000), Some(false));
        out.clear();
        let lagging = Bar::new(T0, 10.0, 10.0, 10.0, 10.0, 7.0);
        live.check(&[lagging], false, (T0 + 63) * 1000, &mut out);
        assert!(
            out.iter().all(|u| !u.closed),
            "less volume is a stale answer"
        );
        let right = Bar::new(T0, 10.0, 14.0, 10.0, 13.0, 25.0);
        live.check(&[right], false, (T0 + 63) * 1000, &mut out);
        assert!(out.iter().any(|u| u.closed && u.bar == right));
        assert_eq!(live.due_check((T0 + 90) * 1000), Some(true));
        out.clear();
        live.check(&[lagging], true, (T0 + 90) * 1000, &mut out);
        assert!(out.iter().any(|u| u.closed && u.bar == lagging));
    }

    #[test]
    fn authoritative_bars_replace_and_roll() {
        let mut live = Live::new(M5, 24, Calendar::Utc);
        live.add_target(M5);
        live.add_target(M30);
        let mut out = Vec::new();
        live.bar(flat(T0, 1.0), (T0 + 10) * 1000, &mut out);
        assert_eq!(out.len(), 1, "native bar needs no sync, the 30m one does");
        live.begin_sync();
        live.adopt(
            &[flat(T0 - 300, 2.0), flat(T0, 0.5)],
            (T0 + 20) * 1000,
            &mut out,
        );
        assert_eq!(live.snapshot(M5), Some(flat(T0, 1.0)), "the feed is newer");
        out.clear();
        live.bar(flat(T0 + 300, 3.0), (T0 + 300) * 1000, &mut out);
        assert!(out[0].closed && out[0].bar == flat(T0, 1.0));
        assert_eq!(live.take_finished(), [flat(T0, 1.0)]);
        assert_eq!(live.snapshot(M30).unwrap().v, 20.0);
        assert_eq!(live.due_check(i64::MAX), None);
        live.trade(trade(1, T0 + 301, 9.0), (T0 + 301) * 1000, &mut out);
        assert_eq!(live.snapshot(M5), Some(flat(T0 + 300, 3.0)));
    }

    #[test]
    fn disconnect_forgets_everything_but_the_targets() {
        let mut live = synced(M1, &[M1], &[flat(T0, 10.0)], T0 + 5);
        live.trade(trade(5, T0 + 6, 11.0), (T0 + 6) * 1000, &mut Vec::new());
        live.disconnect();
        assert!(!live.synced() && live.tail().is_empty());
        let mut out = Vec::new();
        live.trade(trade(50, T0 + 90, 1.0), (T0 + 90) * 1000, &mut out);
        assert!(out.is_empty());
        live.begin_sync();
        let page = [flat(T0, 11.0), flat(T0 + 60, 12.0)];
        live.adopt(&page, (T0 + 91) * 1000, &mut out);
        assert_eq!(out.len(), 2);
        assert_eq!(live.snapshot(M1), Some(page[1]));
    }

    #[test]
    fn a_sync_after_missed_trades_replaces_the_forming_bar() {
        let mut live = synced(M1, &[M1], &[flat(T0, 10.0)], T0 + 5);
        let mut out = Vec::new();
        live.trade(trade(1, T0 + 6, 11.0), (T0 + 6) * 1000, &mut out);
        assert!(live.trade(trade(5, T0 + 9, 11.0), (T0 + 9) * 1000, &mut out));
        live.begin_sync();
        let rest = Bar::new(T0, 10.0, 30.0, 10.0, 11.0, 50.0);
        live.adopt(&[rest], (T0 + 10) * 1000, &mut out);
        assert_eq!(live.snapshot(M1), Some(rest));
    }
}
