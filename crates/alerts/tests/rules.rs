use std::cell::Cell;

use wickit_alerts::*;

const P: i64 = 900;
const T0: i64 = 1_800_000_000;

/// Closed bars plus one indicator: `mean` of the last two closes. `ready` false = still loading.
struct Fake {
    bars: Vec<Candle>,
    ready: Cell<bool>,
}

impl Fake {
    fn new(bars: Vec<Candle>) -> Self {
        Self {
            bars,
            ready: Cell::new(true),
        }
    }
}

impl Market for Fake {
    fn previous_bar(&self, _: &SeriesKey, t: i64) -> Option<Candle> {
        self.bars.iter().rev().find(|b| b.t < t).copied()
    }

    fn indicator(&self, s: &SeriesKey, r: &IndicatorRef, candle: &Candle, back: usize) -> Reading {
        if !self.ready.get() {
            return Reading::Unavailable;
        }
        if r.output == "high_up" {
            // A signal on every bar that reaches 110.
            return Reading::Value(f64::from(u8::from(candle.c >= 110.0)));
        }
        assert_eq!((r.id.as_str(), r.output.as_str()), ("sma", "ma"));
        let mut series: Vec<Candle> = self
            .bars
            .iter()
            .filter(|b| b.t < candle.t)
            .copied()
            .collect();
        series.push(*candle);
        series.truncate(series.len().saturating_sub(back));
        let _ = s;
        match series.as_slice() {
            [.., a, b] => Reading::Value((a.c + b.c) / 2.0),
            _ => Reading::Na,
        }
    }

    /// A line that rises by one per bar from 100 at bar 0; "gone" was deleted.
    fn drawing(&self, _: &SeriesKey, d: &DrawingRef, candle: &Candle, back: usize) -> Reading {
        match d.id.as_str() {
            "gone" => Reading::Na,
            _ => Reading::Value(100.0 + ((candle.t - T0) / P - back as i64) as f64),
        }
    }

    fn words(&self, _: &SeriesKey, r: &IndicatorRef, candle: &Candle) -> Words {
        Words {
            said: match r.id.as_str() {
                "talks" => format!("I saw {}", candle.c),
                _ => String::new(),
            },
            message: match r.id.as_str() {
                "writes" => {
                    r#"{{ticker}} at {{close}}, {{plot("Mean")}} {{plot_1}} {{plot_9}}"#.into()
                }
                _ => String::new(),
            },
            plots: vec![("First".into(), 1.0), ("Mean".into(), 2.5)],
        }
    }
}

fn key() -> SeriesKey {
    SeriesKey::new("coinbase:BTC-USD", "15m")
}

fn bar(n: i64, o: f64, h: f64, l: f64, c: f64, closed: bool) -> Candle {
    Candle {
        t: T0 + n * P,
        closes_at: T0 + (n + 1) * P,
        o,
        h,
        l,
        c,
        v: 1.0,
        closed,
    }
}

fn price() -> Operand {
    Operand::Price {
        field: PriceField::Close,
    }
}

fn level(value: f64) -> Operand {
    Operand::Level { value }
}

fn mean() -> Operand {
    Operand::Indicator(IndicatorRef {
        id: "sma".into(),
        params: [("length".to_owned(), ParamValue::Number(2.0))].into(),
        output: "ma".into(),
        label: "Mean 2".into(),
    })
}

fn cross(direction: Direction, left: Operand, right: Operand) -> Condition {
    Condition::Cross {
        direction,
        left,
        right,
    }
}

fn alert(condition: Condition, check: Check, repeat: Repeat) -> Alert {
    Alert {
        id: "a".into(),
        name: String::new(),
        ticker: String::new(),
        tick: None,
        series: key(),
        condition,
        check,
        repeat,
        expires_at: None,
        message: String::new(),
    }
}

fn engine(a: Alert, now: i64) -> AlertEngine {
    let mut e = AlertEngine::new(Config::default());
    e.upsert(a, now).unwrap();
    e
}

fn restart(e: &AlertEngine) -> AlertEngine {
    let mut fresh = AlertEngine::new(Config::default());
    for (a, s) in e.iter() {
        let a = serde_json::from_str(&serde_json::to_string(a).unwrap()).unwrap();
        let s = serde_json::from_str(&serde_json::to_string(s).unwrap()).unwrap();
        fresh.restore(a, s).unwrap();
    }
    fresh
}

/// Live update whose data is `at` seconds into bar 0, received at once.
fn live(e: &mut AlertEngine, m: &Fake, c: Candle, at: i64) -> Outcome {
    e.live(&key(), &c, T0 + at, T0 + at, m)
}

