//! Scripts that check themselves: each stops with an error when something is not as it should be.

use std::fs;

use crate::common::{read_bars, stream};
use serde_json::Map;
use wickit_indicators::Bar;
use wickit_script::{Libraries, Origin, Script, Symbol, compile};

fn bars() -> Vec<Bar> {
    read_bars(include_str!("../../../indicators/tests/bars.csv"))
}

fn scripts() -> Vec<(String, Script)> {
    let (mut all, mut wrong) = (Vec::new(), Vec::new());
    let mut libraries = Libraries::new();
    libraries.insert(
        "tester/tools/2".into(),
        include_str!("../libraries/tools.pine").into(),
    );
    for f in fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scripts")).unwrap() {
        let path = f.unwrap().path();
        let source = fs::read_to_string(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        match compile(&source, &Origin::default(), &libraries) {
            Ok(script) => all.push((name, script)),
            Err(e) => wrong.push(format!("{name}: {e}")),
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    all
}

#[test]
fn scripts_find_no_fault() {
    let mut wrong = Vec::new();
    for (name, script) in scripts() {
        let mut it = script.instance(&Map::new(), Symbol::default()).unwrap();
        it.compute(&bars());
        wrong.extend(it.error().map(|e| format!("{name}: {e}")));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn live_prices_lead_to_the_same_as_all_bars_at_once() {
    let bars = bars();
    for (name, script) in scripts() {
        let make = || script.instance(&Map::new(), Symbol::default()).unwrap();
        if let Err(e) = stream(&bars, 80, 3600, make) {
            panic!("{name}: {e}");
        }
    }
}

/// Ten pieces bought at 100 and sold at 110, then ten sold short at 108 with the price now at 100.
#[test]
fn a_strategy_tells_what_came_of_it() {
    let code = "//@version=5
strategy('Two trades', initial_capital = 1000, default_qty_value = 10)
if bar_index == 1
    strategy.entry('Up', strategy.long)
if bar_index == 3
    strategy.close('Up')
if bar_index == 5
    strategy.entry('Down', strategy.short)
plot(close)
";
    let script = compile(code, &Origin::default(), &Libraries::new()).unwrap();
    let mut it = script.instance(&Map::new(), Symbol::default()).unwrap();
    let bars: Vec<Bar> = [
        [100.0, 101.0, 99.0, 100.0],
        [100.0, 101.0, 99.0, 100.0],
        [100.0, 112.0, 100.0, 110.0],
        [110.0, 112.0, 108.0, 110.0],
        [110.0, 110.0, 108.0, 108.0],
        [108.0, 108.0, 108.0, 108.0],
        [108.0, 118.0, 104.0, 106.0],
        [106.0, 107.0, 98.0, 100.0],
    ]
    .iter()
    .zip(0..)
    .map(|([o, h, l, c], i)| Bar {
        t: i * 3600,
        o: *o,
        h: *h,
        l: *l,
        c: *c,
        v: 1.0,
    })
    .collect();
    it.compute(&bars);
    let r = it.results().unwrap();
    assert_eq!(it.score(), Some((0.1, 1)));
    assert_eq!(
        (r.capital, r.net, r.gains, r.losses),
        (1000.0, 100.0, 100.0, 0.0)
    );
    assert_eq!((r.won, r.lost, r.bars, r.from), (1, 0, 8, 0));
    // The second trade was at 1140 when the price was at 104, and at 1000 when it was at 118.
    assert_eq!(r.drawdown, 140.0);
    assert!((r.drawdown_part - 140.0 / 1140.0).abs() < 1e-12);
    let first = &r.trades[0];
    assert_eq!((first.long, first.entry, first.exit), (true, 100.0, 110.0));
    assert_eq!((first.start, first.end), (2 * 3600, 4 * 3600));
    assert_eq!((first.profit, first.part), (100.0, 0.1));
    let open = &r.open[0];
    assert_eq!((open.long, open.name.as_str()), (false, "Down"));
    assert_eq!((open.entry, open.exit, open.profit), (108.0, 100.0, 80.0));
    assert_eq!((open.start, open.end), (6 * 3600, 7 * 3600));

    let plain = "//@version=5\nindicator('Plain')\nplot(close)\n";
    let script = compile(plain, &Origin::default(), &Libraries::new()).unwrap();
    let mut it = script.instance(&Map::new(), Symbol::default()).unwrap();
    it.compute(&bars);
    assert_eq!((it.score(), it.results()), (None, None));
}

/// A script comes from strangers. Whatever it looks like, it must not bring the server down.
#[test]
fn endless_code_is_refused() {
    let chain = |n: usize| format!("plot(close{})", " + 1".repeat(n));
    let calls = |functions: usize, more: usize| {
        let mut code = "f0(x) => x + 1\n".to_owned();
        for i in 1..functions {
            let sum = " + 1".repeat(more);
            code += &format!("f{i}(x) => f{}(x){sum}\n", i - 1);
            // Called on its own first, so that it is already written when the next one needs it.
            code += &format!("a{i} = f{i}(close)\n");
        }
        code + &format!("plot(f{}(close))", functions - 1)
    };
    let nested = |open: &str, close: &str, n: usize| {
        format!("plot({}close{})", open.repeat(n), close.repeat(n))
    };
    let try_all = move || {
        for (name, code, runs) in [
            ("a long sum", chain(500), true),
            ("a longer sum", chain(700), false),
            ("an endless sum", chain(100_000), false),
            (
                "a long history",
                format!("plot(close{})", "[1]".repeat(100_000)),
                false,
            ),
            ("brackets", nested("(", ")", 100_000), false),
            ("signs", nested("-", "", 100_000), false),
            ("calls in calls", nested("math.abs(", ")", 100_000), false),
            (
                "types",
                format!(
                    "var {}float{} x = na\nplot(close)",
                    "array<".repeat(100_000),
                    ">".repeat(100_000)
                ),
                false,
            ),
            (
                "lists of lists",
                format!("var float{} x = na\nplot(close)", "[]".repeat(100_000)),
                false,
            ),
            ("functions", calls(50, 1), true),
            ("tall functions", calls(50, 100), false),
            ("many tall functions", calls(300, 40), false),
        ] {
            let code = format!("//@version=5\nindicator('Endless')\n{code}\n");
            let script = compile(&code, &Origin::default(), &Libraries::new());
            assert_eq!(script.is_ok(), runs, "{name}: {:?}", script.err());
            if let Ok(script) = script {
                let mut it = script.instance(&Map::new(), Symbol::default()).unwrap();
                it.compute(&bars()[..3]);
                assert_eq!(it.error(), None, "{name}");
            }
        }
    };
    // As much as the server gives.
    let thread = std::thread::Builder::new().stack_size(32 << 20);
    thread.spawn(try_all).unwrap().join().unwrap();
}
