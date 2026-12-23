//! Every name the language brings along: functions with their parameters, constants, and the names
//! that older versions used for them.
//!
//! A signature reads `name(param:hint,param?,param...):result`. `?` marks what may be left out, `...`
//! takes any number. Types: `f` float, `i` int, `b` bool, `s` text, `c` color, `v` nothing, `*` anything,
//! `[f]` a list, `{f}` a matrix, a drawing by its name. `=0` is the type of the first argument, `e0`
//! what the first argument holds, `m0` a list of the keys of a map.

use std::{collections::HashMap, sync::OnceLock};

use crate::{base, draw, list, program::Native, ta, text, time, value::V};

pub type Table = &'static [(&'static str, Native)];

#[derive(Debug, Clone)]
pub struct P {
    /// Older versions may have had another one: `direction|long`.
    pub name: &'static str,
    pub hint: Option<&'static str>,
    pub optional: bool,
    pub many: bool,
}

impl P {
    pub fn is(&self, name: &str) -> bool {
        self.name.split('|').any(|n| n == name)
    }
}

pub struct Sig {
    pub params: Vec<P>,
    pub result: &'static str,
    pub native: Native,
    /// Remembers things from bar to bar.
    pub keeps: bool,
    /// Gives the same for the same arguments, always.
    pub pure: bool,
    /// Depends on nothing but its arguments and the market of the chart.
    pub steady: bool,
}

type All = HashMap<&'static str, Vec<Sig>>;

fn all() -> &'static All {
    static ALL: OnceLock<All> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut all = All::new();
        for (table, keeps) in [
            (ta::TABLE, true),
            (base::KEEPS, true),
            (base::TABLE, false),
            (text::TABLE, false),
            (list::TABLE, false),
            (draw::TABLE_OF_NAMES, false),
            (time::TABLE, false),
            (crate::broker::TABLE, false),
        ] {
            for (text, native) in table {
                let (name, sig) = read(text, *native, keeps);
                all.entry(name).or_default().push(sig);
            }
        }
        all
    })
}

fn read(text: &'static str, native: Native, keeps: bool) -> (&'static str, Sig) {
    let (name, rest) = text.split_once('(').expect("a signature has brackets");
    let (params, result) = rest.rsplit_once("):").expect("a signature has a result");
    let params: Vec<P> = params
        .split(',')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (p, hint) = p.split_once(':').map_or((p, None), |(p, h)| (p, Some(h)));
            let many = p.ends_with("...");
            let p = p.trim_end_matches("...");
            P {
                optional: p.ends_with('?') || many,
                name: p.trim_end_matches('?'),
                hint,
                many,
            }
        })
        .collect();
    let space = name.split_once('.').map_or("", |(s, _)| s);
    let sig = Sig {
        result,
        native,
        keeps,
        pure: !keeps
            && (matches!(space, "math" | "color")
                || name == "timestamp" && params.first().is_some_and(|p| p.name == "dateString")
                || name == "color"
                || matches!(
                    name,
                    "na" | "nz" | "int" | "float" | "bool" | "string" | "str.tostring"
                ))
            && !matches!(name, "math.random" | "math.round_to_mintick"),
        steady: name == "timestamp",
        params,
    };
    (name, sig)
}

pub fn sigs(name: &str) -> &'static [Sig] {
    all().get(name).map_or(&[], Vec::as_slice)
}

/// For methods that are only looked up while running: the function and its number of parameters.
pub fn native(name: &str, argc: usize) -> Option<(Native, usize)> {
    let fits = |s: &&Sig| argc <= s.params.len() && s.params.iter().skip(argc).all(|p| p.optional);
    sigs(name)
        .iter()
        .find(fits)
        .map(|s| (s.native, s.params.len()))
}

/// Whether anything is called `space.…`.
pub fn is_space(space: &str) -> bool {
    const MORE: &[&str] = &[
        "plot",
        "hline",
        "shape",
        "location",
        "size",
        "position",
        "extend",
        "xloc",
        "yloc",
        "format",
        "display",
        "barmerge",
        "scale",
        "currency",
        "dayofweek",
        "order",
        "font",
        "session",
        "adjustment",
        "backadjustment",
        "settlement_as_close",
        "earnings",
        "dividends",
        "splits",
        "strategy",
        "alert",
        "input",
        "request",
        "text",
        "barstate",
        "syminfo",
        "chart",
        "timeframe",
        "ticker",
        "log",
        "runtime",
        "math",
        "ta",
        "str",
        "array",
        "map",
        "matrix",
        "color",
        "line",
        "label",
        "box",
        "table",
        "linefill",
        "polyline",
    ];
    MORE.contains(&space)
}

