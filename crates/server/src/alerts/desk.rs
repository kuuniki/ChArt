//! The bars, indicators and drawn lines that the alert rules look at.

use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
};

use serde_json::{Map, Value};
use wickit_alerts::{Candle, DrawingRef, IndicatorRef, Market as Rules, Reading, SeriesKey};
use wickit_core::{Bar, Calendar, Timeframe};
use wickit_indicators::{Instance, Market};

use super::lines::{Axis, Line};

/// Enough for a 200-bar average to settle to the same digits as on the chart.
pub const WARM_UP: usize = 1500;
const MOST: usize = 5000;
/// Finished values kept per indicator, for lines that are drawn shifted into the future.
const ROWS: usize = 200;
/// A bar this long past its end gets no more trades, whatever the feed says.
const OVERDUE: i64 = 120;

/// One indicator with its settings, at some bar of its series.
struct Calc {
    made: Instance,
    /// Label of the newest bar it has seen.
    at: Option<i64>,
    /// Final values of the bars before `at`.
    rows: VecDeque<Vec<f64>>,
}

/// One series that alerts watch.
pub struct Track {
    pub tf: Timeframe,
    calendar: Calendar,
    market: Market,
    bars: Vec<Bar>,
    /// Live bars alone say nothing about the ones before them.
    loaded: bool,
    calcs: RefCell<HashMap<String, Calc>>,
}

impl Track {
    pub fn new(tf: Timeframe, calendar: Calendar, market: Market) -> Self {
        Self {
            tf,
            calendar,
            market,
            bars: Vec::new(),
            loaded: false,
            calcs: RefCell::default(),
        }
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

    /// Whether an indicator and its line exist, in words for the person who asked.
    pub fn check(r: &IndicatorRef, tf: Timeframe) -> Result<(), String> {
        let made = make(r, tf, Market::Always)?;
        let known = made.meta().outputs.iter().any(|o| o.id == r.output);
        known
            .then_some(())
            .ok_or_else(|| format!("{} has no such line.", made.meta().name))
    }

    fn label(&self, candle: &Candle) -> i64 {
        self.calendar.bucket(self.tf, candle.t)
    }

    fn read(&self, r: &IndicatorRef, candle: &Candle, back: usize) -> Reading {
        if !self.loaded {
            return Reading::Unavailable;
        }
        let key = format!("{} {}", r.id, serde_json::json!(r.params));
        let mut calcs = self.calcs.borrow_mut();
        if !calcs.contains_key(&key) {
            let Ok(made) = make(r, self.tf, self.market) else {
                return Reading::Na;
            };
            let calc = Calc {
                made,
                at: None,
                rows: VecDeque::new(),
            };
            calcs.insert(key.clone(), calc);
        }
        let calc = calcs.get_mut(&key).expect("just made");
        let label = self.label(candle);
        calc.go_to(&self.bars, label);
        calc.made.update(&input(&Bar {
            t: label,
            o: candle.o,
            h: candle.h,
            l: candle.l,
            c: candle.c,
            v: candle.v,
        }));
        let meta = calc.made.meta();
        let Some(i) = meta.outputs.iter().position(|o| o.id == r.output) else {
            return Reading::Na;
        };
        // What is drawn at this bar was calculated `shift` bars earlier.
        let shift = calc.made.offsets()[i];
        let Ok(before) = usize::try_from(shift).map(|s| s + back) else {
            return Reading::Na;
        };
        let value = match before {
            0 => calc.made.last()[i],
            n if n <= calc.rows.len() => calc.rows[calc.rows.len() - n][i],
            _ => return Reading::Na,
        };
        if value.is_finite() {
            Reading::Value(value)
        } else {
            Reading::Na
        }
    }
}

const fn input(bar: &Bar) -> wickit_indicators::Bar {
    let Bar { t, o, h, l, c, v } = *bar;
    wickit_indicators::Bar { t, o, h, l, c, v }
}

fn make(r: &IndicatorRef, tf: Timeframe, market: Market) -> Result<Instance, String> {
    let settings: Map<String, Value> = match serde_json::to_value(&r.params) {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    Instance::on_market(&r.id, &settings, tf.secs(), market).map_err(|e| e.0)
}

impl Calc {
    /// Steps over all bars before `label`, so that the next update is that bar.
    fn go_to(&mut self, bars: &[Bar], label: i64) {
        if self.at.is_some_and(|at| at > label) {
            self.made.reset();
            self.rows.clear();
            self.at = None;
        }
        let end = bars.partition_point(|b| b.t < label);
        // The bar it stands on may have been tried with other prices, so it is done again.
        let start = self.at.map_or(0, |at| bars.partition_point(|b| b.t < at));
        for bar in bars.get(start..end).unwrap_or_default() {
            let Some(row) = self.made.update(&input(bar)) else {
                continue;
            };
            self.rows.push_back(row.to_vec());
            if self.rows.len() > ROWS {
                self.rows.pop_front();
            }
        }
        self.at = Some(label);
    }
}

#[derive(Default)]
pub struct Desk {
    pub tracks: HashMap<SeriesKey, Track>,
    /// Drawn lines by the symbol that they were drawn on.
    pub lines: HashMap<String, Vec<Line>>,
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
            .map_or(Reading::Unavailable, |track| track.read(r, c, back))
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
        let mut track = Track::new(Timeframe::M15, Calendar::Utc, Market::Always);
        track.replace(bars);
        Desk {
            tracks: [(key(), track)].into(),
            lines: HashMap::new(),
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
        let mut all = Instance::on_market(&r.id, &settings, Q, Market::Always).unwrap();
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
        let made = Instance::on_market("ichimoku", &Map::new(), Q, Market::Always).unwrap();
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
        let mut track = Track::new(Timeframe::M15, Calendar::Utc, Market::Always);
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
}
