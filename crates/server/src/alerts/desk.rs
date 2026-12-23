//! The bars, indicators and drawn lines that the alert rules look at.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    time::{Duration, Instant},
};

use serde_json::{Map, Value};
use wickit_alerts::{
    Alert, Candle, DrawingRef, IndicatorRef, Market as Rules, Reading, SeriesKey, Words,
};
use wickit_core::{Bar, Calendar, Timeframe};
use wickit_indicators::{Instance as Indicator, Plot};
use wickit_script::{Script, Symbol};

use super::lines::{Axis, Line};
use crate::scripts::PREFIX;

/// The scripts that alerts use, by id, or why one cannot be used.
pub type Shelf = HashMap<String, Result<Script, String>>;

/// Enough for a 200-bar average to settle to the same digits as on the chart.
pub const WARM_UP: usize = 1500;
const MOST: usize = 5000;
/// Finished values kept per indicator, for lines that are drawn shifted into the future.
const ROWS: usize = 200;
/// A bar this long past its end gets no more trades, whatever the feed says.
const OVERDUE: i64 = 120;
/// All alerts wait while one indicator runs. So long may it take over its whole history, and so long
/// for a price after that.
const FIRST_RUN: Duration = Duration::from_secs(20);
const LATER_RUN: Duration = Duration::from_secs(3);

/// One indicator with its settings, at some bar of its series.
struct Calc {
    made: Indicator,
    /// Label of the newest bar it has seen.
    at: Option<i64>,
    /// And that bar itself.
    seen: Option<Candle>,
    /// Final values of the bars before `at`.
    rows: VecDeque<Vec<f64>>,
    /// Why it is not run any more.
    trouble: Option<String>,
}

/// One series that alerts watch.
pub struct Track {
    pub tf: Timeframe,
    calendar: Calendar,
    symbol: Symbol,
    bars: Vec<Bar>,
    /// Live bars alone say nothing about the ones before them.
    loaded: bool,
    calcs: RefCell<HashMap<String, Calc>>,
    /// An indicator has just got into trouble.
    news: Cell<bool>,
}

impl Track {
    pub fn new(tf: Timeframe, calendar: Calendar, symbol: Symbol) -> Self {
        Self {
            tf,
            calendar,
            symbol: Symbol {
                tf_secs: tf.secs(),
                ..symbol
            },
            bars: Vec::new(),
            loaded: false,
            calcs: RefCell::default(),
            news: Cell::new(false),
        }
    }

    /// The code of a script has changed.
    pub fn forget(&mut self, id: &str) {
        self.calcs.get_mut().retain(|_, c| c.made.meta().id != id);
    }

    /// Fresh history. Bars that arrived live while it was loading stay.
    pub fn replace(&mut self, mut bars: Vec<Bar>) {
        let from = bars.last().map_or(i64::MIN, |b| b.t);
        bars.extend(self.bars.iter().filter(|b| b.t > from));
        self.bars = bars;
        self.loaded = true;
        self.calcs.get_mut().clear();
    }

    /// A live bar: a newer state of the last one, or the next. An older one needs a reload.
    pub fn put(&mut self, bar: Bar) {
        match self.bars.last_mut() {
            Some(last) if last.t == bar.t => *last = bar,
            Some(last) if last.t > bar.t => {
                if let Ok(i) = self.bars.binary_search_by_key(&bar.t, |b| b.t) {
                    self.bars[i] = bar;
                    self.calcs.get_mut().clear();
                }
            }
            _ => self.bars.push(bar),
        }
        if self.bars.len() > MOST + WARM_UP {
            self.bars.drain(..WARM_UP);
        }
    }

    /// The bar as the rules see it. They work with instants, so a daily bar gets its opening time
    /// in place of its date.
    pub fn candle(&self, bar: &Bar, closed: bool, now: i64) -> Candle {
        let (t, closes_at) = self.calendar.span(self.tf, bar.t);
        Candle {
            t,
            closes_at,
            o: bar.o,
            h: bar.h,
            l: bar.l,
            c: bar.c,
            v: bar.v,
            closed: closed || closes_at + OVERDUE < now,
        }
    }

    /// Every bar that closes after `since`, for a catch-up with data asked for at `asked`.
    pub fn candles_since(&self, since: i64, asked: i64) -> Vec<Candle> {
        // An exchange's list can lag a few seconds behind its own trades.
        const SETTLED: i64 = 10;
        let mut out = Vec::new();
        for bar in &self.bars {
            let mut candle = self.candle(bar, false, asked);
            if candle.closes_at <= since {
                continue;
            }
            candle.closed = candle.closes_at + SETTLED <= asked;
            out.push(candle);
            if !candle.closed {
                break;
            }
        }
        out
    }