/// A name that stands for a fixed value, with the type of that value.
pub fn constant(path: &str, version: u8) -> Option<(V, &'static str)> {
    if let Some(c) = path.strip_prefix("color.") {
        return color(c, version).map(|c| (V::Color(c), "c"));
    }
    // As some versions wrote it.
    let path = match path {
        "label.style_labelup" => "label.style_label_up",
        "label.style_labeldown" => "label.style_label_down",
        "label.style_labelleft" => "label.style_label_left",
        "label.style_labelright" => "label.style_label_right",
        "label.style_labelcenter" => "label.style_label_center",
        path => path,
    };
    let number = |x: f64| Some((V::Num(x), "f"));
    match path {
        "math.pi" => return number(std::f64::consts::PI),
        "math.e" => return number(std::f64::consts::E),
        "math.phi" => return number(1.618_033_988_749_895),
        "math.rphi" => return number(0.618_033_988_749_894_8),
        _ => {}
    }
    let (space, last) = path.rsplit_once('.')?;
    let whole = |list: &[&str], from: i64| {
        let i = list.iter().position(|x| *x == last)?;
        Some((V::Int(i as i64 + from), "i"))
    };
    match space {
        "dayofweek" => {
            return whole(
                &[
                    "sunday",
                    "monday",
                    "tuesday",
                    "wednesday",
                    "thursday",
                    "friday",
                    "saturday",
                ],
                1,
            );
        }
        "display" => {
            let bits = match last {
                "none" => 0,
                "pane" => 1,
                "data_window" => 2,
                "price_scale" => 4,
                "status_line" => 8,
                "pine_screener" => 16,
                "all" => 31,
                _ => return None,
            };
            return Some((V::Int(bits), "i"));
        }
        _ => {}
    }
    let known: &[&str] = match space {
        "plot" => &[
            "style_line",
            "style_linebr",
            "style_stepline",
            "style_steplinebr",
            "style_stepline_diamond",
            "style_histogram",
            "style_cross",
            "style_area",
            "style_areabr",
            "style_columns",
            "style_circles",
            "linestyle_solid",
            "linestyle_dashed",
            "linestyle_dotted",
        ],
        "hline" => &["style_solid", "style_dashed", "style_dotted"],
        "line" => &[
            "style_solid",
            "style_dashed",
            "style_dotted",
            "style_arrow_left",
            "style_arrow_right",
            "style_arrow_both",
        ],
        "label" => &[
            "style_none",
            "style_xcross",
            "style_cross",
            "style_triangleup",
            "style_triangledown",
            "style_flag",
            "style_circle",
            "style_arrowup",
            "style_arrowdown",
            "style_label_up",
            "style_label_down",
            "style_label_left",
            "style_label_right",
            "style_label_lower_left",
            "style_label_lower_right",
            "style_label_upper_left",
            "style_label_upper_right",
            "style_label_center",
            "style_square",
            "style_diamond",
            "style_text_outline",
        ],
        "shape" => &[
            "xcross",
            "cross",
            "circle",
            "triangleup",
            "triangledown",
            "flag",
            "arrowup",
            "arrowdown",
            "square",
            "diamond",
            "labelup",
            "labeldown",
        ],
        "location" => &["abovebar", "belowbar", "top", "bottom", "absolute"],
        "size" => &["auto", "tiny", "small", "normal", "large", "huge"],
        "position" => &[
            "top_left",
            "top_center",
            "top_right",
            "middle_left",
            "middle_center",
            "middle_right",
            "bottom_left",
            "bottom_center",
            "bottom_right",
        ],
        "extend" => &["none", "left", "right", "both"],
        "xloc" => &["bar_index", "bar_time"],
        "yloc" => &["price", "abovebar", "belowbar"],
        "format" => &["price", "volume", "percent", "inherit", "mintick"],
        "text" => &[
            "align_left",
            "align_center",
            "align_right",
            "align_top",
            "align_bottom",
            "wrap_auto",
            "wrap_none",
            "format_none",
            "format_bold",
            "format_italic",
        ],
        "font" => &["family_default", "family_monospace"],
        "barmerge" => &["gaps_on", "gaps_off", "lookahead_on", "lookahead_off"],
        "scale" => &["right", "left", "none"],
        "order" => &["ascending", "descending"],
        "session" => &["regular", "extended"],
        "adjustment" => &["none", "splits", "dividends"],
        "backadjustment" | "settlement_as_close" => &["on", "off", "inherit"],
        // The kinds of settings in versions up to 4, wherever they are written.
        "input" if version <= 4 => return Some((V::text(last), "s")),
        "dividends" => &["gross", "net"],
        "splits" => &["numerator", "denominator"],
        "earnings" => &["actual", "estimate", "standardized"],
        "alert" => &["freq_all", "freq_once_per_bar", "freq_once_per_bar_close"],
        "strategy" => &["long", "short", "fixed", "cash", "percent_of_equity"],
        "strategy.oca" => &["cancel", "reduce", "none"],
        "strategy.commission" => &["percent", "cash_per_contract", "cash_per_order"],
        "strategy.direction" => &["all", "long", "short"],
        "currency" => return Some((V::text(last), "s")),
        _ => return None,
    };
    if !known.contains(&last) {
        return None;
    }
    let bare = [
        "linestyle_",
        "style_",
        "align_",
        "wrap_",
        "family_",
        "freq_",
    ]
    .iter()
    .find_map(|p| last.strip_prefix(p))
    .unwrap_or(last);
    Some((V::text(bare), "s"))
}

