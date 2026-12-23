//! Prices of the lines that people drew, at any bar. `web/src/draw/` paints the same lines.

use serde::Deserialize;
use serde_json::Value;
use wickit_core::{Bar, Calendar, Timeframe};

/// Bars counted one by one past the newest one. Far beyond any line that is still in view.
const MAX_AHEAD: i64 = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Trend,
    Ray,
    Extended,
    HLine,
    HRay,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
struct Point {
    time: f64,
    price: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Line {
    pub id: String,
    kind: Kind,
    points: Vec<Point>,
}

/// The lines in a saved `draw:` document. Other drawings have no single price and are skipped.
pub fn read(document: &str) -> Vec<Line> {
    let mut document: Value = serde_json::from_str(document).unwrap_or_default();
    let Some(Value::Array(list)) = document.get_mut("drawings").map(Value::take) else {
        return Vec::new();
    };
    let lines = list.into_iter().filter_map(|d| {
        let line: Line = serde_json::from_value(d).ok()?;
        let enough = match line.kind {
            Kind::HLine | Kind::HRay => 1,
            _ => 2,
        };
        let sane = |p: &Point| p.time.is_finite() && p.price.is_finite();
        (line.points.len() == enough && line.points.iter().all(sane)).then_some(line)
    });
    lines.collect()
}

/// Bars of one chart, to turn times into places on it.
#[derive(Clone, Copy)]
pub struct Axis<'a> {
    pub bars: &'a [Bar],
    pub calendar: &'a Calendar,
    pub tf: Timeframe,
}

impl Axis<'_> {
    /// Number of the bar that contains the instant `time`. Weekends take no room on a chart, so
    /// bars are counted, not hours. Times before the first bar are only estimated.
    fn place(&self, time: i64) -> Option<f64> {
        let (first, last) = (self.bars.first()?, self.bars.last()?);
        let label = self.calendar.bucket(self.tf, time);
        if label < first.t {
            return Some((label - first.t) as f64 / self.tf.secs() as f64);
        }
        let mut place = self.bars.partition_point(|b| b.t <= label) as i64 - 1;
        let mut at = last.t;
        while at < label && place < self.bars.len() as i64 + MAX_AHEAD {
            at = self.calendar.next(self.tf, at);
            place += 1;
        }
        Some(place as f64)
    }
}

impl Line {
    /// Earliest instant that has to be on the chart to place the line exactly.
    pub fn since(&self) -> Option<i64> {
        let times = self.points.iter().map(|p| p.time as i64);
        match self.kind {
            Kind::HLine | Kind::HRay => None,
            _ => times.min(),
        }
    }