    /// Bars to load so that everything `since` and the start of each line is there.
    pub fn depth(tf: Timeframe, since: i64, now: i64, indicators: bool) -> usize {
        let span = usize::try_from((now - since) / tf.secs()).unwrap_or(0) + 3;
        span.max(if indicators { WARM_UP } else { 10 }).min(MOST)
    }

    fn label(&self, candle: &Candle) -> i64 {
        self.calendar.bucket(self.tf, candle.t)
    }

    /// Runs `r` with `candle` as the newest bar, then asks `f` about it.
    fn at<T>(
        &self,
        shelf: &Shelf,
        r: &IndicatorRef,
        candle: &Candle,
        f: impl FnOnce(&Calc) -> T,
    ) -> Option<T> {
        let key = key(r);
        let mut calcs = self.calcs.borrow_mut();
        if !calcs.contains_key(&key) {
            let made = make(shelf, r, &self.symbol).ok()?;
            calcs.insert(key.clone(), Calc::new(made));
        }
        let calc = calcs.get_mut(&key).expect("just made");
        if calc.trouble.is_some() {
            return None;
        }
        if calc.seen != Some(*candle) {
            let label = self.label(candle);
            let run = AssertUnwindSafe(|| calc.go_to(&self.bars, label, candle));
            calc.trouble = match catch_unwind(run) {
                Ok(true) => calc.made.error().map(Into::into),
                Ok(false) => Some("This indicator takes too long for an alert.".into()),
                Err(_) => Some("This indicator stopped working.".into()),
            };
            if calc.trouble.is_some() {
                self.news.set(true);
                return None;
            }
        }
        Some(f(calc))
    }

    fn read(&self, shelf: &Shelf, r: &IndicatorRef, candle: &Candle, back: usize) -> Reading {
        if !self.loaded || (r.id.starts_with(PREFIX) && !shelf.contains_key(&r.id)) {
            return Reading::Unavailable;
        }
        let value = self.at(shelf, r, candle, |calc| calc.value(&r.output, back));
        value
            .flatten()
            .filter(|v| v.is_finite())
            .map_or(Reading::Na, Reading::Value)
    }

    fn words(&self, shelf: &Shelf, r: &IndicatorRef, candle: &Candle) -> Words {
        let words = self.at(shelf, r, candle, |calc| calc.words(&r.output));
        words.unwrap_or_default()
    }
}

const fn input(bar: &Bar) -> wickit_indicators::Bar {
    let Bar { t, o, h, l, c, v } = *bar;
    wickit_indicators::Bar { t, o, h, l, c, v }
}

fn key(r: &IndicatorRef) -> String {
    format!("{} {}", r.id, serde_json::json!(r.params))
}

fn make(shelf: &Shelf, r: &IndicatorRef, symbol: &Symbol) -> Result<Indicator, String> {
    let mut settings: Map<String, Value> = match serde_json::to_value(&r.params) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    let made = if r.id.starts_with(PREFIX) {
        let script = match shelf.get(&r.id) {
            Some(Ok(script)) => script,
            Some(Err(why)) => return Err(why.clone()),
            None => return Err("This indicator is still being read.".into()),
        };
        // Another version of the code may have fewer settings.
        settings.retain(|id, _| script.meta().params.iter().any(|p| p.id == id));
        script.instance(&settings, symbol.clone())
    } else {
        Indicator::on_market(&r.id, &settings, symbol.tf_secs, symbol.market)
    };
    made.map_err(|e| e.0)
}

/// Whether an alert can work with its indicators, or what is wrong, in words for the person.
pub fn check(shelf: &Shelf, alert: &Alert, tf: Timeframe) -> Result<(), String> {
    for r in alert.condition.indicators() {
        let symbol = Symbol {
            tf_secs: tf.secs(),
            ..Symbol::default()
        };
        let meta = make(shelf, r, &symbol)?.meta();
        let signal = alert.condition.signal().is_some();
        let known = meta.outputs.iter().find(|o| o.id == r.output);
        if !known.is_some_and(|o| !signal || is_signal(o.plot)) {
            let what = if signal { "signal" } else { "line" };
            return Err(format!("{} has no such {what}.", meta.name));
        }
    }
    Ok(())
}

