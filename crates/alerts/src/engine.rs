use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::{
    model::{
        Alert, Candle, Check, Condition, Direction, DrawingRef, IndicatorRef, InvalidAlert, Op,
        Operand, Reading, Repeat, SeriesKey,
    },
    template,
    time::ago,
};

/// Implemented by the server on top of its bar store and the indicator library.
pub trait Market {
    /// The last bar that opened before `t`, or None when the series has none.
    fn previous_bar(&self, series: &SeriesKey, t: i64) -> Option<Candle>;

    /// Value of an indicator output with `candle` as the newest bar, `back` bars before it
    /// (0 = on `candle`, 1 = the bar before). `candle` replaces the stored bar with the same `t`:
    /// the engine passes candles whose close is moved to the high or low to ask "what did the
    /// indicator say when price was there". Bars after `candle` must not influence the result.
    fn indicator(
        &self,
        series: &SeriesKey,
        indicator: &IndicatorRef,
        candle: &Candle,
        back: usize,
    ) -> Reading;

    /// Price of a drawn line at the bar `back` bars before `candle`. `Na` when the line does not
    /// reach that bar or was deleted.
    fn drawing(
        &self,
        series: &SeriesKey,
        drawing: &DrawingRef,
        candle: &Candle,
        back: usize,
    ) -> Reading;

    /// What a signal that `candle` has just been found to have says about itself.
    fn words(&self, _series: &SeriesKey, _signal: &IndicatorRef, _candle: &Candle) -> Words {
        Words::default()
    }
}

/// Texts that belong to a signal.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Words {
    /// Made by the indicator for this bar.
    pub said: String,
    /// What its author wrote for the signal, with placeholders.
    pub message: String,
    /// The lines of the indicator, for `{{plot_0}}` and `{{plot("Name")}}`.
    pub plots: Vec<(String, f64)>,
}

#[derive(Debug, Clone, Copy)]
pub struct Config {
    /// A live update whose data is older than this is a stale snapshot and is ignored.
    pub max_live_age: i64,
    /// Something found during catch-up fires late if it is at most this old, else it is only
    /// reported in [`Outcome::missed`].
    pub max_late: i64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_live_age: 120,
            max_late: 86_400,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Active,
    Paused,
    /// A fire-once alert that has fired.
    Triggered,
    Expired,
}

/// Which side of `right` the `left` value was last strictly on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Side {
    Above,
    Below,
}

/// Everything needed to carry on after a restart. Store it as JSON next to the alert.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertState {
    pub status: Status,
    /// When the alert was created or last re-armed. Nothing earlier can fire it.
    pub armed_at: i64,
    /// Every bar that closed up to here has been seen in full.
    covered_to: i64,
    as_of: i64,
    mark: Option<Candle>,
    last_closed: Option<Candle>,
    side: Option<Side>,
    #[serde(default)]
    pub snoozed_until: Option<i64>,
    last_fired_bar: Option<i64>,
    pub last_fired_at: Option<i64>,
    pub fired_count: u64,
}

impl AlertState {
    fn armed(now: i64, fired_count: u64) -> Self {
        Self {
            status: Status::Active,
            armed_at: now,
            covered_to: now,
            as_of: 0,
            mark: None,
            last_closed: None,
            side: None,
            snoozed_until: None,
            last_fired_bar: None,
            last_fired_at: None,
            fired_count,
        }
    }
}

/// One notification to send.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Firing {
    /// `alert id:n`. The same event always gets the same id, also after a crash and replay.
    pub id: String,
    pub alert_id: String,
    pub name: String,
    pub series: SeriesKey,
    pub title: String,
    pub body: String,
    pub candle: Candle,
    /// The price that met the condition: the close, or the bar's extreme if price came back.
    pub price: f64,
    pub left: f64,
    pub right: f64,
    /// Up or Down for crossings (Any if the data cannot tell), None for above / below.
    pub direction: Option<Direction>,
    /// When it happened, as exactly as the data allows (bar close for bars seen afterwards).
    pub event_at: i64,
    pub fired_at: i64,
    /// Found during catch-up, not live.
    pub late: bool,
    /// More than 1 when a catch-up folded several firings of a repeating alert into this one.
    pub count: u32,
}