#[test]
fn intrabar_crossing_directions() {
    for (direction, first, second, fires) in [
        (Direction::Up, 99.0, 101.0, true),
        (Direction::Up, 101.0, 99.0, false),
        (Direction::Down, 101.0, 99.0, true),
        (Direction::Down, 99.0, 101.0, false),
        (Direction::Any, 99.0, 101.0, true),
        (Direction::Any, 101.0, 99.0, true),
        (Direction::Any, 99.0, 100.0, false),
    ] {
        let m = Fake::new(vec![]);
        let mut e = engine(
            alert(
                cross(direction, price(), level(100.0)),
                Check::Intrabar,
                Repeat::Once,
            ),
            T0 + 5,
        );
        assert!(
            live(&mut e, &m, bar(0, 100.0, 110.0, 90.0, first, false), 10)
                .firings
                .is_empty()
        );
        let out = live(&mut e, &m, bar(0, 100.0, 110.0, 90.0, second, false), 11);
        assert_eq!(
            out.firings.len(),
            usize::from(fires),
            "{direction:?} {first} {second}"
        );
        assert!(out.firings.is_empty() || out.persist.contains("a"));
    }
}

#[test]
fn extremes_from_before_the_alert_do_not_count() {
    let m = Fake::new(vec![]);
    let mut e = engine(
        alert(
            cross(Direction::Up, price(), level(100.0)),
            Check::Intrabar,
            Repeat::Once,
        ),
        T0 + 60,
    );
    // The bar already touched 105 before the alert existed.
    assert!(
        live(&mut e, &m, bar(0, 98.0, 105.0, 97.0, 99.0, false), 61)
            .firings
            .is_empty()
    );
    assert!(
        live(&mut e, &m, bar(0, 98.0, 105.0, 97.0, 99.5, false), 62)
            .firings
            .is_empty()
    );
    let hit = live(&mut e, &m, bar(0, 98.0, 106.0, 97.0, 99.0, false), 63);
    assert_eq!(hit.firings[0].price, 106.0);
    assert_eq!(hit.firings[0].candle.c, 99.0);
}

#[test]
fn a_spike_between_two_updates_is_found() {
    let m = Fake::new(vec![]);
    let mut up = engine(
        alert(
            cross(Direction::Up, price(), level(100.0)),
            Check::Intrabar,
            Repeat::Once,
        ),
        T0 + 1,
    );
    let mut down = engine(
        alert(
            cross(Direction::Down, price(), level(100.0)),
            Check::Intrabar,
            Repeat::Once,
        ),
        T0 + 1,
    );
    for e in [&mut up, &mut down] {
        live(e, &m, bar(0, 99.0, 99.0, 98.0, 99.0, false), 10);
    }
    let spike = bar(0, 99.0, 101.0, 98.0, 99.0, false);
    assert_eq!(
        live(&mut up, &m, spike, 12).firings[0].direction,
        Some(Direction::Up)
    );
    // It went over and came back, so it also crossed down.
    assert_eq!(
        live(&mut down, &m, spike, 12).firings[0].direction,
        Some(Direction::Down)
    );
}

#[test]
fn touching_the_level_and_falling_back_is_not_a_crossing() {
    let m = Fake::new(vec![]);
    let mut e = engine(
        alert(
            cross(Direction::Any, price(), level(100.0)),
            Check::Intrabar,
            Repeat::OncePerBar,
        ),
        T0 + 1,
    );
    for (i, c) in [99.0, 100.0, 99.0, 100.0].into_iter().enumerate() {
        assert!(
            live(
                &mut e,
                &m,
                bar(0, 99.0, 100.0, 98.0, c, false),
                10 + i as i64
            )
            .firings
            .is_empty()
        );
    }
    assert_eq!(
        live(&mut e, &m, bar(0, 99.0, 100.1, 98.0, 100.1, false), 20)
            .firings
            .len(),
        1
    );
}

