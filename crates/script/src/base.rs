//! Casting, `math.*`, `color.*`, and what a script can ask about the bar and the symbol.

use wickit_indicators::Market;

use crate::{
    names::Table,
    run::St,
    text,
    value::{V, transparency, with_transparency},
};

fn one(a: &[V], f: impl Fn(f64) -> f64) -> V {
    let made = f(a[0].f());
    if made.is_finite() {
        V::Num(made)
    } else {
        V::Na
    }
}

fn whole(x: f64) -> V {
    if x.is_finite() {
        V::Int(x as i64)
    } else {
        V::Na
    }
}

/// The best of all arguments; nothing when one of them is missing.
fn pick(a: &[V], better: impl Fn(f64, f64) -> bool) -> V {
    let mut best = &a[0];
    for v in a {
        if !v.given() {
            continue;
        }
        if v.is_na() {
            return V::Na;
        }
        if better(v.f(), best.f()) {
            best = v;
        }
    }
    // A whole number among fractions counts as one of them.
    if matches!(best, V::Int(_)) && a.iter().any(|v| matches!(v, V::Num(_))) {
        return V::Num(best.f());
    }
    best.clone()
}

/// Halves go up, also below zero, as in Java.
pub fn round(x: f64) -> f64 {
    (x + 0.5).floor()
}

pub fn round_to(x: f64, places: i64) -> f64 {
    let scale = libm::pow(10.0, places.clamp(0, 16) as f64);
    round(x * scale) / scale
}

pub fn to_tick(x: f64, tick: f64) -> f64 {
    if !x.is_finite() || tick <= 0.0 {
        return x;
    }
    // Dividing by the inverse keeps 0.1 a clean 0.1.
    let per = (1.0 / tick).round();
    if (per * tick - 1.0).abs() < 1e-9 {
        round(x * per) / per
    } else {
        round(x / tick) * tick
    }
}

fn rgb(r: f64, g: f64, b: f64, t: f64) -> V {
    if [r, g, b].iter().any(|x| x.is_nan()) {
        return V::Na;
    }
    let byte = |x: f64| round(x.clamp(0.0, 255.0)) as u32;
    V::Color(with_transparency(
        byte(r) << 24 | byte(g) << 16 | byte(b) << 8,
        if t.is_nan() { 0.0 } else { t },
    ))
}

const fn color(v: &V) -> Option<u32> {
    match v {
        V::Color(c) => Some(*c),
        _ => None,
    }
}

fn part(a: &[V], shift: u32) -> V {
    color(&a[0]).map_or(V::Na, |c| V::Num(f64::from(c >> shift & 0xff)))
}

fn gradient(_: &mut St, _: u32, a: &[V]) -> V {
    let (x, low, high) = (a[0].f(), a[1].f(), a[2].f());
    let (Some(from), Some(to)) = (color(&a[3]), color(&a[4])) else {
        return V::Na;
    };
    if x.is_nan() || low.is_nan() || high.is_nan() {
        return V::Na;
    }
    let place = if high == low {
        1.0
    } else {
        ((x - low) / (high - low)).clamp(0.0, 1.0)
    };
    let mut made = 0;
    for shift in [24, 16, 8, 0] {
        let (a, b) = (
            f64::from(from >> shift & 0xff),
            f64::from(to >> shift & 0xff),
        );
        made |= (round(a + (b - a) * place) as u32) << shift;
    }
    V::Color(made)
}

/// The same numbers on every run, unlike on TradingView, or an alert could not be checked.
fn random(st: &mut St, site: u32, a: &[V]) -> V {
    let (low, high) = (a[0].f_or(0.0), a[1].f_or(1.0));
    let mut x = st.bar().t as u64 ^ (a[2].i_or(0) as u64) << 32 ^ u64::from(site) << 48 | 1;
    for _ in 0..4 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
    }
    V::Num(low + (high - low) * ((x >> 11) as f64 / (1u64 << 53) as f64))
}

pub const KEEPS: Table = &[("math.random(min?,max?,seed?):f", random)];