const fn is_signal(plot: Plot) -> bool {
    matches!(plot, Plot::Mark | Plot::Alert)
}

impl Calc {
    const fn new(made: Indicator) -> Self {
        Self {
            made,
            at: None,
            seen: None,
            rows: VecDeque::new(),
            trouble: None,
        }
    }

    /// Steps over all bars before `label` and then to `candle`, which has this label. False when it
    /// took too long.
    fn go_to(&mut self, bars: &[Bar], label: i64, candle: &Candle) -> bool {
        self.seen = None;
        if self.at.is_some_and(|at| at > label) {
            self.at = None;
        }
        let end = bars.partition_point(|b| b.t < label);
        let last = input(&Bar {
            t: label,
            o: candle.o,
            h: candle.h,
            l: candle.l,
            c: candle.c,
            v: candle.v,
        });
        // What a script says about a finished bar can depend on that.
        let now = candle.closes_at - i64::from(!candle.closed);
        let (start, limit) = if let Some(at) = self.at {
            self.made.set_now(i64::MAX);
            // The bar it stands on may have been tried with other prices, so it is done again.
            (bars.partition_point(|b| b.t < at), LATER_RUN)
        } else {
            self.rows.clear();
            self.made.set_now(now);
            let all: Vec<_> = bars[..end].iter().map(input).chain([last]).collect();
            self.made.begin(&all);
            (0, FIRST_RUN)
        };
        self.at = Some(label);
        let begun = Instant::now();
        for bar in bars.get(start..end).unwrap_or_default() {
            let Some(row) = self.made.update(&input(bar)) else {
                continue;
            };
            let row = row.to_vec();
            self.finish_row();
            self.rows.push_back(row);
            if self.rows.len() > ROWS {
                self.rows.pop_front();
            }
            if begun.elapsed() > limit {
                return false;
            }
        }
        self.made.set_now(now);
        self.made.update(&last);
        self.finish_row();
        self.seen = Some(*candle);
        begun.elapsed() <= limit
    }

    /// Some indicators only know the values of a bar for good when the next one begins.
    fn finish_row(&mut self) {
        if let (Some(closed), Some(row)) = (self.made.closed(), self.rows.back_mut()) {
            row.copy_from_slice(closed);
        }
    }

    /// What is drawn `back` bars before the newest one.
    fn value(&self, output: &str, back: usize) -> Option<f64> {
        let outputs = self.made.meta().outputs;
        let i = outputs.iter().position(|o| o.id == output)?;
        let shift = if is_signal(outputs[i].plot) {
            // A sign may be drawn at an earlier bar, but it appears now.
            0
        } else {
            // A line drawn at this bar was calculated `shift` bars earlier. One that is drawn
            // further back has nothing newer than what it says now.
            usize::try_from(self.made.offsets()[i]).unwrap_or(0)
        };
        match shift + back {
            0 => Some(self.made.last()[i]),
            n => Some(self.rows[self.rows.len().checked_sub(n)?][i]),
        }
    }

    fn words(&self, output: &str) -> Words {
        let outputs = self.made.meta().outputs;
        let Some(signal) = outputs.iter().find(|o| o.id == output) else {
            return Words::default();
        };
        let drawn = |p: Plot| !matches!(p, Plot::Alert | Plot::Tint | Plot::Hidden | Plot::Shape);
        let said = if signal.id == "alert" {
            self.made.said().join("\n").chars().take(1000).collect()
        } else {
            String::new()
        };
        Words {
            said,
            message: signal.message.to_owned(),
            plots: (outputs.iter().zip(self.made.last()))
                .filter(|(o, _)| drawn(o.plot))
                .map(|(o, x)| (o.name.to_owned(), *x))
                .collect(),
        }
    }
}

#[derive(Default)]
pub struct Desk {
    pub tracks: HashMap<SeriesKey, Track>,
    /// Drawn lines by the symbol that they were drawn on.
    pub lines: HashMap<String, Vec<Line>>,
    pub shelf: Shelf,
}

impl Desk {
    /// Why an alert that is watched gets no answers from its indicators.
    pub fn trouble(&self, alert: &Alert) -> Option<String> {
        let track = self.tracks.get(&alert.series)?;
        let waiting =
            |r: &IndicatorRef| r.id.starts_with(PREFIX) && !self.shelf.contains_key(&r.id);
        if alert.condition.indicators().any(waiting) {
            return None;
        }
        if let Err(why) = check(&self.shelf, alert, track.tf) {
            return Some(why);
        }
        let calcs = track.calcs.borrow();
        let mut all = alert.condition.indicators();
        all.find_map(|r| calcs.get(&key(r))?.trouble.clone())
    }