#[test]
fn a_gap_pauses_the_series_until_history_arrives() {
    let m = Fake::new(vec![]);
    let mut e = engine(
        alert(
            cross(Direction::Up, price(), level(100.0)),
            Check::Intrabar,
            Repeat::Once,
        ),
        T0 + 1,
    );
    live(&mut e, &m, bar(0, 99.0, 99.0, 98.0, 99.0, false), 10);
    // Offline. Bar 1 spiked to 103, bar 2 is quiet.
    let mut e = restart(&e);
    let now = 2 * P + 30;
    let quiet = bar(2, 99.0, 99.0, 99.0, 99.0, false);
    let out = live(&mut e, &m, quiet, now);
    assert!(out.firings.is_empty());
    let need = out.needs_history.unwrap();
    assert!(need.since < T0 + P, "bar 0 was not final yet");
    assert_eq!(e.history_needs(), [need]);

    let bars = [
        bar(0, 99.0, 99.5, 98.0, 99.0, true),
        bar(1, 99.0, 103.0, 98.0, 99.0, true),
        quiet,
    ];
    let out = e.catch_up(&key(), &bars, T0 + now, T0 + now + 1, &m);
    assert_eq!(out.firings.len(), 1);
    let f = &out.firings[0];
    assert_eq!(
        (f.price, f.candle.t, f.event_at),
        (103.0, T0 + P, T0 + 2 * P)
    );
    assert!(!f.late, "30 s old is not worth calling late");
    // Same history again, and after another restart.
    for mut e in [restart(&e), e] {
        assert!(
            e.catch_up(&key(), &bars, T0 + now + 5, T0 + now + 6, &m)
                .firings
                .is_empty()
        );
        assert!(
            live(&mut e, &m, bar(2, 99.0, 105.0, 99.0, 105.0, false), now + 9)
                .firings
                .is_empty()
        );
    }
}

#[test]
fn crash_before_saving_gives_the_same_firing_id() {
    let m = Fake::new(vec![]);
    let a = alert(
        cross(Direction::Up, price(), level(100.0)),
        Check::Intrabar,
        Repeat::OncePerBar,
    );
    let mut e = engine(a, T0 + 1);
    live(&mut e, &m, bar(0, 99.0, 99.0, 98.0, 99.0, false), 10);
    let mut stale = restart(&e);
    let hit = bar(0, 99.0, 101.0, 98.0, 101.0, false);
    let first = live(&mut e, &m, hit, 20).firings.remove(0);
    let again = live(&mut stale, &m, hit, 25).firings.remove(0);
    assert_eq!(first.id, again.id);
}

#[test]
fn late_and_too_old() {
    let m = Fake::new(vec![]);
    let bars = [
        bar(0, 99.0, 99.0, 98.0, 99.0, true),
        bar(1, 99.0, 103.0, 98.0, 99.0, true),
    ];
    for (hours, late, missed) in [(2, 1, 0), (48, 0, 1)] {
        let mut e = engine(
            alert(
                cross(Direction::Up, price(), level(100.0)),
                Check::Intrabar,
                Repeat::Once,
            ),
            T0 + 1,
        );
        live(&mut e, &m, bar(0, 99.0, 99.0, 98.0, 99.0, false), 10);
        let now = T0 + hours * 3600;
        let out = e.catch_up(&key(), &bars, now, now, &m);
        assert_eq!((out.firings.len(), out.missed.len()), (late, missed));
        if late == 1 {
            assert!(out.firings[0].late);
            assert!(out.firings[0].body.contains("Sent late"));
        }
    }
}

#[test]
fn stale_or_broken_updates_change_nothing() {
    let m = Fake::new(vec![]);
    let above = Condition::Compare {
        op: Op::Above,
        left: price(),
        right: level(100.0),
    };
    let mut e = engine(alert(above, Check::Intrabar, Repeat::Once), T0 + 1000);
    let c = bar(0, 105.0, 105.0, 105.0, 105.0, false);
    // Snapshot of data from 10 minutes ago.
    let out = e.live(&key(), &c, T0 + 400, T0 + 1000, &m);
    assert!(out.ignored && out.firings.is_empty() && out.persist.is_empty());
    let nan = Candle { h: f64::NAN, ..c };
    assert!(e.live(&key(), &nan, T0 + 1000, T0 + 1000, &m).ignored);

    // Data older than what was already seen.
    let mut e = engine(
        alert(
            cross(Direction::Any, price(), level(100.0)),
            Check::Intrabar,
            Repeat::OncePerBar,
        ),
        T0,
    );
    live(&mut e, &m, bar(0, 99.0, 99.0, 99.0, 99.0, false), 50);
    assert_eq!(
        live(&mut e, &m, bar(0, 99.0, 101.0, 99.0, 101.0, false), 60)
            .firings
            .len(),
        1
    );
    assert!(
        live(&mut e, &m, bar(0, 99.0, 99.0, 99.0, 99.0, false), 55)
            .firings
            .is_empty()
    );
    // A cached REST answer with less volume than live had is older too.
    let cached = Candle {
        v: 0.5,
        ..bar(0, 99.0, 101.0, 99.0, 99.0, false)
    };
    let out = e.catch_up(&key(), &[cached], T0 + 61, T0 + 61, &m);
    assert!(out.firings.is_empty() && out.persist.is_empty());
    // An old closed bar replayed live.
    assert!(
        live(&mut e, &m, bar(-1, 99.0, 120.0, 9.0, 99.0, true), 62)
            .firings
            .is_empty()
    );
}