/// Versions up to 3 had the pure colors of the web, 4 and 5 softer ones, and 6 changed three.
fn color(name: &str, version: u8) -> Option<u32> {
    let i = [
        "aqua", "black", "blue", "fuchsia", "gray", "green", "lime", "maroon", "navy", "olive",
        "orange", "purple", "red", "silver", "teal", "white", "yellow",
    ]
    .iter()
    .position(|c| *c == name)?;
    const WEB: [u32; 17] = [
        0x00_FF_FF, 0x00_00_00, 0x00_00_FF, 0xFF_00_FF, 0x80_80_80, 0x00_80_00, 0x00_FF_00,
        0x80_00_00, 0x00_00_80, 0x80_80_00, 0xFF_7F_00, 0x80_00_80, 0xFF_00_00, 0xC0_C0_C0,
        0x00_80_80, 0xFF_FF_FF, 0xFF_FF_00,
    ];
    const SOFT: [u32; 17] = [
        0x00_BC_D4, 0x36_3A_45, 0x29_62_FF, 0xE0_40_FB, 0x78_7B_86, 0x4C_AF_50, 0x00_E6_76,
        0x88_0E_4F, 0x31_1B_92, 0x80_80_00, 0xFF_98_00, 0x9C_27_B0, 0xFF_52_52, 0xB2_B5_BE,
        0x00_89_7B, 0xFF_FF_FF, 0xFF_EB_3B,
    ];
    let rgb = match (version, name) {
        (..=3, _) => WEB[i],
        (6.., "red") => 0xF2_36_45,
        (6.., "teal") => 0x08_99_81,
        (6.., "yellow") => 0xFD_D8_35,
        _ => SOFT[i],
    };
    Some(rgb << 8 | 0xff)
}

/// What a name of an older version is called now.
pub fn renamed(name: &str, version: u8) -> Option<&'static str> {
    if version >= 5 {
        return None;
    }
    const TA: &[&str] = &[
        "ta.accdist",
        "ta.alma",
        "ta.atr",
        "ta.barssince",
        "ta.bb",
        "ta.bbw",
        "ta.cci",
        "ta.change",
        "ta.cmo",
        "ta.cog",
        "ta.correlation",
        "ta.cross",
        "ta.crossover",
        "ta.crossunder",
        "ta.cum",
        "ta.dev",
        "ta.dmi",
        "ta.ema",
        "ta.falling",
        "ta.highest",
        "ta.highestbars",
        "ta.hma",
        "ta.iii",
        "ta.kc",
        "ta.kcw",
        "ta.linreg",
        "ta.lowest",
        "ta.lowestbars",
        "ta.macd",
        "ta.median",
        "ta.mfi",
        "ta.mode",
        "ta.mom",
        "ta.nvi",
        "ta.obv",
        "ta.percentile_linear_interpolation",
        "ta.percentile_nearest_rank",
        "ta.percentrank",
        "ta.pivothigh",
        "ta.pivotlow",
        "ta.pvi",
        "ta.pvt",
        "ta.range",
        "ta.rising",
        "ta.rma",
        "ta.roc",
        "ta.rsi",
        "ta.sar",
        "ta.sma",
        "ta.stdev",
        "ta.stoch",
        "ta.supertrend",
        "ta.swma",
        "ta.tr",
        "ta.tsi",
        "ta.valuewhen",
        "ta.variance",
        "ta.vwap",
        "ta.vwma",
        "ta.wad",
        "ta.wma",
        "ta.wpr",
        "ta.wvad",
        "math.abs",
        "math.acos",
        "math.asin",
        "math.atan",
        "math.avg",
        "math.ceil",
        "math.cos",
        "math.exp",
        "math.floor",
        "math.log",
        "math.log10",
        "math.max",
        "math.min",
        "math.pow",
        "math.random",
        "math.round",
        "math.round_to_mintick",
        "math.sign",
        "math.sin",
        "math.sqrt",
        "math.sum",
        "math.tan",
        "math.todegrees",
        "math.toradians",
        "str.tostring",
        "str.tonumber",
        "request.security",
        "request.quandl",
        "request.financial",
        "request.dividends",
        "request.earnings",
        "request.splits",
        "ticker.heikinashi",
        "ticker.renko",
        "ticker.linebreak",
        "ticker.kagi",
        "ticker.pointfigure",
    ];
    if let Some(new) = TA
        .iter()
        .find(|n| n.split_once('.').is_some_and(|(_, last)| last == name))
    {
        return Some(new);
    }
    Some(match name {
        "study" => "indicator",
        "tickerid" if version <= 4 => "ticker.new",
        _ => return None,
    })
}