    /// Whether there is new trouble to tell about.
    pub fn news(&self) -> bool {
        self.tracks.values().filter(|t| t.news.take()).count() > 0
    }
}

impl Rules for Desk {
    fn previous_bar(&self, series: &SeriesKey, t: i64) -> Option<Candle> {
        let track = self.tracks.get(series)?;
        let label = track.calendar.bucket(track.tf, t);
        let i = track.bars.partition_point(|b| b.t < label);
        Some(track.candle(&track.bars[i.checked_sub(1)?], true, t))
    }

    fn indicator(&self, series: &SeriesKey, r: &IndicatorRef, c: &Candle, back: usize) -> Reading {
        self.tracks
            .get(series)
            .map_or(Reading::Unavailable, |t| t.read(&self.shelf, r, c, back))
    }

    fn words(&self, series: &SeriesKey, r: &IndicatorRef, c: &Candle) -> Words {
        let track = self.tracks.get(series);
        track.map_or_else(Words::default, |t| t.words(&self.shelf, r, c))
    }

    fn drawing(&self, series: &SeriesKey, d: &DrawingRef, c: &Candle, back: usize) -> Reading {
        let Some(track) = self.tracks.get(series).filter(|t| t.loaded) else {
            return Reading::Unavailable;
        };
        let lines = self.lines.get(super::plain(&series.symbol));
        let Some(line) = lines.and_then(|all| all.iter().find(|l| l.id == d.id)) else {
            return Reading::Na;
        };
        let label = track.label(c);
        let Ok(i) = track.bars.binary_search_by_key(&label, |b| b.t) else {
            return Reading::Unavailable;
        };
        let axis = Axis {
            bars: &track.bars,
            calendar: &track.calendar,
            tf: track.tf,
        };
        i.checked_sub(back)
            .and_then(|place| line.price(axis, place, d.log))
            .map_or(Reading::Na, Reading::Value)
    }
}

#[cfg(test)]
mod tests {
    use wickit_alerts::ParamValue;
    use wickit_indicators::Market;

    use super::*;

    const Q: i64 = 900;

    fn bar(n: i64) -> Bar {
        let c = 100.0 + ((n * 7919) % 101) as f64 / 10.0;
        Bar {
            t: n * Q,
            o: c - 0.3,
            h: c + 1.0,
            l: c - 1.0,
            c,
            v: 5.0 + (n % 7) as f64,
        }
    }

    fn key() -> SeriesKey {
        SeriesKey::new("coinbase:BTC-USD", "15m")
    }

    fn desk(bars: Vec<Bar>) -> Desk {
        let mut track = Track::new(Timeframe::M15, Calendar::Utc, Symbol::default());
        track.replace(bars);
        Desk {
            tracks: [(key(), track)].into(),
            ..Desk::default()
        }
    }

    fn wants(id: &str, output: &str, params: &[(&str, f64)]) -> IndicatorRef {
        IndicatorRef {
            id: id.into(),
            params: params
                .iter()
                .map(|(k, v)| ((*k).to_owned(), ParamValue::Number(*v)))
                .collect(),
            output: output.into(),
            label: String::new(),
        }
    }

    fn value(reading: Reading) -> f64 {
        match reading {
            Reading::Value(v) => v,
            other => panic!("{other:?}"),
        }
    }

    /// The whole column of an indicator, worked out in one go as the chart does.
    fn column(r: &IndicatorRef, bars: &[Bar]) -> Vec<f64> {
        let Ok(Value::Object(settings)) = serde_json::to_value(&r.params) else {
            panic!()
        };
        let mut all = Indicator::on_market(&r.id, &settings, Q, Market::Always).unwrap();
        let i = all.meta().outputs.iter().position(|o| o.id == r.output);
        all.compute(&bars.iter().map(input).collect::<Vec<_>>())
            .swap_remove(i.unwrap())
    }

    #[test]
    fn values_match_the_chart_in_any_order() {
        let bars: Vec<Bar> = (0..300).map(bar).collect();
        let desk = desk(bars.clone());
        let track = &desk.tracks[&key()];
        for r in [
            wants("rsi", "rsi", &[("length", 14.0)]),
            wants("ema", "ma", &[("length", 21.0)]),
        ] {
            let expected = column(&r, &bars);
            for n in [299, 298, 299, 150, 151, 152, 299] {
                let candle = track.candle(&bars[n], true, 0);
                let probe = Candle {
                    c: candle.h,
                    ..candle
                };
                desk.indicator(&key(), &r, &probe, 0);
                let now = value(desk.indicator(&key(), &r, &candle, 0));
                let before = value(desk.indicator(&key(), &r, &candle, 1));
                assert_eq!(
                    (now, before),
                    (expected[n], expected[n - 1]),
                    "{} {n}",
                    r.id
                );
            }
        }
    }

