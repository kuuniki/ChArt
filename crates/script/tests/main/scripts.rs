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