/// Fetch every bar of `series` that closes after `since`, plus the forming one, then call
/// [`AlertEngine::catch_up`]. Repeated on every live update until that succeeds, so rate-limit it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryNeed {
    pub series: SeriesKey,
    pub since: i64,
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub firings: Vec<Firing>,
    /// Alerts whose state must reach the disk now, before `firings` are sent.
    pub persist: BTreeSet<String>,
    pub needs_history: Option<HistoryNeed>,
    /// `(alert id, bar time)` of conditions met too long ago to be worth a notification.
    pub missed: Vec<(String, i64)>,
    /// Alerts waiting for an indicator that answered `Unavailable`.
    pub blocked: Vec<String>,
    /// The update was a stale snapshot or a malformed bar and changed nothing.
    pub ignored: bool,
}

struct Entry {
    alert: Alert,
    state: AlertState,
}

pub struct AlertEngine {
    config: Config,
    entries: BTreeMap<String, Entry>,
    by_series: HashMap<SeriesKey, Vec<String>>,
}

impl AlertEngine {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            entries: BTreeMap::new(),
            by_series: HashMap::new(),
        }
    }

    /// Adds a new alert, or replaces one with the same id. Saving an edit re-arms the alert
    /// unless only its name, message or expiry changed while it was running. Paused stays paused.
    pub fn upsert(&mut self, alert: Alert, now: i64) -> Result<&AlertState, InvalidAlert> {
        alert.validate()?;
        let state = match self.entries.get(&alert.id) {
            None => AlertState::armed(now, 0),
            Some(old) => {
                let same_rule = old.alert.series == alert.series
                    && old.alert.condition == alert.condition
                    && old.alert.check == alert.check
                    && old.alert.repeat == alert.repeat;
                match old.state.status {
                    Status::Active if same_rule => old.state.clone(),
                    Status::Paused => AlertState {
                        status: Status::Paused,
                        ..AlertState::armed(now, old.state.fired_count)
                    },
                    _ => AlertState::armed(now, old.state.fired_count),
                }
            }
        };
        Ok(self.put(alert, state))
    }

    /// Puts back an alert with the state that was stored for it.
    pub fn restore(&mut self, alert: Alert, state: AlertState) -> Result<(), InvalidAlert> {
        alert.validate()?;
        self.put(alert, state);
        Ok(())
    }

    fn put(&mut self, alert: Alert, state: AlertState) -> &AlertState {
        let id = alert.id.clone();
        self.entries.insert(id.clone(), Entry { alert, state });
        self.reindex();
        &self.entries[&id].state
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let found = self.entries.remove(id).is_some();
        self.reindex();
        found
    }

    fn reindex(&mut self) {
        self.by_series.clear();
        for (id, entry) in &self.entries {
            if entry.state.status == Status::Active {
                self.by_series
                    .entry(entry.alert.series.clone())
                    .or_default()
                    .push(id.clone());
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<(&Alert, &AlertState)> {
        self.entries.get(id).map(|e| (&e.alert, &e.state))
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Alert, &AlertState)> {
        self.entries.values().map(|e| (&e.alert, &e.state))
    }

    /// Series that need a live feed because an active alert watches them.
    pub fn wanted(&self) -> BTreeSet<SeriesKey> {
        self.by_series.keys().cloned().collect()
    }

    /// What to fetch right after a restart or reconnect, without waiting for a live update.
    pub fn history_needs(&self) -> Vec<HistoryNeed> {
        let needs = self.by_series.iter().filter_map(|(series, ids)| {
            let since = ids
                .iter()
                .map(|id| self.entries[id].state.covered_to)
                .min()?;
            Some(HistoryNeed {
                series: series.clone(),
                since,
            })
        });
        needs.collect()
    }

    /// Conditions met before `until` pass silently and are not reported afterwards.
    pub fn snooze(&mut self, id: &str, until: Option<i64>) -> bool {
        self.entries
            .get_mut(id)
            .map(|e| e.state.snoozed_until = until)
            .is_some()
    }

    pub fn pause(&mut self, id: &str) -> bool {
        let found = self
            .entries
            .get_mut(id)
            .map(|e| e.state.status = Status::Paused)
            .is_some();
        self.reindex();
        found
    }

    /// Starts watching again from now: resumes a paused alert or re-enables one that fired or
    /// expired. What happened in between never fires.
    pub fn rearm(&mut self, id: &str, now: i64) -> bool {
        let entry = self.entries.get_mut(id);
        let found = entry
            .map(|e| e.state = AlertState::armed(now, e.state.fired_count))
            .is_some();
        self.reindex();
        found
    }

    /// A line that this alert watches was moved: a running alert starts over, because the line
    /// passing the price is not a crossing. True when the state must be saved.
    pub fn restart(&mut self, id: &str, now: i64) -> bool {
        match self.entries.get_mut(id) {
            Some(e) if e.state.status == Status::Active => {
                e.state = AlertState {
                    last_fired_bar: e.state.last_fired_bar,
                    last_fired_at: e.state.last_fired_at,
                    snoozed_until: e.state.snoozed_until,
                    ..AlertState::armed(now, e.state.fired_count)
                };
                true
            }
            _ => false,
        }
    }

    /// Marks alerts as expired on series that no longer send data. Call it now and then, after
    /// any catch-up. Returns the ids to persist.
    pub fn sweep(&mut self, now: i64) -> Vec<String> {
        let grace = self.config.max_live_age;
        let mut expired = Vec::new();
        for (id, e) in &mut self.entries {
            let over = e.alert.expires_at.is_some_and(|at| now >= at + grace);
            if over && e.state.status == Status::Active {
                e.state.status = Status::Expired;
                expired.push(id.clone());
            }
        }
        if !expired.is_empty() {
            self.reindex();
        }
        expired
    }

    /// The newest bar of a series changed or closed. `as_of` is the time of the DATA (last trade
    /// or provider timestamp; the close time for a closed bar), not of its arrival. For a feed
    /// that is delayed by design, add the delay. Send every change; do not coalesce.
    pub fn live(
        &mut self,
        series: &SeriesKey,
        candle: &Candle,
        as_of: i64,
        now: i64,
        market: &impl Market,
    ) -> Outcome {
        let mut out = Outcome::default();
        if now - as_of > self.config.max_live_age || !candle.is_sane() {
            out.ignored = true;
            return out;
        }
        self.for_series(series, &mut out, |config, entry, out| {
            let state = &entry.state;
            if as_of < state.as_of {
                return;
            }
            if candle.t > state.covered_to {
                let since = out
                    .needs_history
                    .as_ref()
                    .map_or(state.covered_to, |n| n.since.min(state.covered_to));
                out.needs_history = Some(HistoryNeed {
                    series: series.clone(),
                    since,
                });
                return;
            }
            let ctx = Step {
                config,
                as_of,
                now,
                late: false,
                market,
            };
            let mut found = None;
            ctx.step(entry, candle, &mut found, out);
            finish(entry, found, now, out);
        });
        out
    }

    /// Replays bars after a restart, a disconnect or a `needs_history`. `candles` must hold every
    /// bar that closes after the requested `since`, ascending, optionally ending with the forming
    /// one (`closed: false`). `as_of` is when the request was STARTED.
    pub fn catch_up(
        &mut self,
        series: &SeriesKey,
        candles: &[Candle],
        as_of: i64,
        now: i64,
        market: &impl Market,
    ) -> Outcome {
        let mut out = Outcome::default();
        if !candles.iter().all(Candle::is_sane) || !candles.is_sorted_by(|a, b| a.t < b.t) {
            out.ignored = true;
            return out;
        }
        self.for_series(series, &mut out, |config, entry, out| {
            if as_of < entry.state.as_of {
                return;
            }
            let ctx = Step {
                config,
                as_of,
                now,
                late: true,
                market,
            };
            let mut found = None;
            let mut complete = true;
            for candle in candles {
                if entry.state.status != Status::Active {
                    break;
                }
                // A cached response can be older than what was already seen live.
                let older = entry.state.mark.is_some_and(|m| {
                    m.t == candle.t
                        && !candle.closed
                        && (m.closed || candle.h < m.h || candle.l > m.l || candle.v < m.v)
                });
                if older || !ctx.step(entry, candle, &mut found, out) {
                    complete = false;
                    break;
                }
            }
            if complete {
                let seen = candles.last().filter(|c| !c.closed).map_or(as_of, |c| c.t);
                entry.state.covered_to = entry.state.covered_to.max(seen);
            }
            finish(entry, found, now, out);
        });
        out
    }

    fn for_series(
        &mut self,
        series: &SeriesKey,
        out: &mut Outcome,
        mut f: impl FnMut(&Config, &mut Entry, &mut Outcome),
    ) {
        let Some(ids) = self.by_series.get(series) else {
            return;
        };
        let mut ended = false;
        for id in ids {
            let entry = self.entries.get_mut(id).expect("index matches entries");
            f(&self.config, entry, out);
            ended |= entry.state.status != Status::Active;
        }
        if ended {
            self.reindex();
        }
    }
}

struct Hit {
    price: f64,
    left: f64,
    right: f64,
    direction: Option<Direction>,
}

impl Hit {
    /// The bar as it was at that moment.
    fn probe(&self, candle: &Candle) -> Candle {
        Candle {
            c: self.price,
            ..*candle
        }
    }
}

/// A firing before it gets its id and text.
struct Found {
    hit: Hit,
    words: Words,
    candle: Candle,
    event_at: i64,
    late: bool,
    count: u32,
}

enum Eval {
    Unavailable,
    Quiet,
    Hit(Hit),
}

/// Numbers the engine cannot get right now.
struct NotNow;

struct Step<'a, M> {
    config: &'a Config,
    as_of: i64,
    now: i64,
    late: bool,
    market: &'a M,
}

impl<M: Market> Step<'_, M> {
    /// Returns false if the candle could not be evaluated and must be offered again.
    fn step(
        &self,
        entry: &mut Entry,
        candle: &Candle,
        found: &mut Option<Found>,
        out: &mut Outcome,
    ) -> bool {
        let Entry { alert, state } = entry;
        let event_at = if candle.closed {
            candle.closes_at.min(self.as_of)
        } else {
            self.as_of
        };
        let done = match alert.check {
            Check::BarClose => !candle.closed || state.last_closed.is_some_and(|c| candle.t <= c.t),
            Check::Intrabar => state
                .mark
                .is_some_and(|m| candle.t < m.t || (candle.t == m.t && m.closed && !candle.closed)),
        };
        if done || (candle.closed && candle.closes_at <= state.armed_at) {
            return true;
        }
        if alert.expires_at.is_some_and(|at| event_at >= at) {
            state.status = Status::Expired;
            out.persist.insert(alert.id.clone());
            return true;
        }

        let side_before = state.side;
        let eval = match alert.check {
            Check::BarClose => self.at_close(alert, state, candle),
            Check::Intrabar => self.intrabar(alert, state, candle),
        };
        let eval = eval.unwrap_or(Eval::Unavailable);
        if let Eval::Unavailable = eval {
            out.blocked.push(alert.id.clone());
            return false;
        }

        state.as_of = self.as_of;
        if candle.closed {
            state.covered_to = state.covered_to.max(candle.closes_at);
            state.last_closed = Some(*candle);
        }
        state.mark = Some(*candle);
        if state.side != side_before {
            out.persist.insert(alert.id.clone());
        }

        let Eval::Hit(hit) = eval else { return true };
        if hit.direction.is_some() {
            // Even a suppressed crossing has to be remembered, or a replay would find it again.
            out.persist.insert(alert.id.clone());
        }
        let suppressed = state.snoozed_until.is_some_and(|until| event_at < until)
            || match alert.repeat {
                Repeat::Once => false,
                Repeat::OncePerBar => state.last_fired_bar.is_some_and(|t| candle.t <= t),
                Repeat::Every { cooldown_secs } => state
                    .last_fired_at
                    .is_some_and(|at| event_at < at + cooldown_secs),
            };
        if suppressed {
            return true;
        }
        if self.now - event_at > self.config.max_late {
            out.missed.push((alert.id.clone(), candle.t));
            return true;
        }
        state.last_fired_bar = Some(candle.t);
        state.last_fired_at = Some(event_at);
        if alert.repeat == Repeat::Once {
            state.status = Status::Triggered;
        }
        let late = self.late && self.now - event_at > self.config.max_live_age;
        let count = found.as_ref().map_or(1, |f| f.count + 1);
        let words = alert.condition.signal().map(|signal| {
            let probe = hit.probe(candle);
            self.market.words(&alert.series, signal, &probe)
        });
        *found = Some(Found {
            hit,
            words: words.unwrap_or_default(),
            candle: *candle,
            event_at,
            late,
            count,
        });
        true
    }

    fn read(
        &self,
        series: &SeriesKey,
        operand: &Operand,
        candle: &Candle,
    ) -> Result<Option<f64>, NotNow> {
        match operand {
            Operand::Price { field } => Ok(Some(candle.field(*field))),
            Operand::Level { value } => Ok(Some(*value)),
            Operand::Indicator(r) => known(self.market.indicator(series, r, candle, 0)),
            Operand::Drawing(d) => known(self.market.drawing(series, d, candle, 0)),
        }
    }

    /// Both sides of the condition, None while either is `na`.
    fn pair(&self, alert: &Alert, candle: &Candle) -> Result<Option<(f64, f64)>, NotNow> {
        let (left, right) = alert.condition.operands();
        let left = self.read(&alert.series, left, candle)?;
        let right = self.read(&alert.series, right, candle)?;
        Ok(left.zip(right))
    }

    /// Pine's rules on two final bars: `crossover = a > b and a[1] <= b[1]`.
    fn at_close(&self, alert: &Alert, state: &AlertState, candle: &Candle) -> Result<Eval, NotNow> {
        let Some((left, right)) = self.pair(alert, candle)? else {
            return Ok(Eval::Quiet);
        };
        let hit = |direction| {
            Ok(Eval::Hit(Hit {
                price: candle.c,
                left,
                right,
                direction,
            }))
        };
        let direction = match &alert.condition {
            Condition::Compare { op, .. } => {
                return if holds(*op, left - right) {
                    hit(None)
                } else {
                    Ok(Eval::Quiet)
                };
            }
            Condition::Cross { direction, .. } => *direction,
        };

        let before = self
            .market
            .previous_bar(&alert.series, candle.t)
            .or(state.last_closed);
        let earlier = |operand: &Operand| match operand {
            Operand::Price { field } => Ok(before.map(|b| b.field(*field))),
            Operand::Level { value } => Ok(Some(*value)),
            Operand::Indicator(r) => known(self.market.indicator(&alert.series, r, candle, 1)),
            Operand::Drawing(d) => known(self.market.drawing(&alert.series, d, candle, 1)),
        };
        let (l, r) = alert.condition.operands();
        let Some((left_before, right_before)) = earlier(l)?.zip(earlier(r)?) else {
            return Ok(Eval::Quiet);
        };
        if direction != Direction::Down && left > right && left_before <= right_before {
            hit(Some(Direction::Up))
        } else if direction != Direction::Up && left < right && left_before >= right_before {
            hit(Some(Direction::Down))
        } else {
            Ok(Eval::Quiet)
        }
    }

    /// Looks at the current price and at any extreme reached since the last look, so a spike
    /// between two updates counts. A crossing means ending up strictly on the other side of
    /// where the pair last strictly was; touching is not crossing.
    fn intrabar(
        &self,
        alert: &Alert,
        state: &mut AlertState,
        candle: &Candle,
    ) -> Result<Eval, NotNow> {
        let at = |price: f64| {
            let probe = Candle {
                c: price,
                ..*candle
            };
            Ok(self.pair(alert, &probe)?.map(|(left, right)| Hit {
                price,
                left,
                right,
                direction: None,
            }))
        };
        let Some(end) = at(candle.c)? else {
            return Ok(Eval::Quiet);
        };

        let (new_high, new_low, start) = match state.mark {
            Some(m) if m.t == candle.t => (candle.h > m.h, candle.l < m.l, state.side),
            Some(_) => (true, true, state.side),
            // The bar opened after arming, so all of it counts.
            None if candle.t >= state.armed_at => (
                true,
                true,
                at(candle.o)?.and_then(|h| side(h.left - h.right)),
            ),
            // The extremes may predate the alert.
            None => (false, false, None),
        };
        let mut points = Vec::with_capacity(3);
        if new_high && candle.h != candle.c {
            points.extend(at(candle.h)?);
        }
        if new_low && candle.l != candle.c {
            points.extend(at(candle.l)?);
        }

        let direction = match &alert.condition {
            Condition::Compare { op, .. } => {
                let met = |h: &Hit| holds(*op, h.left - h.right);
                let hit = if met(&end) {
                    Some(end)
                } else {
                    points.into_iter().find(met)
                };
                return Ok(hit.map_or(Eval::Quiet, Eval::Hit));
            }
            Condition::Cross { direction, .. } => *direction,
        };

        let end_side = side(end.left - end.right);
        let Some(start) = start else {
            // Started exactly on the level. Leaving it is not a crossing, but having been on both
            // sides is; where the bar ended tells which way it went last.
            state.side = end_side;
            let seen = |s: Side| {
                points
                    .iter()
                    .chain([&end])
                    .any(|h| side(h.left - h.right) == Some(s))
            };
            let last = match end_side {
                Some(Side::Above) => Direction::Up,
                Some(Side::Below) => Direction::Down,
                None => Direction::Any,
            };
            let wanted = direction == Direction::Any || direction == last;
            return Ok(if wanted && seen(Side::Above) && seen(Side::Below) {
                Eval::Hit(Hit {
                    direction: Some(last),
                    ..end
                })
            } else {
                Eval::Quiet
            });
        };
        let (other, there, back) = match start {
            Side::Below => (Side::Above, Direction::Up, Direction::Down),
            Side::Above => (Side::Below, Direction::Down, Direction::Up),
        };
        let crossed = |h: &Hit| side(h.left - h.right) == Some(other);
        let excursion = if crossed(&end) {
            None
        } else {
            points.into_iter().find(crossed)
        };
        if end_side != Some(other) && excursion.is_none() {
            state.side = Some(start);
            return Ok(Eval::Quiet);
        }
        let returned = end_side == Some(start);
        state.side = Some(if returned { start } else { other });
        Ok(if direction == Direction::Any || direction == there {
            Eval::Hit(Hit {
                direction: Some(there),
                ..excursion.unwrap_or(end)
            })
        } else if returned {
            Eval::Hit(Hit {
                direction: Some(back),
                ..end
            })
        } else {
            Eval::Quiet
        })
    }
}