    #[test]
    fn a_probe_changes_nothing_for_the_bars_after_it() {
        let mut all: Vec<Bar> = (0..120).map(bar).collect();
        let next = all.pop().unwrap();
        let mut desk = desk(all.clone());
        let r = wants("ema", "ma", &[("length", 9.0)]);
        let last = desk.tracks[&key()].candle(&all[118], true, 0);
        let spike = Candle { c: 500.0, ..last };
        desk.indicator(&key(), &r, &spike, 0);
        desk.tracks.get_mut(&key()).unwrap().put(next);
        let candle = desk.tracks[&key()].candle(&next, true, 0);
        all.push(next);
        let got = value(desk.indicator(&key(), &r, &candle, 0));
        assert_eq!(got, *column(&r, &all).last().unwrap());
    }

    #[test]
    fn shifted_lines_are_read_where_they_are_drawn() {
        let bars: Vec<Bar> = (0..200).map(bar).collect();
        let desk = desk(bars.clone());
        let candle = desk.tracks[&key()].candle(&bars[199], true, 0);
        let r = wants("ichimoku", "span_a", &[]);
        let made = Indicator::on_market("ichimoku", &Map::new(), Q, Market::Always).unwrap();
        let i = made.meta().outputs.iter().position(|o| o.id == "span_a");
        let shift = made.offsets()[i.unwrap()] as usize;
        assert!(shift > 0);
        let expected = column(&r, &bars);
        assert_eq!(
            value(desk.indicator(&key(), &r, &candle, 0)),
            expected[199 - shift]
        );
        assert_eq!(
            value(desk.indicator(&key(), &r, &candle, 1)),
            expected[198 - shift]
        );
    }

    #[test]
    fn a_catch_up_stops_at_the_first_open_bar() {
        let mut track = Track::new(Timeframe::M15, Calendar::Utc, Symbol::default());
        track.replace((0..5).map(bar).collect());
        let list = |since, asked| {
            let candles = track.candles_since(since, asked);
            candles
                .iter()
                .map(|c| (c.t / Q, c.closed))
                .collect::<Vec<_>>()
        };
        assert_eq!(list(2 * Q, 4 * Q + 100), [(2, true), (3, true), (4, false)]);
        // Bar 3 closed two seconds ago: wait until the exchange has all of it.
        assert_eq!(list(2 * Q, 4 * Q + 2), [(2, true), (3, false)]);
    }

    /// Draws an average, gives signals of every kind, and keeps a value that only counts at the end
    /// of a bar.
    const OWN: &str = "//@version=5
indicator('Own', overlay = true)
length = input.int(5, 'Length')
var float kept = 0
if barstate.isconfirmed
    kept := kept + close
average = ta.sma(close, length)
plot(average, 'Average')
plot(kept, 'Kept')
plotshape(ta.crossover(close, average), 'Up', offset = -3)
alertcondition(ta.crossunder(close, average), 'Down', 'Fell to {{close}}')
if close > 109
    alert('High: ' + str.tostring(close), alert.freq_once_per_bar_close)
";

    fn script(source: &str) -> Script {
        let origin = wickit_script::Origin {
            id: "script:own".into(),
            ..wickit_script::Origin::default()
        };
        wickit_script::compile(source, &origin, &wickit_script::Libraries::new()).unwrap()
    }

    fn with_script(bars: Vec<Bar>, source: &str) -> Desk {
        let mut desk = desk(bars);
        desk.shelf.insert("script:own".into(), Ok(script(source)));
        desk
    }

