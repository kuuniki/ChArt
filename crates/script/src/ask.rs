//! `request.security`: the script's own symbol on a longer timeframe.
//!
//! For each timeframe that a script asks for, a second machine runs the whole script on bars that are
//! put together from the chart's own. Past bars see what was known when they closed; the newest one
//! sees the longer bar as it is so far. Nothing ever sees the future: where TradingView would show
//! the end of a longer bar at its beginning, this shows the longer bar as it was at the time.

use std::sync::Arc;

use wickit_indicators::Bar;

use crate::{
    base::{SMOOTH, tickerid},
    heap::{Heap, carry},
    program::Ask,
    run::{Env, Machine, St, eval},
    time::{Clock, Span},
    value::V,
};

pub struct Feed {
    span: Span,
    /// Heikin Ashi bars instead of real ones.
    smooth: bool,
    machine: Machine,
    /// Past bars need the longer bar as it was so far: at its beginning, or all the time.
    starts: bool,
    each: bool,
    /// The longer bar up to the bar before the newest one, and up to the newest one.
    before: Option<(i64, Bar)>,
    now: Option<(i64, Bar)>,
    /// Longer bars that the machine has begun and finished.
    begun: Option<i64>,
    done: Option<i64>,
    /// Open and close of the last finished Heikin Ashi bar.
    body: Option<(f64, f64)>,
    /// What each `Ask` gave when the last longer bar closed, and as of now.
    closed: Vec<V>,
    current: Vec<V>,
    /// The newest bar of the chart is the last one of its longer bar.
    ends: bool,
    /// Holds what `closed` and `current` refer to.
    heap: Heap,
}

impl Feed {
    fn new(st: &St, span: Span, smooth: bool) -> Self {
        let env = Env {
            clock: Clock {
                span,
                ..st.env.clock
            },
            ..(*st.env).clone()
        };
        let mut machine = Machine::new(
            Arc::clone(&st.prog),
            Arc::new(env),
            st.inputs().to_vec(),
            true,
        );
        machine.st.now = st.now;
        Self {
            span,
            smooth,
            machine,
            starts: false,
            each: false,
            before: None,
            now: None,
            begun: None,
            done: None,
            body: None,
            closed: vec![V::Na; st.prog.asks],
            current: vec![V::Na; st.prog.asks],
            ends: false,
            heap: Heap::new(st.prog.limits),
        }
    }

    fn catch(&mut self) -> Vec<V> {
        if self.heap.crowded() {
            let roots = self.closed.iter().chain(&self.current);
            self.heap.sweep(roots);
        }
        let caught = std::mem::take(&mut self.machine.st.caught);
        let copies = caught
            .iter()
            .map(|v| carry(v, &self.machine.st.heap, &mut self.heap, 0))
            .collect();
        self.machine.st.caught = caught;
        copies
    }

    fn shaped(&self, b: &Bar) -> Bar {
        if !self.smooth {
            return *b;
        }
        let c = (b.o + b.h + b.l + b.c) / 4.0;
        let o = self.body.map_or((b.o + b.c) / 2.0, |(o, c)| (o + c) / 2.0);
        Bar {
            o,
            h: b.h.max(o).max(c),
            l: b.l.min(o).min(c),
            c,
            ..*b
        }
    }

    /// Runs the longer bar. `over` closes it for good.
    fn run(&mut self, bucket: i64, bar: &Bar, last: bool, over: bool) {
        let label = Clock::bucket_label(self.span, bucket);
        let bar = self.shaped(&Bar { t: label, ..*bar });
        let new = self.begun != Some(bucket);
        self.begun = Some(bucket);
        let count = self.machine.st.bars.len() + usize::from(new);
        self.machine.st.last = if last { count - 1 } else { count + 1_000_000 };
        self.machine.step(&bar, new, !over);
        self.current = self.catch();
        if over {
            self.done = Some(bucket);
            self.body = Some((bar.o, bar.c));
            self.closed = self.current.clone();
        }
    }

    /// Takes in the newest bar of the chart. `keep` says that it may still change.
    fn step(&mut self, clock: Clock, bar: &Bar, fresh: bool, keep: bool, last: bool) {
        if fresh {
            self.before = self.now;
        }
        let bucket = clock.bucket(self.span, bar.t);
        let begins = self.before.is_none_or(|(b, _)| b != bucket);
        if begins
            && let Some((old, whole)) = self.before
            && self.done != Some(old)
        {
            // Its last bars never came, as on the eve of a holiday.
            self.run(old, &whole, false, true);
        }
        let whole = match self.before {
            Some((_, b)) if !begins => Bar {
                t: b.t,
                o: b.o,
                h: b.h.max(bar.h),
                l: b.l.min(bar.l),
                c: bar.c,
                v: b.v + bar.v,
            },
            _ => *bar,
        };
        self.now = Some((bucket, whole));
        self.ends = clock.closes(bar.t) >= clock.bucket_closes(self.span, bucket);
        if self.ends && !keep {
            self.run(bucket, &whole, last, true);
        } else if keep || self.each || (self.starts && begins) {
            self.run(bucket, &whole, last, false);
        }
    }
}