#[test]
fn bar_close_follows_pine() {
    // (previous close, close) against 100
    for (before, close, up, down) in [
        (99.0, 101.0, 1, 0),
        (100.0, 101.0, 1, 0),
        (101.0, 100.0, 0, 0),
        (100.0, 99.0, 0, 1),
        (101.0, 99.0, 0, 1),
        (101.0, 102.0, 0, 0),
    ] {
        let m = Fake::new(vec![bar(-1, before, before, before, before, true)]);
        for (direction, want) in [
            (Direction::Up, up),
            (Direction::Down, down),
            (Direction::Any, up + down),
        ] {
            let mut e = engine(
                alert(
                    cross(direction, price(), level(100.0)),
                    Check::BarClose,
                    Repeat::OncePerBar,
                ),
                T0 + 60,
            );
            // A spike inside the bar must not fire.
            assert!(
                live(&mut e, &m, bar(0, before, 200.0, 1.0, 200.0, false), 100)
                    .firings
                    .is_empty()
            );
            let last = bar(0, before, 200.0, 1.0, close, true);
            assert_eq!(
                live(&mut e, &m, last, P + 1).firings.len(),
                want,
                "{before} {close} {direction:?}"
            );
            assert!(live(&mut restart(&e), &m, last, P + 2).firings.is_empty());
        }
    }
}

#[test]
fn bar_that_closed_before_the_alert_is_ignored() {
    let m = Fake::new(vec![bar(-1, 99.0, 99.0, 99.0, 99.0, true)]);
    let a = alert(
        cross(Direction::Up, price(), level(100.0)),
        Check::BarClose,
        Repeat::Once,
    );
    let mut e = engine(a, T0 + P);
    assert!(
        live(&mut e, &m, bar(0, 99.0, 101.0, 99.0, 101.0, true), P)
            .firings
            .is_empty()
    );
}

#[test]
fn late_listed_close_is_not_lost() {
    // Catch-up right after the close, before the exchange lists the closed bar.
    let m = Fake::new(vec![bar(-1, 99.0, 99.0, 99.0, 99.0, true)]);
    let mut e = engine(
        alert(
            cross(Direction::Up, price(), level(100.0)),
            Check::BarClose,
            Repeat::Once,
        ),
        T0 + 60,
    );
    e.catch_up(&key(), &m.bars, T0 + P + 1, T0 + P + 1, &m);
    assert_eq!(
        live(&mut e, &m, bar(0, 99.0, 101.0, 99.0, 101.0, true), P + 5)
            .firings
            .len(),
        1
    );
}

#[test]
fn quiet_market_with_missing_bars_needs_one_fetch() {
    let m = Fake::new(vec![]);
    for check in [Check::Intrabar, Check::BarClose] {
        let mut e = engine(
            alert(
                cross(Direction::Up, price(), level(100.0)),
                check,
                Repeat::Once,
            ),
            T0 + 1,
        );
        let first = bar(0, 99.0, 99.0, 99.0, 99.0, true);
        live(&mut e, &m, first, P);
        let now = 5 * P + 9;
        let next = bar(5, 99.0, 99.0, 99.0, 99.0, false);
        let need = live(&mut e, &m, next, now).needs_history.unwrap();
        assert_eq!(need.since, T0 + P);
        assert!(
            e.catch_up(&key(), &[next], T0 + now, T0 + now, &m)
                .firings
                .is_empty()
        );
        assert!(live(&mut e, &m, next, now + 1).needs_history.is_none());
    }
}

