//! `str.*`

use crate::{
    base::{round_to, to_tick},
    names::Table,
    run::St,
    value::V,
};

/// Up to ten decimals, no trailing zeros, no exponent.
pub fn number(x: f64) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    let s = format!("{x:.10}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".into()
    } else {
        s.into()
    }
}

fn decimals(tick: f64) -> usize {
    let s = number(tick);
    s.split_once('.').map_or(0, |(_, d)| d.len())
}

pub fn price(x: f64, tick: f64) -> String {
    let places = decimals(tick);
    format!("{:.places$}", to_tick(x, tick))
}

/// 1.234K, 5.6M
fn volume(x: f64) -> String {
    let (by, unit) = match x.abs() {
        a if a >= 1e12 => (1e12, "T"),
        a if a >= 1e9 => (1e9, "B"),
        a if a >= 1e6 => (1e6, "M"),
        a if a >= 1e3 => (1e3, "K"),
        _ => (1.0, ""),
    };
    format!("{}{unit}", number(round_to(x / by, 3)))
}

/// Patterns such as `#.##`, `0.000`, `#,###.00`, `0.0%`, with anything around them.
fn pattern(x: f64, p: &str) -> String {
    let digit = |c: char| matches!(c, '#' | '0' | '.' | ',');
    let Some(from) = p.find(digit) else {
        return number(x);
    };
    let to = p[from..].find(|c| !digit(c)).map_or(p.len(), |n| from + n);
    let core = &p[from..to];
    let after = &p[to..];
    let x = if after.starts_with('%') { x * 100.0 } else { x };
    let (whole, part) = core.split_once('.').unwrap_or((core, ""));
    let (most, least) = (part.len(), part.chars().filter(|c| *c == '0').count());
    // Java's formatter sends halves to the even neighbour, and so does this.
    let mut s = format!("{:.most$}", x.abs());
    while s.len() > 1 && s.ends_with('0') && s.split_once('.').is_some_and(|(_, d)| d.len() > least)
    {
        s.pop();
    }
    let s = s.trim_end_matches('.').to_string();
    let (mut a, b) = s
        .split_once('.')
        .map_or((s.clone(), String::new()), |(a, b)| {
            (a.into(), format!(".{b}"))
        });
    // `#.##` writes 0.5 and `#.00` writes .50, as Java's formatter does.
    let zeros = whole.chars().filter(|c| *c == '0').count();
    let digits = zeros.max(usize::from(least == 0 && !whole.is_empty()));
    while a.len() < digits {
        a.insert(0, '0');
    }
    if a == "0" && digits == 0 && !b.is_empty() {
        a.clear();
    }
    if let Some(at) = whole.rfind(',') {
        let size = whole.len() - at - 1;
        let mut i = a.len();
        while size > 0 && i > size {
            i -= size;
            a.insert(i, ',');
        }
    }
    let zero = !s.contains(|c: char| ('1'..='9').contains(&c));
    let sign = if x < 0.0 && !zero { "-" } else { "" };
    format!("{sign}{}{a}{b}{after}", &p[..from])
}