impl St {
    /// Shows the newest bar to all feeds before the script runs.
    pub fn feed(&mut self) {
        if self.feeds.is_empty() {
            return;
        }
        let (bar, clock) = (*self.bar(), self.env.clock);
        let (fresh, keep, last) = (self.fresh, self.guarded, self.is_last());
        for f in &mut self.feeds {
            f.machine.st.now = self.now;
            f.step(clock, &bar, fresh, keep, last);
        }
        self.blame();
    }

    /// What went wrong in a feed went wrong here too.
    fn blame(&mut self) {
        let why = self.feeds.iter().find_map(|f| f.machine.st.error.clone());
        if let Some(why) = why {
            self.fail(why);
        }
    }
}

/// The way a script writes "this symbol".
fn is_own(st: &St, symbol: &str) -> bool {
    let bare = |s: &str| s.rsplit_once(':').map_or(s, |(_, t)| t).to_uppercase();
    symbol.is_empty() || symbol == tickerid(st) || bare(symbol) == bare(&st.env.ticker)
}

pub fn answer(ask: &Ask, symbol: &V, timeframe: &V, st: &mut St) -> V {
    let (smooth, name) = match symbol.str().strip_prefix(SMOOTH) {
        Some(rest) => (true, rest),
        None => (false, symbol.str()),
    };
    if !is_own(st, name) {
        let what = name.split_once('=').map_or(name, |(kind, _)| kind);
        st.note(&format!(
            "This script asks for the prices of {what}. A script only gets the symbol of its own chart here, so that part stays empty."
        ));
        return V::Na;
    }
    let own = st.env.clock.span;
    let span = if timeframe.str().is_empty() {
        Some(own)
    } else {
        Span::parse(timeframe.str())
    };
    let Some(span) = span else {
        return st.fail(format!(
            "The script asks for a timeframe called \"{}\"",
            timeframe.str()
        ));
    };
    if span.secs() < own.secs() {
        st.note("This script asks for a shorter timeframe than that of the chart, which it does not get here.");
    }
    if span.secs() <= own.secs() && !smooth {
        let v = eval(&ask.value, st);
        st.caught[ask.id as usize] = v.clone();
        return v;
    }
    let span = if span.secs() < own.secs() { own } else { span };
    let (gaps, ahead) = (eval(&ask.gaps, st), eval(&ask.ahead, st));
    let (gaps, ahead) = (
        gaps.str() == "gaps_on" || gaps.yes_flag(),
        ahead.str() == "lookahead_on" || ahead.yes_flag(),
    );
    if ahead && !ask.settled {
        st.note(
            "On TradingView this script shows the end of longer bars before they are over. Here past bars show what was known at the time.",
        );
    }
    let found = st
        .feeds
        .iter()
        .position(|f| f.span == span && f.smooth == smooth);
    let ready = found.filter(|i| {
        let f = &st.feeds[*i];
        !ahead || f.each || (f.starts && ask.settled)
    });
    let i = ready.unwrap_or_else(|| {
        // A new timeframe, or one that has to look closer now: catch up with the chart.
        let mut feed = Feed::new(st, span, smooth);
        if let Some(i) = found {
            let old = st.feeds.swap_remove(i);
            (feed.starts, feed.each) = (old.starts, old.each);
        }
        feed.starts |= ahead;
        feed.each |= ahead && !ask.settled;
        let (n, clock) = (st.bars.len(), st.env.clock);
        for (i, bar) in st.bars.iter().enumerate() {
            let newest = i + 1 == n;
            feed.step(
                clock,
                bar,
                true,
                newest && st.guarded,
                newest && st.is_last(),
            );
        }
        st.feeds.push(feed);
        st.feeds.len() - 1
    });
    st.blame();
    let feed = &st.feeds[i];
    let v = if gaps && !feed.ends && !ahead {
        V::Na
    } else if ahead || st.guarded {
        carry(&feed.current[ask.id as usize], &feed.heap, &mut st.heap, 0)
    } else {
        carry(&feed.closed[ask.id as usize], &feed.heap, &mut st.heap, 0)
    };
    match v {
        // So that taking it apart gives as many missing values.
        V::Na | V::Void if ask.size > 1 => V::Tuple(Arc::new(vec![V::Na; ask.size])),
        v => v,
    }
}

impl Feed {
    pub fn notes(&self) -> impl Iterator<Item = &String> {
        self.machine.st.notes.iter()
    }
}
