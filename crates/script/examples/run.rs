//! Runs script files over a list of bars and says how it went.
//!
//! `run <bars.csv> <seconds> [--libs folder] [--last n] [--dump] <files…>`
//! `--live n`: also sends the last n bars one by one, with prices in between, and compares with
//! a run over all of them.
//! Libraries are files named `Author~Name~Version.pine`.

#[path = "../tests/main/common.rs"]
mod common;

use std::{error::Error, fs, time::Instant};

use common::{read_bars, stream};

use wickit_indicators::Plot;
use wickit_script::{Libraries, Origin, Symbol, compile};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1).peekable();
    let bars = fs::read_to_string(args.next().ok_or("bars?")?)?;
    let tf_secs: i64 = args.next().ok_or("seconds?")?.parse()?;
    let mut libraries = Libraries::new();
    let (mut last, mut dump, mut live) = (0, false, 0);
    while let Some(a) = args.next_if(|a| a.starts_with("--")) {
        match &*a {
            "--libs" => {
                for f in fs::read_dir(args.next().ok_or("folder?")?)? {
                    let path = f?.path();
                    let name = path
                        .file_stem()
                        .ok_or("name?")?
                        .to_string_lossy()
                        .replace('~', "/");
                    libraries.insert(name, fs::read_to_string(&path)?);
                }
            }
            "--last" => last = args.next().ok_or("how many?")?.parse()?,
            "--live" => live = args.next().ok_or("how many?")?.parse()?,
            "--dump" => dump = true,
            _ => return Err(a.into()),
        }
    }
    let bars = read_bars(&bars);
    let now = bars.last().map_or(0, |b| b.t + tf_secs / 2);
    let one = |file: &str| -> Result<bool, Box<dyn Error>> {
        let source = fs::read_to_string(file)?;
        let name = file.rsplit('/').next().unwrap_or(file);
        let started = Instant::now();
        let script = match compile(&source, &Origin::default(), &libraries) {
            Ok(s) => s,
            Err(e) => {
                println!("✗ {name}: {e}");
                return Ok(false);
            }
        };
        let mut good = true;
        let read = started.elapsed();
        let symbol = Symbol {
            tf_secs,
            tick: 0.01,
            ..Symbol::default()
        };
        let none = serde_json::Map::new();
        if live > 0
            && let Err(e) = stream(&bars, live, tf_secs, || {
                script.instance(&none, symbol.clone()).unwrap()
            })
        {
            good = false;
            println!("✗ {name}: live is not the same: {e}");
        }
        let mut it = script.instance(&none, symbol)?;
        it.set_now(now);
        let started = Instant::now();
        let columns = it.compute(&bars);
        let ran = started.elapsed();
        let meta = script.meta();
        let shapes = it.shapes();
        println!(
            "{} {name}: {} | {} settings, {} outputs, {} shapes | read {read:.1?}, ran {ran:.1?}",
            if it.error().is_some() { "!" } else { "✓" },
            meta.short,
            meta.params.len(),
            meta.outputs.len(),
            shapes.len()
        );
        if let Some(e) = it.error() {
            good = false;
            println!("    error: {e}");
        }
        for n in it.notes() {
            println!("    note: {n}");
        }
        if last > 0 {
            for (o, c) in meta.outputs.iter().zip(&columns) {
                if matches!(o.plot, Plot::Tint | Plot::Shape) && !dump {
                    continue;
                }
                let known = c.iter().filter(|x| !x.is_nan()).count();
                let tail: Vec<String> = c[c.len() - last..]
                    .iter()
                    .map(|x| format!("{x:.4}"))
                    .collect();
                println!(
                    "    {:<8} {:<28} {:?} {known} known: {}",
                    o.id,
                    o.name,
                    o.plot,
                    tail.join(" ")
                );
            }
            for l in it.looks() {
                println!("    look {} {} = {}", l.output, l.what, l.value);
            }
            for s in shapes.iter().take(if dump { 50 } else { 3 }) {
                println!("    {}", serde_json::to_string(s)?);
            }
        }
        Ok(good)
    };
    let mut bad = 0;
    for file in args {
        // A fault in one script must not keep the others from running.
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| one(&file))) {
            Ok(good) => bad += usize::from(!good?),
            Err(_) => {
                bad += 1;
                println!("✗ {file}: stopped by a fault in the engine");
            }
        }
    }
    if bad > 0 {
        println!("{bad} did not run");
    }
    Ok(())
}