#[test]
fn indicator_against_price_and_level() {
    let m = Fake::new(vec![bar(-1, 100.0, 100.0, 100.0, 100.0, true)]);
    // mean of (100, c): price is over its mean exactly when c > 100.
    let mut e = engine(
        alert(
            cross(Direction::Up, price(), mean()),
            Check::Intrabar,
            Repeat::Once,
        ),
        T0,
    );
    live(&mut e, &m, bar(0, 99.0, 99.0, 99.0, 99.0, false), 5);
    let f = live(&mut e, &m, bar(0, 99.0, 104.0, 99.0, 99.0, false), 6)
        .firings
        .remove(0);
    assert_eq!((f.price, f.left, f.right), (104.0, 104.0, 102.0));

    // The indicator is recomputed at the spike, not at the close.
    let mut e = engine(
        alert(
            cross(Direction::Up, mean(), level(101.0)),
            Check::Intrabar,
            Repeat::Once,
        ),
        T0,
    );
    live(&mut e, &m, bar(0, 99.0, 99.0, 99.0, 99.0, false), 5);
    assert_eq!(
        live(&mut e, &m, bar(0, 99.0, 104.0, 99.0, 99.0, false), 6).firings[0].left,
        102.0
    );

    let mut e = engine(
        alert(
            cross(Direction::Up, price(), mean()),
            Check::BarClose,
            Repeat::Once,
        ),
        T0,
    );
    // The previous bar has no mean yet, so like Pine there is no crossing.
    assert!(
        live(&mut e, &m, bar(0, 99.0, 104.0, 99.0, 104.0, true), P)
            .firings
            .is_empty()
    );
}

#[test]
fn unavailable_indicator_delays_but_does_not_lose() {
    let m = Fake::new(vec![
        bar(-2, 100.0, 100.0, 100.0, 100.0, true),
        bar(-1, 98.0, 98.0, 98.0, 98.0, true),
    ]);
    for check in [Check::Intrabar, Check::BarClose] {
        let mut e = engine(
            alert(cross(Direction::Up, price(), mean()), check, Repeat::Once),
            T0,
        );
        m.ready.set(false);
        let hit = bar(0, 97.0, 104.0, 97.0, 104.0, true);
        let out = live(&mut e, &m, hit, P);
        assert_eq!(out.blocked, ["a"]);
        let next = bar(1, 104.0, 104.0, 104.0, 104.0, false);
        assert!(live(&mut e, &m, next, P + 5).needs_history.is_some());
        m.ready.set(true);
        let out = e.catch_up(&key(), &[hit, next], T0 + P + 6, T0 + P + 6, &m);
        assert_eq!(out.firings.len(), 1, "{check:?}");
    }
}

#[test]
fn once_per_bar_and_cooldown() {
    let m = Fake::new(vec![]);
    let run = |repeat| {
        let mut e = engine(
            alert(
                cross(Direction::Any, price(), level(100.0)),
                Check::Intrabar,
                repeat,
            ),
            T0 + 1,
        );
        let mut times = vec![];
        for i in 0..180 {
            let at = i * 10;
            let c = if i % 2 == 0 { 99.0 } else { 101.0 };
            let n = at / P;
            // Restarting on every update must not matter.
            e = restart(&e);
            if at % P == 0 && n > 0 {
                live(&mut e, &m, bar(n - 1, 99.0, 101.0, 99.0, 101.0, true), at);
            }
            if !live(&mut e, &m, bar(n, 99.0, 101.0, 99.0, c, false), at)
                .firings
                .is_empty()
            {
                times.push(at);
            }
        }
        times
    };
    assert_eq!(run(Repeat::Once), [10]);
    assert_eq!(run(Repeat::OncePerBar), [10, 900]);
    assert_eq!(run(Repeat::Every { cooldown_secs: 600 }), [10, 610, 1210]);
}

#[test]
fn compare_fires_at_once_and_catch_up_folds_repeats() {
    let m = Fake::new(vec![]);
    let above = Condition::Compare {
        op: Op::Above,
        left: price(),
        right: level(100.0),
    };
    let mut e = engine(alert(above, Check::BarClose, Repeat::OncePerBar), T0);
    let bars: Vec<Candle> = (0..6)
        .map(|n| bar(n, 101.0, 101.0, 101.0, 101.0, true))
        .collect();
    let out = e.catch_up(&key(), &bars, T0 + 6 * P, T0 + 6 * P, &m);
    assert_eq!(
        (
            out.firings.len(),
            out.firings[0].count,
            out.firings[0].candle.t
        ),
        (1, 6, T0 + 5 * P)
    );

    let below = Condition::Compare {
        op: Op::Below,
        left: price(),
        right: level(100.0),
    };
    let mut e = engine(alert(below, Check::Intrabar, Repeat::Once), T0 + 5);
    assert!(
        live(&mut e, &m, bar(0, 100.0, 100.0, 50.0, 100.0, false), 6)
            .firings
            .is_empty()
    );
    assert_eq!(
        live(&mut e, &m, bar(0, 100.0, 100.0, 50.0, 99.0, false), 7)
            .firings
            .len(),
        1
    );
}

