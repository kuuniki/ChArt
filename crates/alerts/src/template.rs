use crate::{
    engine::Firing,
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

/// Placeholders in `message` that would be left as typed, for a warning in the editor.
pub fn unknown_placeholders(message: &str) -> Vec<String> {
    let mut unknown = Vec::new();
    expand(message, |name| {
        let known = PLACEHOLDERS.contains(&name);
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
                Direction::Up => "crossed up through",
                Direction::Down => "crossed down through",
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
    };
    format!("{} {verb} {}", operand(left), operand(right))
}

fn operand(operand: &Operand) -> String {
    match operand {
        Operand::Price { field } => match field {
            PriceField::Open => "Open",
            PriceField::High => "High",
            PriceField::Low => "Low",
            PriceField::Close => "Price",
            PriceField::Volume => "Volume",
        }
        .into(),
        Operand::Level { value } => format_number(*value),
        Operand::Indicator(r) => format!("{} {}", r.id, r.output),
    }
}

pub(crate) fn render(alert: &Alert, firing: &Firing) -> String {
    if alert.message.trim().is_empty() {
        return format!(
            "{}. Price {}.",
            describe(alert),
            format_number(firing.price)
        );
    }
    expand(&alert.message, |name| {
        let (exchange, ticker) = alert
            .series
            .symbol
            .split_once(':')
            .unwrap_or(("", &alert.series.symbol));
        Some(match name {
            "ticker" => ticker.into(),
            "exchange" => exchange.into(),
            "symbol" => alert.series.symbol.clone(),
            "interval" => alert.series.tf.clone(),
            "name" => alert.name.clone(),
            "condition" => describe(alert),
            "open" => format_number(firing.candle.o),
            "high" => format_number(firing.candle.h),
            "low" => format_number(firing.candle.l),
            "close" => format_number(firing.candle.c),
            "volume" => format_number(firing.candle.v),
            "price" => format_number(firing.price),
            "value" | "plot_0" => format_number(firing.left),
            "level" => format_number(firing.right),
            "time" => iso_utc(firing.candle.t),
            "timenow" => iso_utc(firing.fired_at),
            _ => return None,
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
        assert_eq!(format_number(f64::NAN), "n/a");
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
    }
}