/// As it appears in a text.
pub fn show(st: &St, v: &V) -> String {
    match v {
        V::Void | V::Na => "NaN".into(),
        V::Bool(b) => b.to_string(),
        V::Int(n) => n.to_string(),
        V::Num(x) => number(*x),
        V::Color(c) => crate::value::hex(*c),
        V::Text(s) => s.to_string(),
        V::Item(e, i) => {
            let item = st
                .prog
                .choices
                .get(*e as usize)
                .and_then(|c| c.items.get(*i as usize));
            item.map_or(String::new(), |(_, title)| title.to_string())
        }
        V::Tuple(items) => items
            .iter()
            .map(|v| show(st, v))
            .collect::<Vec<_>>()
            .join(", "),
        V::Ref(id) => match st.heap.get(*id) {
            crate::heap::Obj::List(items) => {
                format!(
                    "[{}]",
                    items
                        .iter()
                        .map(|v| show(st, v))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
            crate::heap::Obj::Grid(g) => {
                let row = |r: &[V]| {
                    format!(
                        "[{}]",
                        r.iter().map(|v| show(st, v)).collect::<Vec<_>>().join(", ")
                    )
                };
                g.cells
                    .chunks(g.columns.max(1))
                    .map(row)
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            _ => String::new(),
        },
    }
}

fn formatted(st: &St, v: &V, how: &str) -> String {
    let x = v.f();
    if !matches!(v, V::Int(_) | V::Num(_)) {
        return show(st, v);
    }
    match how {
        "" => show(st, v),
        "mintick" | "price" | "inherit" => price(x, st.env.tick),
        "percent" => format!("{:.2}%", x),
        "volume" => volume(x),
        p => pattern(x, p),
    }
}

/// `str.format("{0,number,#.##} of {1}", a, b)`
fn format(st: &St, a: &[V]) -> String {
    let mut out = String::new();
    let mut rest = a[0].str();
    while let Some(i) = rest.find(['{', '\'']) {
        out += &rest[..i];
        rest = &rest[i..];
        if rest.starts_with('\'') {
            // Quotes protect what is between them; two are one.
            let inner = &rest[1..];
            match inner.find('\'') {
                Some(0) => {
                    out.push('\'');
                    rest = &inner[1..];
                }
                Some(end) if inner[..end].contains(['{', '}']) => {
                    out += &inner[..end];
                    rest = &inner[end + 1..];
                }
                _ => {
                    out.push('\'');
                    rest = inner;
                }
            }
            continue;
        }
        let Some(end) = rest.find('}') else {
            break;
        };
        let mut parts = rest[1..end].splitn(3, ',').map(str::trim);
        rest = &rest[end + 1..];
        let v = parts
            .next()
            .and_then(|n| n.parse::<usize>().ok())
            .and_then(|n| a.get(n + 1));
        let Some(v) = v else {
            continue;
        };
        let (kind, how) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        out += &match (kind, how) {
            ("number", "integer") => number(v.f().round()),
            ("number", "percent") => format!("{}%", number((v.f() * 100.0).round())),
            ("number", "currency") => format!("${}", pattern(v.f(), "#,##0.00")),
            ("number", "") => pattern(v.f(), "#,##0.###"),
            ("number", p) => {
                if v.is_na() {
                    "NaN".into()
                } else {
                    pattern(v.f(), p)
                }
            }
            ("date" | "time", p) => {
                crate::time::show(st, v, if p.is_empty() { "yyyy-MM-dd HH:mm" } else { p })
            }
            // Without a format, numbers are grouped and cut to three decimals.
            _ if matches!(v, V::Num(_) | V::Int(_)) => pattern(v.f(), "#,##0.###"),
            _ => show(st, v),
        };
    }
    out + rest
}

fn cut(s: &str, from: i64, to: i64) -> String {
    let (from, to) = (from.max(0) as usize, to.max(0) as usize);
    s.chars().skip(from).take(to.saturating_sub(from)).collect()
}

/// Where a part begins, counted in characters.
fn place(s: &str, byte: usize) -> i64 {
    s[..byte].chars().count() as i64
}

fn or_na(v: &V, f: impl Fn(&str) -> V) -> V {
    if v.is_na() { V::Na } else { f(v.str()) }
}

/// Patterns up to simple classes, groups without repetition, and alternatives: enough for what
/// scripts do with symbol names.
fn matching(s: &str, pattern: &str) -> String {
    crate::regex::find(pattern, s).unwrap_or_default()
}

pub const TABLE: Table = &[
    ("str.tostring(value,format?):s", |st, _, a| {
        V::text(formatted(st, &a[0], a[1].str()))
    }),
    ("str.tonumber(string):f", |_, _, a| match &a[0] {
        V::Text(s) => s.trim().parse::<f64>().map_or(V::Na, V::num),
        v => V::num(v.f()),
    }),
    ("str.format(formatString:s,arg...):s", |st, _, a| {
        V::text(format(st, a))
    }),
    ("str.length(string):i", |_, _, a| {
        or_na(&a[0], |s| V::Int(s.chars().count() as i64))
    }),
    ("str.contains(source,str):b", |_, _, a| {
        V::Bool(a[0].str().contains(a[1].str()))
    }),
    ("str.startswith(source,str):b", |_, _, a| {
        V::Bool(a[0].str().starts_with(a[1].str()))
    }),
    ("str.endswith(source,str):b", |_, _, a| {
        V::Bool(a[0].str().ends_with(a[1].str()))
    }),
    ("str.pos(source,str):i", |_, _, a| {
        let s = a[0].str();
        s.find(a[1].str()).map(|i| place(s, i)).into()
    }),
    ("str.substring(source,begin_pos,end_pos?):s", |_, _, a| {
        or_na(&a[0], |s| {
            V::text(cut(s, a[1].i_or(0), a[2].i_or(i64::MAX)))
        })
    }),
    ("str.lower(source):s", |_, _, a| {
        or_na(&a[0], |s| V::text(s.to_lowercase()))
    }),
    ("str.upper(source):s", |_, _, a| {
        or_na(&a[0], |s| V::text(s.to_uppercase()))
    }),
    ("str.trim(source):s", |_, _, a| {
        or_na(&a[0], |s| V::text(s.trim()))
    }),
    ("str.repeat(source,repeat,separator?):s", |_, _, a| {
        or_na(&a[0], |s| {
            let n = a[1].i_or(0).clamp(0, 4096) as usize;
            V::text(vec![s; n].join(a[2].str()))
        })
    }),
    (
        "str.replace(source,target,replacement,occurrence?):s",
        |_, _, a| {
            or_na(&a[0], |s| {
                let (what, with) = (a[1].str(), a[2].str());
                let found = s.match_indices(what).nth(a[3].i_or(0).max(0) as usize);
                V::text(match found {
                    Some((i, _)) if !what.is_empty() => {
                        format!("{}{with}{}", &s[..i], &s[i + what.len()..])
                    }
                    _ => s.into(),
                })
            })
        },
    ),
    ("str.replace_all(source,target,replacement):s", |_, _, a| {
        or_na(&a[0], |s| {
            V::text(if a[1].str().is_empty() {
                s.into()
            } else {
                s.replace(a[1].str(), a[2].str())
            })
        })
    }),
    ("str.split(string,separator):[s]", |st, _, a| {
        let (s, by) = (a[0].str(), a[1].str());
        let parts = if by.is_empty() {
            s.chars().map(|c| V::text(c.to_string())).collect()
        } else {
            s.split(by).map(V::text).collect()
        };
        st.heap.list(parts)
    }),
    ("str.match(source,regex):s", |_, _, a| {
        or_na(&a[0], |s| V::text(matching(s, a[1].str())))
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_become_text() {
        for (x, p, want) in [
            (1234.567, "#.##", "1234.57"),
            (0.5, "#.##", "0.5"),
            (-0.05, "#.##", "-0.05"),
            (0.5, "#.00", ".50"),
            (0.5, "0.00", "0.50"),
            (12.0, "#.##", "12"),
            (1_234_567.891, "#,###.0", "1,234,567.9"),
            (0.1234, "#.#%", "12.3%"),
            (-1.25, "0.0", "-1.2"),
            (3.0, "000", "003"),
            (5.0, "$#", "$5"),
            (-0.001, "0.0", "0.0"),
        ] {
            assert_eq!(pattern(x, p), want, "{x} {p}");
        }
        assert_eq!(number(0.1 + 0.2), "0.3");
        assert_eq!(number(1e-12), "0");
        assert_eq!(price(1.23456, 0.0001), "1.2346");
        assert_eq!(volume(1_234_567.0), "1.235M");
    }
}