    /// Price of the line at the bar with number `place`, `None` where it is not drawn.
    /// `log`: straight on a log scale.
    pub fn price(&self, axis: Axis<'_>, place: usize, log: bool) -> Option<f64> {
        let at = place as f64;
        let a = self.points[0];
        if self.kind == Kind::HLine {
            return Some(a.price);
        }
        let from = axis.place(a.time as i64)?;
        if self.kind == Kind::HRay {
            return (at >= from).then_some(a.price);
        }
        let b = self.points[1];
        let to = axis.place(b.time as i64)?;
        let share = (at - from) / (to - from);
        let drawn = match self.kind {
            Kind::Trend => (0.0..=1.0).contains(&share),
            Kind::Ray => share >= 0.0,
            _ => share.is_finite(),
        };
        if !drawn || !share.is_finite() {
            return None;
        }
        Some(if log && a.price > 0.0 && b.price > 0.0 {
            a.price * (b.price / a.price).powf(share)
        } else {
            a.price + (b.price - a.price) * share
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const H: i64 = 3600;

    fn bars(labels: impl IntoIterator<Item = i64>) -> Vec<Bar> {
        let bar = |t| Bar {
            t,
            o: 1.0,
            h: 1.0,
            l: 1.0,
            c: 1.0,
            v: 1.0,
        };
        labels.into_iter().map(bar).collect()
    }

    fn line(kind: &str, points: &[(i64, f64)]) -> Line {
        let points: Vec<Value> = points
            .iter()
            .map(|(time, price)| json!({"time": time, "price": price}))
            .collect();
        let doc = json!({"drawings": [{"id": "a", "kind": kind, "points": points, "style": {}}]});
        read(&doc.to_string()).remove(0)
    }

    #[test]
    fn each_kind_ends_where_it_is_drawn() {
        let bars = bars((0..20).map(|n| n * H));
        let axis = Axis {
            bars: &bars,
            calendar: &Calendar::Utc,
            tf: Timeframe::H1,
        };
        // Ten more per bar, from 100 at bar 5 to 150 at bar 10. The second time is inside a bar.
        let points = [(5 * H, 100.0), (10 * H + 600, 150.0)];
        let at = |kind: &str| {
            let line = line(kind, &points);
            [2, 5, 7, 10, 12].map(|n| line.price(axis, n, false))
        };
        let inside = [Some(100.0), Some(120.0), Some(150.0)];
        assert_eq!(at("trend"), [None, inside[0], inside[1], inside[2], None]);
        assert_eq!(
            at("ray"),
            [None, inside[0], inside[1], inside[2], Some(170.0)]
        );
        assert_eq!(at("extended")[0], Some(70.0));
        let level = |kind| {
            let line = line(kind, &points[..1]);
            [2, 12].map(|n| line.price(axis, n, false))
        };
        assert_eq!(level("hline"), [Some(100.0); 2]);
        assert_eq!(level("hray"), [None, Some(100.0)]);
        // Drawn from right to left it is the same line; a ray points the other way.
        let swapped = [points[1], points[0]];
        assert_eq!(line("trend", &swapped).price(axis, 7, false), Some(120.0));
        assert_eq!(line("ray", &swapped).price(axis, 12, false), None);
        assert_eq!(
            line("extended", &[points[0]; 2]).price(axis, 7, false),
            None
        );
    }

    #[test]
    fn log_lines_grow_by_a_factor_and_ends_may_lie_outside() {
        let bars = bars((10..20).map(|n| n * H));
        let axis = Axis {
            bars: &bars,
            calendar: &Calendar::Utc,
            tf: Timeframe::H1,
        };
        let line = line("trend", &[(0, 1.0), (30 * H, 8.0)]);
        assert_eq!(line.price(axis, 0, true), Some(2.0));
        assert_eq!(line.price(axis, 5, false), Some(4.5));
    }

    #[test]
    fn a_weekend_takes_no_room() {
        // Forex, 4 h: Friday 6 March 2026 and Sunday evening after it.
        let calendar = Calendar::Forex;
        let friday = 1_772_805_600; // 14:00 UTC, 09:00 in New York
        let mut labels = vec![friday];
        while labels.len() < 6 {
            labels.push(calendar.next(Timeframe::H4, *labels.last().unwrap()));
        }
        let gap = labels.windows(2).map(|w| w[1] - w[0]).max().unwrap();
        assert!(gap > 40 * H, "the weekend is inside: {labels:?}");
        let bars = bars(labels[..3].iter().copied());
        let axis = Axis {
            bars: &bars,
            calendar: &calendar,
            tf: Timeframe::H4,
        };
        // The far end lies in the future, past the newest bar.
        let line = line("trend", &[(labels[0], 10.0), (labels[5], 15.0)]);
        for (n, price) in [10.0, 11.0, 12.0].into_iter().enumerate() {
            assert_eq!(line.price(axis, n, false), Some(price));
        }
    }

    #[test]
    fn other_drawings_and_broken_ones_are_skipped() {
        let doc = json!({"drawings": [
            {"id": "r", "kind": "rect", "points": [{"time": 1, "price": 1}, {"time": 2, "price": 2}]},
            {"id": "t", "kind": "trend", "points": [{"time": 1, "price": 1}]},
            {"id": "h", "kind": "hline", "points": [{"time": 1, "price": 7}]},
            5,
        ]});
        let ids: Vec<String> = read(&doc.to_string()).into_iter().map(|l| l.id).collect();
        assert_eq!(ids, ["h"]);
        assert!(read("nonsense").is_empty() && read("{}").is_empty());
    }
}