#[test]
fn snooze_expiry_pause_and_rearm() {
    let m = Fake::new(vec![]);
    let tick = |e: &mut AlertEngine, c: f64, at| {
        live(e, &m, bar(0, 99.0, 101.0, 99.0, c, false), at)
            .firings
            .len()
    };
    let mut a = alert(
        cross(Direction::Any, price(), level(100.0)),
        Check::Intrabar,
        Repeat::Every { cooldown_secs: 10 },
    );
    a.expires_at = Some(T0 + 200);
    let mut e = engine(a, T0 + 1);
    tick(&mut e, 99.0, 2);
    assert!(e.snooze("a", Some(T0 + 50)));
    assert_eq!(tick(&mut e, 101.0, 20), 0);
    assert_eq!(
        tick(&mut e, 101.0, 60),
        0,
        "a crossing during the snooze is not reported afterwards"
    );
    assert_eq!(tick(&mut e, 99.0, 61), 1);

    assert!(e.pause("a"));
    assert!(e.wanted().is_empty());
    assert_eq!(tick(&mut e, 101.0, 90), 0);
    assert!(e.rearm("a", T0 + 100));
    assert_eq!(tick(&mut e, 101.0, 101), 0);
    assert_eq!(tick(&mut e, 99.0, 102), 1);

    let out = live(&mut e, &m, bar(0, 99.0, 101.0, 99.0, 101.0, false), 200);
    assert!(out.firings.is_empty() && out.persist.contains("a"));
    assert_eq!(e.get("a").unwrap().1.status, Status::Expired);
    assert!(!e.snooze("nope", None) && !e.rearm("nope", 0) && !e.pause("nope"));

    let mut a = e.get("a").unwrap().0.clone();
    a.expires_at = Some(T0 + 300);
    e.upsert(a, T0 + 250).unwrap();
    assert_eq!(e.get("a").unwrap().1.status, Status::Active);
    assert!(e.sweep(T0 + 301).is_empty());
    assert_eq!(e.sweep(T0 + 420), ["a"]);
}

#[test]
fn editing_the_text_keeps_the_position_editing_the_rule_does_not() {
    let m = Fake::new(vec![]);
    let mut e = engine(
        alert(
            cross(Direction::Up, price(), level(100.0)),
            Check::Intrabar,
            Repeat::Once,
        ),
        T0,
    );
    live(&mut e, &m, bar(0, 99.0, 99.0, 99.0, 99.0, false), 5);
    let mut a = e.get("a").unwrap().0.clone();
    a.message = "{{ticker}} {{interval}} over {{level}} at {{price}} {{time}} {{what}}".into();
    e.upsert(a.clone(), T0 + 6).unwrap();
    let f = live(&mut e, &m, bar(0, 99.0, 101.5, 99.0, 101.5, false), 7)
        .firings
        .remove(0);
    assert_eq!(
        f.body,
        "BTC-USD 15m over 100 at 101.5 2027-01-15T08:00:00Z {{what}}"
    );
    assert_eq!(f.title, "BTC-USD 15m");

    a.condition = cross(Direction::Up, price(), level(101.0));
    e.upsert(a, T0 + 8).unwrap();
    assert!(
        live(&mut e, &m, bar(0, 99.0, 101.5, 99.0, 101.5, false), 9)
            .firings
            .is_empty()
    );
}

#[test]
fn json_shape_and_validation() {
    let json = r#"{"id":"x","symbol":"kraken:BTC/USD","tf":"4h","check":"barClose",
        "repeat":{"type":"every","cooldownSecs":60},
        "condition":{"type":"cross","direction":"up",
          "left":{"type":"indicator","id":"macd","params":{"fast":12,"src":"close"},"output":"macd"},
          "right":{"type":"indicator","id":"macd","params":{"fast":12,"src":"close"},"output":"signal"}}}"#;
    let a: Alert = serde_json::from_str(json).unwrap();
    a.validate().unwrap();
    assert_eq!(
        serde_json::from_str::<Alert>(&serde_json::to_string(&a).unwrap()).unwrap(),
        a
    );

    let base = || {
        alert(
            cross(Direction::Up, price(), level(1.0)),
            Check::Intrabar,
            Repeat::Once,
        )
    };
    let bad = [
        Alert {
            condition: cross(Direction::Up, level(1.0), level(2.0)),
            ..base()
        },
        Alert {
            condition: cross(Direction::Up, price(), price()),
            ..base()
        },
        Alert {
            condition: cross(Direction::Up, price(), level(f64::NAN)),
            ..base()
        },
        Alert {
            repeat: Repeat::Every { cooldown_secs: 0 },
            ..base()
        },
        Alert {
            id: String::new(),
            ..base()
        },
        Alert {
            message: "x".repeat(1001),
            ..base()
        },
    ];
    for a in bad {
        assert!(a.validate().is_err());
    }
}