/// Bare names of versions 1 to 3 that are neither functions nor prices.
pub fn old_variable(name: &str, version: u8) -> Option<String> {
    if version > 3 {
        return match name {
            "tr" | "accdist" | "iii" | "nvi" | "obv" | "pvi" | "pvt" | "vwap" | "wad" | "wvad"
                if version == 4 =>
            {
                Some(format!("ta.{name}"))
            }
            _ => None,
        };
    }
    if color(name, version).is_some() {
        return Some(format!("color.{name}"));
    }
    Some(match name {
        "n" => "bar_index".into(),
        "tickerid" => "syminfo.tickerid".into(),
        "ticker" => "syminfo.ticker".into(),
        "period" => "timeframe.period".into(),
        "interval" => "timeframe.multiplier".into(),
        "isintraday" | "isdaily" | "isweekly" | "ismonthly" | "isdwm" | "isminutes"
        | "isseconds" => format!("timeframe.{name}"),
        "line" | "stepline" | "histogram" | "cross" | "area" | "columns" | "circles" | "linebr"
        | "areabr" => {
            format!("plot.style_{name}")
        }
        "solid" | "dotted" | "dashed" => format!("hline.style_{name}"),
        "gaps_on" | "gaps_off" | "lookahead_on" | "lookahead_off" => format!("barmerge.{name}"),
        "sunday" | "monday" | "tuesday" | "wednesday" | "thursday" | "friday" | "saturday" => {
            format!("dayofweek.{name}")
        }
        "tr" | "accdist" | "iii" | "nvi" | "obv" | "pvi" | "pvt" | "vwap" | "wad" | "wvad" => {
            format!("ta.{name}")
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_signature_reads() {
        assert!(all().len() > 300, "{}", all().len());
        for (name, sigs) in all() {
            for s in sigs {
                assert!(!s.result.is_empty(), "{name}");
                assert!(s.params.iter().all(|p| !p.name.is_empty()), "{name}");
                // What may be left out comes last, or counting arguments would not work.
                let first = s
                    .params
                    .iter()
                    .position(|p| p.optional)
                    .unwrap_or(s.params.len());
                assert!(s.params[first..].iter().all(|p| p.optional), "{name}");
            }
        }
    }

    #[test]
    fn old_names_lead_somewhere() {
        for name in [
            "sma",
            "crossover",
            "abs",
            "tostring",
            "security",
            "heikinashi",
            "sum",
        ] {
            assert!(renamed(name, 4).is_some(), "{name}");
            assert!(renamed(name, 5).is_none(), "{name}");
        }
        assert_eq!(old_variable("n", 2).as_deref(), Some("bar_index"));
        assert_eq!(
            constant("color.red", 3).map(|c| c.0.packed()),
            Some(f64::from(0xFF00_00FF_u32))
        );
        assert_eq!(
            constant("color.red", 6).map(|c| c.0.packed()),
            Some(f64::from(0xF236_45FF_u32))
        );
        assert_eq!(constant("plot.style_nonsense", 5).map(|c| c.1), None);
    }
}