    fn id_of(script: &Script, name: &str) -> &'static str {
        let mut outputs = script.meta().outputs.iter();
        outputs.find(|o| o.name == name).unwrap().id
    }

    #[test]
    fn scripts_give_what_the_chart_shows() {
        let bars: Vec<Bar> = (0..200).map(bar).collect();
        let desk = with_script(bars.clone(), OWN);
        let own = script(OWN);
        let track = &desk.tracks[&key()];
        let symbol = Symbol {
            tf_secs: Q,
            ..Symbol::default()
        };
        let settings: Map<String, Value> = [("length".to_owned(), 8.into())].into_iter().collect();
        let param = own.meta().params[0].id;
        let settings = settings
            .into_iter()
            .map(|(_, v)| (param.to_owned(), v))
            .collect();
        let mut chart = own.instance(&settings, symbol).unwrap();
        let columns = chart.compute(&bars.iter().map(input).collect::<Vec<_>>());
        for name in ["Average", "Kept", "Up", "Down"] {
            let r = wants("script:own", id_of(&own, name), &[(param, 8.0)]);
            let i = own
                .meta()
                .outputs
                .iter()
                .position(|o| o.id == r.output)
                .unwrap();
            for n in [190, 191, 192, 150, 151, 199] {
                let open = track.candle(&bars[n], false, 0);
                let probe = Candle { c: open.h, ..open };
                desk.indicator(&key(), &r, &probe, 0);
                let closed = Candle {
                    closed: true,
                    ..open
                };
                for back in [0, 1] {
                    let expected = columns[i][n - back];
                    let got = desk.indicator(&key(), &r, &closed, back);
                    let expected = if expected.is_finite() {
                        Reading::Value(expected)
                    } else {
                        Reading::Na
                    };
                    assert_eq!(got, expected, "{name} {n} {back}");
                }
            }
        }
    }

    #[test]
    fn a_script_brings_its_own_words() {
        let bars: Vec<Bar> = (0..200).map(bar).collect();
        let desk = with_script(bars.clone(), OWN);
        let own = script(OWN);
        let n = (0..200).rfind(|n| bars[*n].c > 109.0).unwrap();
        let closed = desk.tracks[&key()].candle(&bars[n], true, 0);
        let open = Candle {
            closed: false,
            ..closed
        };
        let any = wants("script:own", "alert", &[]);
        // It only wants to speak when the bar is over.
        assert_eq!(desk.indicator(&key(), &any, &open, 0), Reading::Na);
        assert_eq!(value(desk.indicator(&key(), &any, &closed, 0)), 1.0);
        let words = desk.words(&key(), &any, &closed);
        assert_eq!(words.said, format!("High: {}", bars[n].c));
        let names: Vec<_> = words.plots.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["Average", "Kept", "Up"]);
        let down = wants("script:own", id_of(&own, "Down"), &[]);
        assert_eq!(
            desk.words(&key(), &down, &closed).message,
            "Fell to {{close}}"
        );
    }

    fn on_signal(r: IndicatorRef) -> Alert {
        serde_json::from_value(serde_json::json!({
            "id": "a", "symbol": "coinbase:BTC-USD", "tf": "15m", "check": "barClose",
            "repeat": {"type": "once"}, "condition": {"type": "compare", "op": "appears",
                "left": {"type": "indicator", "id": r.id, "output": r.output},
                "right": {"type": "level", "value": 0}}}))
        .unwrap()
    }

    #[test]
    fn trouble_with_a_script_is_told_and_does_not_spread() {
        let bars: Vec<Bar> = (0..200).map(bar).collect();
        let stops = "//@version=5\nindicator('Stops')\nif bar_index == 50\n    runtime.error('Not on this chart')\nplot(close, 'Line')\nalertcondition(true, 'Sign')\n";
        let mut desk = with_script(bars.clone(), stops);
        let candle = desk.tracks[&key()].candle(&bars[199], true, 0);
        let alert = on_signal(wants("script:own", "a0", &[]));
        let r = alert.condition.signal().unwrap();
        assert_eq!(desk.trouble(&alert), None);
        assert_eq!(desk.indicator(&key(), r, &candle, 0), Reading::Na);
        assert!(desk.news() && !desk.news());
        assert_eq!(desk.trouble(&alert).as_deref(), Some("Not on this chart"));
        let ema = wants("ema", "ma", &[("length", 9.0)]);
        value(desk.indicator(&key(), &ema, &candle, 0));

        // A line is not a signal.
        let line = on_signal(wants("script:own", "p0", &[]));
        assert_eq!(
            desk.trouble(&line).as_deref(),
            Some("Stops has no such signal.")
        );
        desk.shelf
            .insert("script:own".into(), Err("Removed.".into()));
        assert_eq!(desk.trouble(&alert).as_deref(), Some("Removed."));
        // Not read yet: the bar is asked about again later.
        desk.shelf.clear();
        assert_eq!(desk.trouble(&alert), None);
        assert_eq!(desk.indicator(&key(), r, &candle, 0), Reading::Unavailable);
    }
}