/// A random walk seen through random sampling, disconnects, restarts and lost state writes must
/// fire exactly when the tick-by-tick path crosses, and only once.
#[test]
fn random_paths_match_tick_by_tick() {
    let mut seed = 7u64;
    let mut rnd = move |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % n
    };
    let mut fired_runs = 0;
    for run in 0..3000 {
        let m = Fake::new(vec![]);
        let direction = [Direction::Any, Direction::Up, Direction::Down][run % 3];
        let mut e = engine(
            alert(
                cross(direction, price(), level(100.0)),
                Check::Intrabar,
                Repeat::Once,
            ),
            T0,
        );
        let mut saved = restart(&e);
        let mut bars: Vec<Candle> = vec![];
        let (mut side, mut expected, mut fired) = (0i32, false, 0);
        let mut p = 98.0 + rnd(5) as f64;
        let mut offline = 0;
        for i in 0..90i64 {
            let at = i * 50;
            p += rnd(3) as f64 - 1.0;
            let now_side = i32::from(p > 100.0) - i32::from(p < 100.0);
            if now_side != 0 {
                if side != 0 && side != now_side {
                    expected |= match direction {
                        Direction::Any => true,
                        Direction::Up => now_side > 0,
                        Direction::Down => now_side < 0,
                    };
                }
                side = now_side;
            }
            let n = at / P;
            let mut closed_now = None;
            match bars.last_mut() {
                Some(b) if b.t == T0 + n * P => {
                    (b.h, b.l, b.c, b.v) = (b.h.max(p), b.l.min(p), p, b.v + 1.0);
                }
                last => {
                    if let Some(b) = last {
                        b.closed = true;
                        closed_now = Some(*b);
                    }
                    bars.push(bar(n, p, p, p, p, false));
                }
            }
            if offline > 0 {
                offline -= 1;
                continue;
            }
            match rnd(12) {
                0 => offline = rnd(40),
                1 => e = restart(&e),
                // Crash that loses everything since the last periodic save.
                2 => e = restart(&saved),
                3 => saved = restart(&e),
                _ => {}
            }
            let mut outs = vec![];
            if let Some(c) = closed_now {
                outs.push(live(&mut e, &m, c, at));
            }
            outs.push(live(&mut e, &m, *bars.last().unwrap(), at));
            if let Some(need) = outs.iter().find_map(|o| o.needs_history.clone()) {
                let missing: Vec<Candle> = bars
                    .iter()
                    .filter(|b| b.closes_at > need.since)
                    .copied()
                    .collect();
                outs.push(e.catch_up(&key(), &missing, T0 + at, T0 + at, &m));
                assert!(
                    live(&mut e, &m, *bars.last().unwrap(), at)
                        .needs_history
                        .is_none()
                );
            }
            for o in outs {
                if !o.persist.is_empty() {
                    saved = restart(&e);
                }
                fired += o.firings.len();
            }
        }
        // Come back online at the end.
        let end = T0 + 90 * 50;
        for need in e.history_needs() {
            let missing: Vec<Candle> = bars
                .iter()
                .filter(|b| b.closes_at > need.since)
                .copied()
                .collect();
            fired += e.catch_up(&key(), &missing, end, end, &m).firings.len();
        }
        assert!(fired <= 1, "run {run} fired {fired} times");
        // A bar only gives its extremes, so a path that crosses back and forth inside one bar can
        // hide a return trip; every crossing the bars can show must be found.
        if fired == 1 {
            assert!(expected, "run {run} fired without a crossing");
        } else if direction == Direction::Any {
            assert!(!expected, "run {run} missed a crossing");
        }
        fired_runs += fired;
    }
    assert!(fired_runs > 500);
}

fn line(id: &str) -> Operand {
    Operand::Drawing(DrawingRef {
        id: id.into(),
        label: "Trend line".into(),
        log: false,
    })
}

