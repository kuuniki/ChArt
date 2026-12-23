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