fn known(reading: Reading) -> Result<Option<f64>, NotNow> {
    match reading {
        Reading::Value(v) if v.is_finite() => Ok(Some(v)),
        Reading::Value(_) | Reading::Na => Ok(None),
        Reading::Unavailable => Err(NotNow),
    }
}

fn side(difference: f64) -> Option<Side> {
    if difference > 0.0 {
        Some(Side::Above)
    } else if difference < 0.0 {
        Some(Side::Below)
    } else {
        None
    }
}

fn holds(op: Op, difference: f64) -> bool {
    match op {
        Op::Above => difference > 0.0,
        Op::Below => difference < 0.0,
        Op::Appears => difference != 0.0,
    }
}

fn finish(entry: &mut Entry, found: Option<Found>, now: i64, out: &mut Outcome) {
    let Some(Found {
        hit,
        words,
        candle,
        event_at,
        late,
        count,
    }) = found
    else {
        return;
    };
    let Entry { alert, state } = entry;
    state.fired_count += 1;
    let title = if alert.name.trim().is_empty() {
        format!("{} {}", template::ticker(alert), alert.series.tf)
    } else {
        alert.name.clone()
    };
    let mut firing = Firing {
        id: format!("{}:{}", alert.id, state.fired_count),
        alert_id: alert.id.clone(),
        name: alert.name.clone(),
        series: alert.series.clone(),
        title,
        body: String::new(),
        candle,
        price: hit.price,
        left: hit.left,
        right: hit.right,
        direction: hit.direction,
        event_at,
        fired_at: now,
        late,
        count,
    };
    firing.body = template::render(alert, &firing, &words);
    if late {
        firing.body += &format!("\nSent late: this was {} ago.", ago(now - event_at));
    }
    out.persist.insert(alert.id.clone());
    out.firings.push(firing);
}