#[test]
fn a_drawn_line_is_followed_bar_by_bar() {
    // The line is at 100, 101, 102. Price stands still and is overtaken by it.
    let bars = [0, 1, 2].map(|n| bar(n, 101.5, 101.5, 101.5, 101.5, true));
    let m = Fake::new(bars.to_vec());
    let rule = |id| cross(Direction::Down, price(), line(id));
    let mut e = engine(alert(rule("up"), Check::BarClose, Repeat::Once), T0);
    let out = e.catch_up(&key(), &bars, T0 + 3 * P, T0 + 3 * P, &m);
    assert_eq!(out.firings[0].candle.t, T0 + 2 * P);
    assert_eq!(
        out.firings[0].body,
        "Price crossed below Trend line, now 101.5"
    );

    let mut e = engine(alert(rule("gone"), Check::BarClose, Repeat::Once), T0);
    let out = e.catch_up(&key(), &bars, T0 + 3 * P, T0 + 3 * P, &m);
    assert!(out.firings.is_empty() && out.blocked.is_empty());

    let still = alert(
        cross(Direction::Any, line("a"), level(1.0)),
        Check::Intrabar,
        Repeat::Once,
    );
    assert!(still.validate().is_err());
}

#[test]
fn moving_the_line_over_the_price_is_not_a_crossing() {
    let m = Fake::new(vec![]);
    for restarted in [false, true] {
        let mut e = engine(
            alert(
                cross(Direction::Up, price(), level(100.0)),
                Check::Intrabar,
                Repeat::Once,
            ),
            T0 + 1,
        );
        live(&mut e, &m, bar(0, 99.0, 99.0, 98.0, 99.0, false), 10);
        if restarted {
            assert!(e.restart("a", T0 + 11));
        }
        let out = live(&mut e, &m, bar(0, 99.0, 101.0, 98.0, 101.0, false), 12);
        assert_eq!(out.firings.is_empty(), restarted);
    }
    let mut e = engine(
        alert(
            cross(Direction::Up, price(), level(100.0)),
            Check::Intrabar,
            Repeat::Once,
        ),
        T0,
    );
    e.pause("a");
    assert!(!e.restart("a", T0 + 1), "a paused alert stays paused");
}

fn signal(id: &str) -> Condition {
    Condition::Compare {
        op: Op::Appears,
        left: Operand::Indicator(IndicatorRef {
            id: id.into(),
            params: [].into(),
            output: "high_up".into(),
            label: "Maker: High up".into(),
        }),
        right: level(0.0),
    }
}

#[test]
fn a_signal_fires_on_the_bars_that_have_it() {
    let bars = vec![
        bar(0, 100.0, 112.0, 99.0, 105.0, true),
        bar(1, 105.0, 112.0, 99.0, 111.0, true),
        bar(2, 111.0, 112.0, 99.0, 112.0, true),
        bar(3, 112.0, 112.0, 99.0, 100.0, true),
    ];
    let m = Fake::new(bars.clone());
    let run = |check| {
        let mut e = engine(alert(signal("plain"), check, Repeat::OncePerBar), T0);
        let mut seen = Vec::new();
        for b in &bars {
            let out = e.live(&key(), b, b.closes_at, b.closes_at, &m);
            seen.extend(out.firings.iter().map(|f| (f.candle.t - T0) / P));
        }
        seen
    };
    assert_eq!(run(Check::BarClose), [1, 2]);
    // The price was there within bars 0 and 3 as well.
    assert_eq!(run(Check::Intrabar), [0, 1, 2, 3]);
}

#[test]
fn a_signal_says_what_its_author_wrote() {
    let body = |id: &str, message: &str| {
        let b = bar(0, 100.0, 112.0, 99.0, 111.0, true);
        let mut a = alert(signal(id), Check::BarClose, Repeat::Once);
        a.message = message.into();
        let mut e = engine(a, T0);
        let out = e.live(&key(), &b, b.closes_at, b.closes_at, &Fake::new(vec![b]));
        out.firings[0].body.clone()
    };
    assert_eq!(body("plain", ""), "Maker: High up appeared, price 111");
    assert_eq!(body("talks", ""), "I saw 111");
    assert_eq!(body("writes", ""), "BTC-USD at 111, 2.5 2.5 {{plot_9}}");
    assert_eq!(body("writes", "Look at {{plot_0}}"), "Look at 1");
}

#[test]
fn a_signal_needs_an_indicator() {
    let mut a = alert(signal("plain"), Check::BarClose, Repeat::Once);
    assert!(a.validate().is_ok());
    let text = serde_json::to_string(&a.condition).unwrap();
    assert!(text.contains(r#""op":"appears""#), "{text}");
    a.condition = Condition::Compare {
        op: Op::Appears,
        left: price(),
        right: level(0.0),
    };
    assert!(a.validate().is_err());
    a.condition = Condition::Compare {
        op: Op::Appears,
        left: mean(),
        right: level(5.0),
    };
    assert!(a.validate().is_err());
}
