use crate::{
    engine::{Firing, Words},
    model::{Alert, Condition, Direction, Op, Operand, PriceField},
    time::iso_utc,
};

/// Names usable as `{{name}}` in a message. The first eleven match TradingView's.
pub const PLACEHOLDERS: [&str; 17] = [
    "ticker",
    "interval",
    "open",
    "high",
    "low",
    "close",
    "volume",
    "time",
    "timenow",
    "exchange",
    "plot_0",
    "symbol",
    "name",
    "price",
    "value",
    "level",
    "condition",
];

/// Plain decimal, at most 8 places (more for tiny prices), no trailing zeros.
pub fn format_number(x: f64) -> String {
    if !x.is_finite() {
        return "n/a".into();
    }
    let places = if x != 0.0 && x.abs() < 0.0001 { 12 } else { 8 };
    let text = format!("{x:.places$}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.into()
    }
}

/// Decimal places that write a price step exactly: 0.01 is 2, 0.25 is 2, 5 is 0.
fn digits(tick: Option<f64>) -> Option<usize> {
    let tick = tick.filter(|t| t.is_finite() && *t > 0.0)?;
    (0..=10).find(|d| {
        let scaled = tick * 10_f64.powi(*d as i32);
        (scaled - scaled.round()).abs() < 1e-6 * scaled.max(1.0) && scaled.round() >= 1.0
    })
}

/// A number for a placeholder: no more places than the symbol's prices have, but at least `least`.
/// A price between two steps comes from averaging bid and ask.
fn plain(x: f64, tick: Option<f64>, least: usize) -> String {
    match digits(tick) {
        Some(d) if x.is_finite() => {
            let places = d.max(least);
            format_number(format!("{x:.places$}").parse().unwrap_or(x))
        }
        _ => format_number(x),
    }
}