pub const TABLE: Table = &[
    ("na(x):b", |_, _, a| V::Bool(a[0].is_na())),
    ("nz(source,replacement?):=0", |_, _, a| {
        if !a[0].is_na() {
            return a[0].clone();
        }
        if a[1].given() {
            a[1].clone()
        } else {
            V::Int(0)
        }
    }),
    ("iff(condition,result1|then,result2|_else):+", |_, _, a| {
        a[if a[0].yes() { 1 } else { 2 }].clone()
    }),
    ("int(x):i", |_, _, a| a[0].i().into()),
    ("float(x):f", |_, _, a| a[0].f().into()),
    ("bool(x):b", |_, _, a| V::Bool(a[0].yes())),
    ("string(x):s", |_, _, a| a[0].clone()),
    ("color(x):c", |_, _, a| a[0].clone()),
    ("color(color,transp):c", |_, _, a| {
        color(&a[0]).map_or(V::Na, |c| V::Color(with_transparency(c, a[1].f_or(0.0))))
    }),
    ("math.abs(number):=0", |_, _, a| match a[0] {
        V::Int(n) => V::Int(n.wrapping_abs()),
        _ => one(a, f64::abs),
    }),
    ("math.sign(number):f", |_, _, a| {
        one(a, |x| {
            if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                x
            }
        })
    }),
    ("math.floor(number):i", |_, _, a| whole(a[0].f().floor())),
    ("math.ceil(number):i", |_, _, a| whole(a[0].f().ceil())),
    ("math.round(number):i", |_, _, a| whole(round(a[0].f()))),
    ("math.round(number,precision):f", |_, _, a| {
        // An unknown precision means none.
        if a[1].is_na() {
            whole(round(a[0].f()))
        } else {
            V::num(round_to(a[0].f(), a[1].i_or(0)))
        }
    }),
    ("math.round_to_mintick(number):f", |st, _, a| {
        V::num(to_tick(a[0].f(), st.env.tick))
    }),
    ("math.max(number...):+", |_, _, a| pick(a, |x, y| x > y)),
    ("math.min(number...):+", |_, _, a| pick(a, |x, y| x < y)),
    ("math.avg(number...):f", |_, _, a| {
        let given = a.iter().filter(|v| v.given());
        V::num(given.clone().map(V::f).sum::<f64>() / given.count() as f64)
    }),
    ("math.pow(base,exponent):f", |_, _, a| {
        let made = libm::pow(a[0].f(), a[1].f());
        if made.is_finite() {
            V::Num(made)
        } else {
            V::Na
        }
    }),
    ("math.sqrt(number):f", |_, _, a| one(a, f64::sqrt)),
    ("math.exp(number):f", |_, _, a| one(a, libm::exp)),
    ("math.log(number):f", |_, _, a| one(a, libm::log)),
    ("math.log10(number):f", |_, _, a| one(a, libm::log10)),
    ("math.sin(angle):f", |_, _, a| one(a, libm::sin)),
    ("math.cos(angle):f", |_, _, a| one(a, libm::cos)),
    ("math.tan(angle):f", |_, _, a| one(a, libm::tan)),
    ("math.asin(angle):f", |_, _, a| one(a, libm::asin)),
    ("math.acos(angle):f", |_, _, a| one(a, libm::acos)),
    ("math.atan(angle):f", |_, _, a| one(a, libm::atan)),
    ("math.todegrees(radians):f", |_, _, a| {
        one(a, f64::to_degrees)
    }),
    ("math.toradians(degrees):f", |_, _, a| {
        one(a, f64::to_radians)
    }),
    ("color.new(color,transp):c", |_, _, a| {
        color(&a[0]).map_or(V::Na, |c| V::Color(with_transparency(c, a[1].f_or(0.0))))
    }),
    ("color.rgb(red,green,blue,transp?):c", |_, _, a| {
        rgb(a[0].f(), a[1].f(), a[2].f(), a[3].f())
    }),
    ("color.r(color):f", |_, _, a| part(a, 24)),
    ("color.g(color):f", |_, _, a| part(a, 16)),
    ("color.b(color):f", |_, _, a| part(a, 8)),
    ("color.t(color):f", |_, _, a| {
        color(&a[0]).map_or(V::Na, |c| V::Num(transparency(c)))
    }),
    (
        "color.from_gradient(value,bottom_value,top_value,bottom_color,top_color):c",
        gradient,
    ),
    // `transp=` of versions up to 4: only for colors that are solid.
    ("color.__fade(color,transp):c", |_, _, a| {
        match color(&a[0]) {
            Some(c) if c & 0xff == 0xff => V::Color(with_transparency(c, a[1].f_or(0.0))),
            Some(c) => V::Color(c),
            None => V::Na,
        }
    }),
    ("barstate.isfirst():b", |st, _, _| V::Bool(st.at() == 0)),
    ("barstate.islast():b", |st, _, _| V::Bool(st.is_last())),
    ("barstate.ishistory():b", |st, _, _| V::Bool(!st.open)),
    ("barstate.isrealtime():b", |st, _, _| V::Bool(st.open)),
    ("barstate.isnew():b", |st, _, _| {
        V::Bool(!st.open || st.fresh)
    }),
    ("barstate.isconfirmed():b", |st, _, _| V::Bool(!st.open)),
    ("barstate.islastconfirmedhistory():b", |st, _, _| {
        V::Bool(!st.open && st.at() + 1 >= st.last)
    }),
    ("syminfo.ticker():s", |st, _, _| V::text(&*st.env.ticker)),
    ("syminfo.tickerid():s", |st, _, _| V::text(tickerid(st))),
    ("syminfo.main_tickerid():s", |st, _, _| {
        V::text(tickerid(st))
    }),
    ("syminfo.root():s", |st, _, _| V::text(&*st.env.ticker)),
    ("syminfo.prefix():s", |st, _, _| V::text(&*st.env.exchange)),
    ("syminfo.prefix(symbol):s", |_, _, a| {
        V::text(a[0].str().split_once(':').map_or("", |(p, _)| p))
    }),
    ("syminfo.ticker(symbol):s", |_, _, a| {
        V::text(a[0].str().rsplit_once(':').map_or(a[0].str(), |(_, t)| t))
    }),
    ("syminfo.description():s", |st, _, _| V::text(&*st.env.name)),
    ("syminfo.type():s", |st, _, _| V::text(&*st.env.kind)),
    ("syminfo.currency():s", |st, _, _| {
        V::text(&*st.env.currency)
    }),
    ("syminfo.basecurrency():s", |st, _, _| {
        V::text(&*st.env.base)
    }),
    ("syminfo.mintick():f", |st, _, _| V::Num(st.env.tick)),
    ("syminfo.minmove():i", |st, _, _| {
        V::Int((st.env.tick * pricescale(st.env.tick)).round() as i64)
    }),
    ("syminfo.pricescale():i", |st, _, _| {
        V::Int(pricescale(st.env.tick) as i64)
    }),
    ("syminfo.pointvalue():f", |_, _, _| V::Num(1.0)),
    ("syminfo.mincontract():f", |_, _, _| V::Num(0.000_001)),
    ("syminfo.timezone():s", |st, _, _| {
        V::text(st.env.clock.zone())
    }),
    ("syminfo.session():s", |_, _, _| V::text("regular")),
    ("syminfo.volumetype():s", |st, _, _| {
        V::text(if st.env.clock.market == Market::Forex {
            "tick"
        } else {
            "base"
        })
    }),
    ("syminfo.country():s", |st, _, _| {
        V::text(if st.env.clock.market == Market::UsStocks {
            "US"
        } else {
            ""
        })
    }),
    ("syminfo.sector():s", |_, _, _| V::text("")),
    ("syminfo.industry():s", |_, _, _| V::text("")),
    ("syminfo.current_contract():s", |_, _, _| V::Na),
    ("syminfo.expiration_date():i", |_, _, _| V::Na),
    ("syminfo.employees():i", |_, _, _| V::Na),
    ("syminfo.shareholders():i", |_, _, _| V::Na),
    ("syminfo.shares_outstanding_float():f", |_, _, _| V::Na),
    ("syminfo.shares_outstanding_total():f", |_, _, _| V::Na),
    ("syminfo.target_price_average():f", |_, _, _| V::Na),
    ("syminfo.target_price_high():f", |_, _, _| V::Na),
    ("syminfo.target_price_low():f", |_, _, _| V::Na),
    ("syminfo.target_price_median():f", |_, _, _| V::Na),
    ("syminfo.recommendations_total():i", |_, _, _| V::Na),
    // The page of a chart: its colors, and all bars count as visible.
    ("chart.bg_color():c", |_, _, _| V::Color(0x0E_11_16_FF)),
    ("chart.fg_color():c", |_, _, _| V::Color(0xE6_E9_EF_FF)),
    ("chart.is_standard():b", |_, _, _| V::Bool(true)),
    ("chart.is_heikinashi():b", |_, _, _| V::Bool(false)),
    ("chart.is_kagi():b", |_, _, _| V::Bool(false)),
    ("chart.is_linebreak():b", |_, _, _| V::Bool(false)),
    ("chart.is_pnf():b", |_, _, _| V::Bool(false)),
    ("chart.is_range():b", |_, _, _| V::Bool(false)),
    ("chart.is_renko():b", |_, _, _| V::Bool(false)),
    ("chart.left_visible_bar_time():i", |st, _, _| {
        let back = st.at().min(st.last.saturating_sub(LEFT));
        let first = st.bars[if st.last > LEFT { back } else { 0 }].t;
        V::Int(st.env.clock.opens(first) * 1000)
    }),
    ("chart.right_visible_bar_time():i", |st, _, _| {
        let ahead = st.last.saturating_sub(st.at()).min(100_000) as i64;
        V::Int((st.env.clock.opens(st.bar().t) + ahead * st.env.clock.span.secs()) * 1000)
    }),
    (
        "ticker.new(prefix,ticker,session?,adjustment?,backadjustment?,settlement_as_close?):s",
        |_, _, a| {
            let (p, t) = (a[0].str(), a[1].str());
            V::text(if p.is_empty() {
                t.to_string()
            } else {
                format!("{p}:{t}")
            })
        },
    ),
    (
        "ticker.modify(tickerid,session?,adjustment?,backadjustment?,settlement_as_close?):s",
        |_, _, a| a[0].clone(),
    ),
    ("ticker.inherit(from_tickerid,symbol):s", |_, _, a| {
        a[1].clone()
    }),
    ("ticker.standard(symbol?):s", |st, _, a| {
        if a[0].given() {
            V::text(a[0].str().trim_start_matches(SMOOTH))
        } else {
            V::text(tickerid(st))
        }
    }),
    ("ticker.heikinashi(symbol):s", |_, _, a| {
        V::text(format!("{SMOOTH}{}", a[0].str()))
    }),
    (
        "ticker.renko(symbol,style?,param?,request_wicks?,source?):s",
        |_, _, _| V::text("renko="),
    ),
    ("ticker.linebreak(symbol,number_of_lines?):s", |_, _, _| {
        V::text("linebreak=")
    }),
    ("ticker.kagi(symbol,param?,style?):s", |_, _, _| {
        V::text("kagi=")
    }),
    (
        "ticker.pointfigure(symbol,source?,style?,param?,reversal?):s",
        |_, _, _| V::text("pointfigure="),
    ),
    ("alert(message,freq?):v", |st, _, a| {
        if st.open && a.get(1).is_some_and(|f| f.str() == "once_per_bar_close") {
            return V::Na;
        }
        if !st.inner && st.said.len() < 20 {
            let said = text::show(st, &a[0]);
            st.said.push(said);
        }
        if let (Some(column), false) = (st.prog.alert_column, st.inner) {
            st.out[column as usize] = 1.0;
        }
        V::Na
    }),
    ("log.info(message...):v", |_, _, _| V::Na),
    ("log.warning(message...):v", |_, _, _| V::Na),
    ("log.error(message...):v", |_, _, _| V::Na),
    ("runtime.error(message):v", |st, _, a| {
        // On longer bars only what `request.security` asks for counts.
        if st.inner {
            return V::Na;
        }
        st.fail(a[0].str().to_string())
    }),
    ("max_bars_back(var,num):v", |_, _, _| V::Na),
];

/// Marks a symbol whose bars are to be smoothed into Heikin Ashi.
pub const SMOOTH: &str = "ha=";

/// Scripts that ask what is visible get the last few hundred bars.
const LEFT: usize = 300;

fn pricescale(tick: f64) -> f64 {
    let mut scale = 1.0;
    while (tick * scale).fract() > 1e-9 && 1.0 - (tick * scale).fract() > 1e-9 && scale < 1e9 {
        scale *= 10.0;
    }
    scale
}

pub fn tickerid(st: &St) -> String {
    let e = &st.env;
    if e.exchange.is_empty() {
        e.ticker.clone()
    } else {
        format!("{}:{}", e.exchange, e.ticker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_is_that_of_the_language() {
        assert_eq!(
            (round(2.5), round(-2.5), round_to(1.005, 1)),
            (3.0, -2.0, 1.0)
        );
        assert_eq!(to_tick(0.123, 0.01), 0.12);
        assert_eq!(to_tick(100.13, 0.25), 100.25);
        assert_eq!(
            (pricescale(0.01), pricescale(0.25), pricescale(1.0)),
            (100.0, 100.0, 1.0)
        );
    }
}