/// A price as the chart writes it, with a comma between thousands, for sentences.
fn grouped(x: f64, tick: Option<f64>) -> String {
    let text = match digits(tick) {
        Some(places) if x.is_finite() => format!("{x:.places$}"),
        _ => format_number(x),
    };
    let whole = text.find('.').unwrap_or(text.len());
    let first = usize::from(text.starts_with('-'));
    if !text[first..whole].bytes().all(|b| b.is_ascii_digit()) {
        return text;
    }
    let mut out = String::with_capacity(text.len() + 4);
    for (i, c) in text.char_indices() {
        if i > first && i < whole && (whole - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The symbol as people write it.
pub(crate) fn ticker(alert: &Alert) -> &str {
    let symbol = alert.series.symbol.as_str();
    if alert.ticker.is_empty() {
        symbol.split_once(':').map_or(symbol, |(_, t)| t)
    } else {
        &alert.ticker
    }
}

/// Which line `plot_3` or `plot("Name")` asks for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Plot<'a> {
    At(usize),
    Named(&'a str),
}

fn plot(name: &str) -> Option<Plot<'_>> {
    let rest = name.strip_prefix("plot")?;
    if let Some(n) = rest.strip_prefix('_') {
        return n.parse().ok().map(Plot::At);
    }
    let quoted = rest.trim().strip_prefix('(')?.strip_suffix(')')?.trim();
    let within = |q| quoted.strip_prefix(q)?.strip_suffix(q);
    within('"').or_else(|| within('\'')).map(Plot::Named)
}

/// Placeholders in `message` that would be left as typed, for a warning in the editor.
pub fn unknown_placeholders(message: &str) -> Vec<String> {
    let mut unknown = Vec::new();
    expand(message, |name| {
        let known = PLACEHOLDERS.contains(&name) || plot(name).is_some();
        if !known {
            unknown.push(name.to_owned());
        }
        known.then(String::new)
    });
    unknown
}

pub(crate) fn describe(alert: &Alert) -> String {
    let (verb, left, right) = match &alert.condition {
        Condition::Cross {
            direction,
            left,
            right,
        } => {
            let verb = match direction {
                Direction::Any => "crossed",
                Direction::Up => "crossed above",
                Direction::Down => "crossed below",
            };
            (verb, left, right)
        }
        Condition::Compare {
            op: Op::Above,
            left,
            right,
        } => ("is above", left, right),
        Condition::Compare {
            op: Op::Below,
            left,
            right,
        } => ("is below", left, right),
        Condition::Compare {
            op: Op::Appears,
            left,
            ..
        } => return format!("{} appeared", operand(left, alert.tick)),
    };
    format!(
        "{} {verb} {}",
        operand(left, alert.tick),
        operand(right, alert.tick)
    )
}

fn operand(operand: &Operand, tick: Option<f64>) -> String {
    let named = |label: &str, other: &str| {
        let label = label.trim();
        if label.is_empty() { other } else { label }.to_owned()
    };
    match operand {
        Operand::Price { field } => match field {
            PriceField::Open => "Open",
            PriceField::High => "High",
            PriceField::Low => "Low",
            PriceField::Close => "Price",
            PriceField::Volume => "Volume",
        }
        .into(),
        Operand::Level { value } => grouped(*value, tick),
        Operand::Indicator(r) => named(&r.label, &r.id),
        Operand::Drawing(d) => named(&d.label, "your line"),
    }
}

pub(crate) fn render(alert: &Alert, firing: &Firing, words: &Words) -> String {
    let own = alert.message.trim();
    if own.is_empty() && !words.said.is_empty() {
        return words.said.clone();
    }
    let template = if own.is_empty() {
        words.message.trim()
    } else {
        own
    };
    if template.is_empty() {
        let (left, right) = alert.condition.operands();
        let close = Operand::Price {
            field: PriceField::Close,
        };
        // "Price crossed above 50,000, now 50,012" or "RSI 14 crossed above 70, price 50,012".
        let word = if [left, right].contains(&&close) {
            "now"
        } else {
            "price"
        };
        return format!(
            "{}, {word} {}",
            describe(alert),
            grouped(firing.price, alert.tick)
        );
    }
    let price = |x| plain(x, alert.tick, 0);
    let (left, right) = alert.condition.operands();
    // An RSI needs its own places, however coarse the prices are.
    let value = |x, of: &Operand| match of {
        Operand::Indicator(_) => plain(x, alert.tick, 2),
        Operand::Price {
            field: PriceField::Volume,
        } => format_number(x),
        _ => price(x),
    };
    let line = |name: &str| match plot(name)? {
        Plot::At(0) if words.plots.is_empty() => Some(value(firing.left, left)),
        Plot::At(n) => words.plots.get(n).map(|(_, x)| plain(*x, alert.tick, 2)),
        Plot::Named(n) => {
            let found = words.plots.iter().find(|(name, _)| name == n);
            found.map(|(_, x)| plain(*x, alert.tick, 2))
        }
    };
    expand(template, |name| {
        let exchange = alert.series.symbol.split_once(':').map_or("", |(e, _)| e);
        Some(match name {
            "ticker" => ticker(alert).into(),
            "exchange" => exchange.into(),
            "symbol" => alert.series.symbol.clone(),
            "interval" => alert.series.tf.clone(),
            "name" => alert.name.clone(),
            "condition" => describe(alert),
            "open" => price(firing.candle.o),
            "high" => price(firing.candle.h),
            "low" => price(firing.candle.l),
            "close" => price(firing.candle.c),
            "volume" => format_number(firing.candle.v),
            "price" => price(firing.price),
            "value" => value(firing.left, left),
            "level" => value(firing.right, right),
            "time" => iso_utc(firing.candle.t),
            "timenow" => iso_utc(firing.fired_at),
            _ => return line(name),
        })
    })
}

/// Single pass, so text that a placeholder brings in is never expanded again.
fn expand(template: &str, mut value: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        let Some(len) = rest[start + 2..].find("}}") else {
            break;
        };
        let end = start + 2 + len + 2;
        out.push_str(&rest[..start]);
        match value(rest[start + 2..end - 2].trim()) {
            Some(text) => out.push_str(&text),
            None => out.push_str(&rest[start..end]),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_plain() {
        assert_eq!(format_number(64_250.0), "64250");
        assert_eq!(format_number(0.1 + 0.2), "0.3");
        assert_eq!(format_number(0.000_012_34), "0.00001234");
        assert_eq!(format_number(-0.0), "0");
        assert_eq!(grouped(3_358.736_25, Some(0.001)), "3,358.736");
        assert_eq!(grouped(-1_250_000.0, Some(0.25)), "-1,250,000.00");
        assert_eq!(grouped(1_250_000.5, None), "1,250,000.5");
        assert_eq!(grouped(0.000_012_34, Some(1e-8)), "0.00001234");
        assert_eq!(plain(1.221_835, Some(0.00001), 0), "1.22184");
        assert_eq!(plain(70.123_456, Some(5.0), 2), "70.12");
        assert_eq!(plain(60_000.0, Some(0.01), 0), "60000");
        assert_eq!(format_number(f64::NAN), "n/a");
        assert_eq!(
            [999.0, 1000.0, -1_234_567.891, 0.5, f64::NAN].map(|x| grouped(x, None)),
            ["999", "1,000", "-1,234,567.891", "0.5", "n/a"]
        );
    }

    #[test]
    fn expansion_is_single_pass_and_keeps_unknown_names() {
        let out = expand("{{a}} {{ b }} {{c}} {{", |n| match n {
            "a" => Some("{{b}}".into()),
            "b" => Some("2".into()),
            _ => None,
        });
        assert_eq!(out, "{{b}} 2 {{c}} {{");
        assert_eq!(unknown_placeholders("{{close}} {{nope}}"), ["nope"]);
        assert_eq!(unknown_placeholders("{{plot_3}} {{plot('RSI')}}").len(), 0);
        assert_eq!(
            plot("plot(\"Up or down\")"),
            Some(Plot::Named("Up or down"))
        );
        assert_eq!([plot("plot_"), plot("plot(x)"), plot("plots")], [None; 3]);
    }
}
