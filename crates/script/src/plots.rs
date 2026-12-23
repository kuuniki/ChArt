//! What a script shows and asks: `indicator()`, `input.*()`, and everything that plots. Each plot
//! becomes an output of the indicator, with helpers beside it for colors that change bar by bar.

use wickit_indicators::{
    Coloring, Dash, Fill, Kind, Mark, Output, Pane, Param as Setting, Place, Plot, Sign, Source,
    rgba,
};

use crate::{
    broker::{FeeBy, Rules, SizeBy},
    compile::{Compiler, Level, Res, Val},
    intern,
    parse::{Arg, Ex, Expr, Name},
    program::{Input, Node, Paint},
    types::Ty,
    value::{V, hex},
};

const DISPLAY_PANE: i64 = 1;
const PLAIN_BLUE: &str = "#2962ff";

/// TradingView lets a script draw up to this many of each.
const MOST_DRAWN: i64 = 500;

impl Compiler {
    /// Calls that describe the script or show something. Nothing when it is another function.
    pub(crate) fn page(
        &mut self,
        path: &str,
        args: &[Arg],
        name: Option<&Name>,
    ) -> Res<Option<Val>> {
        Ok(Some(match path {
            "indicator" | "strategy" => self.describe_script(path == "strategy", args)?,
            "library" => Val::nothing(),
            "input" => self.input("", args, name)?,
            _ if path.starts_with("input.") => self.input(&path[6..], args, name)?,
            "plot" => self.plot(args, name)?,
            "plotshape" | "plotchar" => self.sign(path == "plotchar", args, name)?,
            "plotarrow" => self.arrows(args, name)?,
            "hline" => self.level(args, name)?,
            "fill" => self.fill(args)?,
            "bgcolor" | "barcolor" => self.ground(path == "barcolor", args)?,
            "plotcandle" | "plotbar" => self.candles(path == "plotbar", args)?,
            "alertcondition" => self.condition(args)?,
            _ => return Ok(None),
        }))
    }

    fn old(&self) -> bool {
        self.version() <= 4
    }

    /// A value that has to be known before the script runs, such as a title.
    fn known_early(&mut self, e: Option<&Expr>) -> Res<Option<V>> {
        let Some(e) = e else { return Ok(None) };
        let v = self.expr(e)?;
        Ok(self.settled(&v).filter(|v| !v.is_na()))
    }

    fn words(&mut self, e: Option<&Expr>) -> Res<Option<String>> {
        Ok(self.known_early(e)?.map(|v| v.str().to_string()))
    }

    fn describe_script(&mut self, strategy: bool, args: &[Arg]) -> Res<Val> {
        let params: &[&str] = if strategy {
            &[
                "title",
                "shorttitle",
                "overlay",
                "format",
                "precision",
                "scale",
                "pyramiding",
                "calc_on_order_fills",
                "calc_on_every_tick",
                "max_bars_back",
                "backtest_fill_limits_assumption",
                "default_qty_type",
                "default_qty_value",
                "initial_capital",
                "currency",
                "slippage",
                "commission_type",
                "commission_value",
                "process_orders_on_close",
                "close_entries_rule",
                "margin_long",
                "margin_short",
                "explicit_plot_zorder",
                "max_lines_count",
                "max_labels_count",
                "max_boxes_count",
                "calc_bars_count",
                "risk_free_rate",
                "use_bar_magnifier",
                "fill_orders_on_standard_ohlc",
                "max_polylines_count",
                "dynamic_requests",
                "behind_chart",
                "linktoseries",
            ]
        } else {
            &[
                "title",
                "shorttitle",
                "overlay",
                "format",
                "precision",
                "scale",
                "max_bars_back",
                "timeframe|resolution",
                "timeframe_gaps|resolution_gaps",
                "explicit_plot_zorder",
                "max_lines_count",
                "max_labels_count",
                "max_boxes_count",
                "calc_bars_count",
                "max_polylines_count",
                "dynamic_requests",
                "behind_chart",
                "linktoseries",
            ]
        };
        let path = if strategy { "strategy" } else { "indicator" };
        let found = self.arrange(path, params, args);
        let get = |name: &str| {
            let i = params
                .iter()
                .position(|p| p.split('|').any(|p| p == name))?;
            found[i]
        };
        self.title = self.words(get("title"))?;
        self.short = self.words(get("shorttitle"))?;
        let overlay = self.known_early(get("overlay"))?.is_some_and(|v| v.yes());
        self.pane = if overlay {
            Pane::Overlay
        } else {
            Pane::Separate
        };
        self.format = self.words(get("format"))?.unwrap_or_default();
        for (name, slot) in [
            ("max_lines_count", 0),
            ("max_labels_count", 1),
            ("max_boxes_count", 2),
            ("max_polylines_count", 3),
        ] {
            let Some(n) = self.known_early(get(name))?.and_then(|v| v.i()) else {
                continue;
            };
            let n = n.clamp(1, MOST_DRAWN) as usize;
            let l = &mut self.limits;
            *[&mut l.lines, &mut l.labels, &mut l.boxes, &mut l.polylines][slot] = n;
        }
        if let Some(tf) = self.words(get("timeframe"))?
            && !tf.is_empty()
        {
            self.note(
                "This script was made for one timeframe of its own. Here it follows the chart.",
            );
        }
        if strategy {
            let mut number = |name: &str, other: f64| {
                let found = self.known_early(get(name))?;
                Ok(found.map_or(other, |v| v.f_or(other)))
            };
            let capital = number("initial_capital", 1_000_000.0)?;
            let size = number("default_qty_value", f64::NAN)?;
            let pyramiding = number("pyramiding", 0.0)?.max(0.0) as usize;
            let fee = number("commission_value", 0.0)?;
            let slippage = number("slippage", 0.0)?;
            let on_close = number("process_orders_on_close", 0.0)? != 0.0;
            let size_by = match self.words(get("default_qty_type"))?.as_deref() {
                Some("cash") => SizeBy::Cash,
                Some("percent_of_equity") => SizeBy::Percent,
                _ => SizeBy::Units,
            };
            let fee_by = match self.words(get("commission_type"))?.as_deref() {
                Some("cash_per_contract") => FeeBy::Unit,
                Some("cash_per_order") => FeeBy::Order,
                _ => FeeBy::Percent,
            };
            let first = self.outputs.len() as u32;
            for (id, name, color, sign, place) in [
                ("buy", "Buy", "#2fd08c", Sign::Up, Place::Below),
                ("sell", "Sell", "#ff5c7a", Sign::Down, Place::Above),
                (
                    "close_buy",
                    "Close buy",
                    "#8a93a6",
                    Sign::Down,
                    Place::Above,
                ),
                (
                    "close_sell",
                    "Close sell",
                    "#8a93a6",
                    Sign::Up,
                    Place::Below,
                ),
            ] {
                self.output(Output::signal(id, name, color, sign, place));
            }
            self.strategy = Some(Rules {
                capital,
                size_by,
                size: if size.is_nan() { 1.0 } else { size },
                pyramiding,
                fee_by,
                fee,
                slippage,
                on_close,
                columns: [first, first + 1, first + 2, first + 3],
            });
        }
        Ok(Val::nothing())
    }

    // Settings.

    fn input(&mut self, kind: &str, args: &[Arg], name: Option<&Name>) -> Res<Val> {
        let version = self.version();
        let params: &[&str] = match kind {
            "" if version <= 4 => &[
                "defval", "title", "type", "minval", "maxval", "confirm", "step", "options",
                "tooltip", "inline", "group",
            ],
            "" => &[
                "defval", "title", "tooltip", "inline", "group", "display", "active",
            ],
            "int" | "float" => &[
                "defval", "title", "minval", "maxval", "step", "tooltip", "inline", "group",
                "confirm", "display", "options", "active",
            ],
            "string" | "timeframe" | "session" | "enum" => &[
                "defval", "title", "options", "tooltip", "inline", "group", "confirm", "display",
                "active",
            ],
            _ => &[
                "defval", "title", "tooltip", "inline", "group", "confirm", "display", "active",
            ],
        };
        let found = self.arrange("input", params, args);
        let get = |name: &str| {
            params
                .iter()
                .position(|p| *p == name)
                .and_then(|i| found[i])
        };
        let Some(first) = get("defval") else {
            return self.fail("A setting needs a default value");
        };
        let mut kind = match (kind, get("type")) {
            ("", Some(e)) => old_kind(e),
            _ => kind,
        };
        let default = self.expr(first)?;
        // The third argument of input.int() may be the options.
        let options =
            get("options").or_else(|| get("minval").filter(|e| matches!(e.kind, Ex::Tuple(_))));
        let source = matches!(default.node, Node::Price(_) | Node::Picked(_));
        if kind.is_empty() {
            kind = match default.ty {
                Ty::Bool => "bool",
                Ty::Int => "int",
                Ty::Float if !source && default.level == Level::Const => "float",
                Ty::Float => "source",
                Ty::Color => "color",
                Ty::Enum(_) => "enum",
                _ => "string",
            };
        }
        let title = self.words(get("title"))?.filter(|t| !t.trim().is_empty());
        let title = title
            .or_else(|| name.map(|n| spoken(n)))
            .unwrap_or_else(|| "Setting".into());
        let tip = self.words(get("tooltip"))?.unwrap_or_default();
        let group = self.words(get("group"))?.unwrap_or_default();
        let id = intern(&format!("in_{}", self.inputs.len()));

        let (kind, value, choices, ty) = self.setting(
            kind,
            first,
            default,
            options,
            [get("minval"), get("maxval"), get("step")],
        )?;
        let i = self.inputs.len() as u32;
        self.inputs.push(Input {
            default: value,
            options: choices,
        });
        self.params.push(Setting {
            group: intern(group.trim()),
            tip: intern(&tip),
            ..Setting::new(id, intern(title.trim()), kind)
        });
        Ok(if ty == Ty::Void {
            Val::series(Node::Picked(i), Ty::Float)
        } else {
            Val {
                node: Node::Input(i),
                ty,
                level: Level::Input,
            }
        })
    }

    /// How a setting is shown, its default, what its choices stand for, and the type of the value.
    /// `Void` stands for a price that is picked.
    #[allow(clippy::type_complexity)]
    fn setting(
        &mut self,
        kind: &str,
        first: &Expr,
        default: Val,
        options: Option<&Expr>,
        range: [Option<&Expr>; 3],
    ) -> Res<(Kind, V, Vec<(&'static str, V)>, Ty)> {
        if kind == "source" {
            let name = match &first.kind {
                Ex::Name(n) => n.to_string(),
                _ => String::new(),
            };
            let v = |name: &str| V::text(name);
            return Ok(match Source::parse(&name) {
                Some(s) => (Kind::Source { default: s }, v(&name), Vec::new(), Ty::Void),
                None if name == "volume" => {
                    const ALL: &[&str] = &[
                        "volume", "close", "open", "high", "low", "hl2", "hlc3", "ohlc4", "hlcc4",
                    ];
                    let kind = Kind::Choice {
                        default: "volume",
                        options: ALL,
                    };
                    (
                        kind,
                        v("volume"),
                        ALL.iter().map(|n| (*n, v(n))).collect(),
                        Ty::Void,
                    )
                }
                None => {
                    self.note("A setting of this script picks another indicator as its source. Here it can only be a price.");
                    (
                        Kind::Source {
                            default: Source::Close,
                        },
                        v("close"),
                        Vec::new(),
                        Ty::Void,
                    )
                }
            });
        }
        let value = match self.settled(&default) {
            Some(v) => v,
            // Such as `timeframe.period`: an empty text stands for that of the chart.
            None if default.ty == Ty::Str => V::text(""),
            None => return self.fail("The default of a setting must be a fixed value"),
        };
        let mut all = Vec::new();
        if let Some(e) = options {
            let Ex::Tuple(items) = &e.kind else {
                return self.fail("The options of a setting belong in brackets");
            };
            for x in items {
                let x = self.expr(x)?;
                all.extend(self.settled(&x));
            }
        } else if let (Ty::Enum(id), V::Item(..)) = (&default.ty, &value) {
            all = (0..self.choices_of(*id).len())
                .map(|i| V::Item(*id, i as u16))
                .collect();
        }
        let ty = match kind {
            "int" | "time" => Ty::Int,
            "float" | "price" => Ty::Float,
            "bool" => Ty::Bool,
            "color" => Ty::Color,
            "enum" => default.ty.clone(),
            _ => Ty::Str,
        };
        if !all.is_empty() {
            let choices: Vec<(&'static str, V)> = all
                .iter()
                .map(|v| (intern(&self.shown(v)), v.clone()))
                .collect();
            let chosen = all
                .iter()
                .position(|v| crate::value::equal(v, &value))
                .unwrap_or(0);
            let names: Vec<&'static str> = choices.iter().map(|c| c.0).collect();
            let kind = Kind::Choice {
                default: names[chosen],
                options: names.leak(),
            };
            return Ok((kind, all[chosen].clone(), choices, ty));
        }
        let [min, max, step] = {
            let mut found = [f64::NAN; 3];
            for (x, e) in found.iter_mut().zip(range) {
                *x = self.known_early(e)?.map_or(f64::NAN, |v| v.f());
            }
            found
        };
        // Some defaults are outside of their own range.
        let min = if min > value.f() { value.f() } else { min };
        let max = if max < value.f() { value.f() } else { max };
        const FAR: f64 = 1e12;
        let or = |x: f64, other: f64| if x.is_nan() { other } else { x };
        let kind = match kind {
            "int" => Kind::Int {
                default: value.i_or(0),
                min: or(min, -FAR) as i64,
                max: or(max, FAR) as i64,
            },
            "float" | "price" => {
                let x = value.f_or(0.0);
                Kind::Float {
                    default: x,
                    min: or(min, -FAR),
                    max: or(max, FAR),
                    step: or(step, finest(x)).abs().max(1e-9),
                }
            }
            "bool" => Kind::Bool {
                default: value.yes(),
            },
            "color" => Kind::Color {
                default: intern(&color_name(&value)),
            },
            "time" => Kind::Time {
                default: value.i_or(0),
            },
            "timeframe" | "resolution" => Kind::Span {
                default: intern(value.str()),
            },
            "text_area" => Kind::Text {
                default: intern(value.str()),
                long: true,
            },
            _ => Kind::Text {
                default: intern(value.str()),
                long: false,
            },
        };
        let value = match kind {
            Kind::Float { default, .. } => V::Num(default),
            Kind::Int { default, .. } => V::Int(default),
            Kind::Color { default } => rgba(default).map_or(V::Na, V::Color),
            _ => value,
        };
        Ok((kind, value, Vec::new(), ty))
    }

    fn shown(&self, v: &V) -> String {
        match v {
            V::Item(e, i) => self.choices_of(*e)[*i as usize].1.to_string(),
            V::Text(s) => s.to_string(),
            V::Int(n) => n.to_string(),
            V::Num(x) => crate::text::number(*x),
            V::Bool(b) => b.to_string(),
            V::Color(c) => hex(*c),
            _ => "None".into(),
        }
    }

    // Outputs.

    pub(crate) fn output(&mut self, o: Output) -> u32 {
        self.outputs.push(o);
        self.offsets.push(0);
        self.outputs.len() as u32 - 1
    }

    /// A column that only helps another one.
    fn helper(&mut self, of: u32, what: &str) -> (u32, &'static str) {
        let id = intern(&format!("{}_{what}", self.outputs[of as usize].id));
        let column = self.output(Output::new(id, "", Plot::Tint, "#00000000"));
        (column, id)
    }

    fn next_id(&self) -> &'static str {
        intern(&format!(
            "p{}",
            self.outputs
                .iter()
                .filter(|o| o.id.starts_with('p') && !o.id.contains('_'))
                .count()
        ))
    }

    fn title_of(
        &mut self,
        e: Option<&Expr>,
        name: Option<&Name>,
        other: &str,
    ) -> Res<&'static str> {
        let given = self.words(e)?.filter(|t| !t.trim().is_empty());
        let title = given
            .or_else(|| name.map(|n| spoken(n)))
            .unwrap_or_else(|| other.into());
        Ok(intern(title.trim()))
    }

    /// `transp=` of older versions. Colors that are see-through already stay as they are.
    fn faded(&mut self, color: Val, transp: Option<&Expr>, usual: i64) -> Res<Val> {
        if !self.old() {
            return Ok(color);
        }
        let transp = match transp {
            Some(e) => self.expr(e)?,
            None if usual == 0 => return Ok(color),
            None => Val::known(V::Int(usual), Ty::Int),
        };
        self.builtin("color.__fade", vec![(None, color), (None, transp)])
    }

    /// Gives an output its color: fixed, from the settings, or bar by bar.
    fn paint(
        &mut self,
        column: u32,
        color: Option<Val>,
        usual: &'static str,
        nodes: &mut Vec<Node>,
    ) {
        let o = column as usize;
        let Some(color) = color else {
            (self.outputs[o].color, self.outputs[o].color_down) = (usual, usual);
            return;
        };
        if let Some(v) = self.settled(&color) {
            let c = intern(&color_name(&v));
            (self.outputs[o].color, self.outputs[o].color_down) = (c, c);
            if color.level == Level::Input {
                nodes.push(Node::Look(column, "color", Box::new(color.node)));
            }
            return;
        }
        // For the legend and the settings: the first two colors it can take.
        let mut found = Vec::new();
        colors_in(&color.node, self, &mut found);
        let first = found.first().map_or(usual, |c| intern(&hex(*c)));
        let second = found.get(1).map_or(first, |c| intern(&hex(*c)));
        let (tint, id) = self.helper(column, "color");
        let out = &mut self.outputs[o];
        (out.color, out.color_down, out.tint) = (first, second, Some(id));
        nodes.push(Node::Out(tint, Paint::Color, Box::new(color.node)));
    }

    /// Settings that every plot has: how far it moves, and whether it is shown.
    fn common(
        &mut self,
        column: u32,
        offset: Option<&Expr>,
        display: Option<&Expr>,
        nodes: &mut Vec<Node>,
    ) -> Res<()> {
        if let Some(e) = offset {
            let v = self.expr(e)?;
            self.offsets[column as usize] = self
                .settled(&v)
                .and_then(|v| v.i())
                .unwrap_or(0)
                .clamp(-500, 500) as i32;
            if v.level > Level::Const {
                nodes.push(Node::Look(column, "offset", Box::new(v.node)));
            }
        }
        if let Some(e) = display {
            let v = self.expr(e)?;
            if let Some(bits) = self.settled(&v).and_then(|v| v.i()) {
                self.outputs[column as usize].off = bits & DISPLAY_PANE == 0;
            }
            if v.level == Level::Input {
                nodes.push(Node::Look(column, "display", Box::new(v.node)));
            }
        }
        Ok(())
    }

    /// A setting of a plot that is a number or a word: fixed now, or later through `Look`.
    fn look(
        &mut self,
        column: u32,
        what: &'static str,
        e: Option<&Expr>,
        nodes: &mut Vec<Node>,
    ) -> Res<Option<V>> {
        let Some(e) = e else { return Ok(None) };
        let v = self.expr(e)?;
        let now = self.settled(&v);
        if v.level > Level::Const {
            nodes.push(Node::Look(column, what, Box::new(v.node)));
        }
        Ok(now)
    }

    fn shown_as(nodes: Vec<Node>, column: u32) -> Val {
        Val::series(Node::Block(nodes), Ty::Plot(column))
    }

    fn plot(&mut self, args: &[Arg], name: Option<&Name>) -> Res<Val> {
        let new = [
            "series",
            "title",
            "color",
            "linewidth",
            "style",
            "trackprice",
            "histbase",
            "offset",
            "join",
            "editable",
            "show_last",
            "display",
            "format",
            "precision",
            "force_overlay",
            "linestyle",
        ];
        let mut old = new.to_vec();
        old.insert(6, "transp");
        let params: &[&str] = if self.old() { &old } else { &new };
        let found = self.arrange("plot", params, args);
        let get = |name: &str| {
            params
                .iter()
                .position(|p| *p == name)
                .and_then(|i| found[i])
        };
        let Some(series) = get("series") else {
            return self.fail("plot() needs a value");
        };
        let series = self.expr(series)?;
        let title = self.title_of(get("title"), name, "Plot")?;
        let column = self.output(Output::new(self.next_id(), title, Plot::Line, PLAIN_BLUE));
        // A yes or no shows as 1 or 0.
        let mut nodes = vec![Node::Out(column, Paint::Number, Box::new(series.node))];
        let color = get("color").map(|e| self.expr(e)).transpose()?;
        let color = color.map(|c| self.faded(c, get("transp"), 0)).transpose()?;
        self.paint(column, color, PLAIN_BLUE, &mut nodes);
        let style = self.look(column, "style", get("style"), &mut nodes)?;
        let width = self.look(column, "width", get("linewidth"), &mut nodes)?;
        let dash = self.look(column, "dash", get("linestyle"), &mut nodes)?;
        let base = self.look(column, "base", get("histbase"), &mut nodes)?;
        self.look(column, "show_last", get("show_last"), &mut nodes)?;
        let main = self
            .known_early(get("force_overlay"))?
            .is_some_and(|v| v.yes());
        let o = &mut self.outputs[column as usize];
        o.plot = plot_kind(style.as_ref().map_or("line", V::str));
        o.width = width.map_or(1, |v| v.i_or(1).clamp(1, 20) as u8);
        o.dash = dash_kind(dash.as_ref().map_or("", V::str));
        o.base = base.map_or(0.0, |v| v.f_or(0.0));
        o.main = main;
        self.common(column, get("offset"), get("display"), &mut nodes)?;
        Ok(Self::shown_as(nodes, column))
    }

    /// `plotshape` and `plotchar`
    fn sign(&mut self, char: bool, args: &[Arg], name: Option<&Name>) -> Res<Val> {
        let new = [
            "series",
            "title",
            if char { "char" } else { "style" },
            "location",
            "color",
            "offset",
            "text",
            "textcolor",
            "editable",
            "size",
            "show_last",
            "display",
            "format",
            "precision",
            "force_overlay",
        ];
        let mut old = new.to_vec();
        old.insert(5, "transp");
        let params: &[&str] = if self.old() { &old } else { &new };
        let path = if char { "plotchar" } else { "plotshape" };
        let found = self.arrange(path, params, args);
        let get = |name: &str| {
            params
                .iter()
                .position(|p| *p == name)
                .and_then(|i| found[i])
        };
        let Some(series) = get("series") else {
            return self.fail(format!("{path}() needs a value"));
        };
        let series = self.expr(series)?;
        let text = self.words(get("text"))?.unwrap_or_default();
        let title = self.title_of(get("title"), name, "")?;
        let title = match (title, text.trim()) {
            ("", "") => "Signal",
            ("", t) => intern(&t.replace('\n', " ")),
            (t, _) => t,
        };
        let column = self.output(Output::new(self.next_id(), title, Plot::Mark, PLAIN_BLUE));
        let mut nodes = Vec::new();
        let color = get("color").map(|e| self.expr(e)).transpose()?;
        let color = color.map(|c| self.faded(c, get("transp"), 0)).transpose()?;
        self.paint(column, color, PLAIN_BLUE, &mut nodes);
        let place = self.look(column, "place", get("location"), &mut nodes)?;
        let style = self.look(
            column,
            if char { "char" } else { "sign" },
            get(params[2]),
            &mut nodes,
        )?;
        let size = self.look(column, "size", get("size"), &mut nodes)?;
        let ink = self.look(column, "ink", get("textcolor"), &mut nodes)?;
        self.look(column, "show_last", get("show_last"), &mut nodes)?;
        let place = place_kind(place.as_ref().map_or("abovebar", V::str));
        let (sign, text) = if char {
            let c = style
                .as_ref()
                .map_or("★", |v| if v.str().is_empty() { " " } else { v.str() });
            (Sign::Char, format!("{c}\n{text}"))
        } else {
            (sign_kind(style.as_ref().map_or("xcross", V::str)), text)
        };
        self.outputs[column as usize].mark = Some(Mark {
            sign,
            place,
            text: intern(text.trim_end()),
            size: size_kind(size.as_ref().map_or("auto", V::str)),
            ink: ink.filter(|v| !v.is_na()).map(|v| intern(&color_name(&v))),
        });
        let paint = if place == Place::Value {
            Paint::Number
        } else {
            Paint::Flag
        };
        // A yes or no at a price has no price of its own.
        let paint = if series.ty == Ty::Bool {
            Paint::Flag
        } else {
            paint
        };
        nodes.push(Node::Out(column, paint, Box::new(series.node)));
        self.common(column, get("offset"), get("display"), &mut nodes)?;
        Ok(Self::shown_as(nodes, column))
    }

    fn arrows(&mut self, args: &[Arg], name: Option<&Name>) -> Res<Val> {
        let new = [
            "series",
            "title",
            "colorup",
            "colordown",
            "offset",
            "minheight",
            "maxheight",
            "editable",
            "show_last",
            "display",
        ];
        let mut old = new.to_vec();
        old.insert(4, "transp");
        let params: &[&str] = if self.old() { &old } else { &new };
        let found = self.arrange("plotarrow", params, args);
        let get = |name: &str| {
            params
                .iter()
                .position(|p| *p == name)
                .and_then(|i| found[i])
        };
        let Some(series) = get("series") else {
            return self.fail("plotarrow() needs a value");
        };
        let series = self.expr(series)?;
        let title = self.title_of(get("title"), name, "Arrow")?;
        let mut nodes = Vec::new();
        let mut first = 0;
        for (up, color, usual) in [
            (true, "colorup", "#4caf50"),
            (false, "colordown", "#ff5252"),
        ] {
            let (sign, place) = if up {
                (Sign::ArrowUp, Place::Below)
            } else {
                (Sign::ArrowDown, Place::Above)
            };
            let title = intern(&format!("{title} {}", if up { "up" } else { "down" }));
            let mut o = Output::signal(self.next_id(), title, usual, sign, place);
            o.mark = o.mark.map(|m| Mark { text: "", ..m });
            let column = self.output(o);
            first = if up { column } else { first };
            let color = get(color).map(|e| self.expr(e)).transpose()?;
            let color = color.map(|c| self.faded(c, get("transp"), 0)).transpose()?;
            self.paint(column, color, usual, &mut nodes);
            let op = if up {
                crate::value::Op::More
            } else {
                crate::value::Op::Less
            };
            let on = self.combine(op, series.clone(), Val::known(V::Int(0), Ty::Int))?;
            nodes.push(Node::Out(column, Paint::Flag, Box::new(on.node)));
            self.common(column, get("offset"), get("display"), &mut nodes)?;
        }
        Ok(Self::shown_as(nodes, first))
    }

    fn level(&mut self, args: &[Arg], name: Option<&Name>) -> Res<Val> {
        let params = [
            "price",
            "title",
            "color",
            "linestyle",
            "linewidth",
            "editable",
            "display",
        ];
        let found = self.arrange("hline", &params, args);
        let Some(price) = found[0] else {
            return self.fail("hline() needs a price");
        };
        let price = self.expr(price)?;
        let title = self.title_of(found[1], name, "Level")?;
        let column = self.output(Output::new(self.next_id(), title, Plot::Level, "#787b86"));
        let mut nodes = vec![Node::Out(column, Paint::Number, Box::new(price.node))];
        let color = found[2].map(|e| self.expr(e)).transpose()?;
        self.paint(column, color, "#787b86", &mut nodes);
        let dash = self.look(column, "dash", found[3], &mut nodes)?;
        let width = self.look(column, "width", found[4], &mut nodes)?;
        let o = &mut self.outputs[column as usize];
        o.dash = dash_kind(dash.as_ref().map_or("dashed", V::str));
        o.width = width.map_or(1, |v| v.i_or(1).clamp(1, 20) as u8);
        self.common(column, None, found[6], &mut nodes)?;
        Ok(Self::shown_as(nodes, column))
    }

    fn fill(&mut self, args: &[Arg]) -> Res<Val> {
        const GRADIENT: [&str; 10] = [
            "plot1|hline1",
            "plot2|hline2",
            "top_value",
            "bottom_value",
            "top_color",
            "bottom_color",
            "title",
            "display",
            "fillgaps",
            "editable",
        ];
        const NEW: [&str; 8] = [
            "plot1|hline1",
            "plot2|hline2",
            "color",
            "title",
            "editable",
            "show_last",
            "fillgaps",
            "display",
        ];
        const OLD: [&str; 8] = [
            "plot1|hline1",
            "plot2|hline2",
            "color",
            "transp",
            "title",
            "editable",
            "show_last",
            "fillgaps",
        ];
        let named = args.iter().any(|a| a.name.as_deref() == Some("top_value"));
        let third = args
            .get(2)
            .filter(|a| a.name.is_none())
            .map(|a| self.expr(&a.value))
            .transpose()?;
        let gradient = named || third.is_some_and(|v| v.ty.is_number());
        let params: &[&str] = if gradient {
            &GRADIENT
        } else if self.old() {
            &OLD
        } else {
            &NEW
        };
        let found = self.arrange("fill", params, args);
        let get = |name: &str| {
            params
                .iter()
                .position(|p| *p == name)
                .and_then(|i| found[i])
        };
        let mut ends = [""; 2];
        for (end, e) in ends.iter_mut().zip(&found) {
            let v = e.map(|e| self.expr(e)).transpose()?;
            let Some(Ty::Plot(column)) = v.map(|v| v.ty) else {
                return self.fail("fill() needs two plots or two levels");
            };
            *end = self.outputs[column as usize].id;
        }
        let hidden = self
            .known_early(get("display"))?
            .and_then(|v| v.i())
            .is_some_and(|b| b & DISPLAY_PANE == 0);
        if hidden {
            return Ok(Val::nothing());
        }
        let [a, b] = ends;
        let mut nodes = Vec::new();
        let column = self.outputs.iter().position(|o| o.id == a).unwrap_or(0) as u32;
        let n = self.fills.len();
        if gradient {
            let mut ids = [""; 4];
            for (i, (what, paint)) in [
                ("top_value", Paint::Number),
                ("bottom_value", Paint::Number),
                ("top_color", Paint::Color),
                ("bottom_color", Paint::Color),
            ]
            .into_iter()
            .enumerate()
            {
                let Some(e) = get(what) else {
                    return self.fail(format!("fill() needs {what}"));
                };
                let v = self.expr(e)?;
                let (helper, id) = self.helper(column, &format!("fill{n}_{what}"));
                ids[i] = id;
                nodes.push(Node::Out(helper, paint, Box::new(v.node)));
            }
            self.fills.push(Fill {
                gradient: Some(ids),
                ..Fill::new(a, b, "#00000000", "#00000000")
            });
            return Ok(Val::series(Node::Block(nodes), Ty::Void));
        }
        let color = match get("color") {
            Some(e) => self.expr(e)?,
            None => Val::known(V::Color(0x29_62_FF_FF), Ty::Color),
        };
        let color = self.faded(color, get("transp"), 90)?;
        let fill = match color.constant() {
            Some(v) => {
                let c = intern(&color_name(v));
                Fill::new(a, b, c, c)
            }
            None => {
                let (helper, id) = self.helper(column, &format!("fill{n}"));
                nodes.push(Node::Out(helper, Paint::Color, Box::new(color.node)));
                Fill {
                    tint: Some(id),
                    ..Fill::new(a, b, "#00000000", "#00000000")
                }
            }
        };
        self.fills.push(fill);
        Ok(Val::series(Node::Block(nodes), Ty::Void))
    }

    /// `bgcolor` and `barcolor`
    fn ground(&mut self, candles: bool, args: &[Arg]) -> Res<Val> {
        let new = [
            "color",
            "offset",
            "editable",
            "show_last",
            "title",
            "display",
            "force_overlay",
        ];
        let mut old = new.to_vec();
        if !candles {
            old.insert(1, "transp");
        }
        let params: &[&str] = if self.old() { &old } else { &new };
        let path = if candles { "barcolor" } else { "bgcolor" };
        let found = self.arrange(path, params, args);
        let get = |name: &str| {
            params
                .iter()
                .position(|p| *p == name)
                .and_then(|i| found[i])
        };
        let Some(color) = get("color") else {
            return self.fail(format!("{path}() needs a color"));
        };
        let color = self.expr(color)?;
        let color = if candles {
            color
        } else {
            self.faded(color, get("transp"), 90)?
        };
        let title = self.title_of(
            get("title"),
            None,
            if candles {
                "Candle colors"
            } else {
                "Background"
            },
        )?;
        let kind = if candles {
            Plot::Candles
        } else {
            Plot::Background
        };
        let mut found = Vec::new();
        colors_in(&color.node, self, &mut found);
        let first = found.first().map_or(PLAIN_BLUE, |c| intern(&hex(c | 0xff)));
        let second = found.get(1).map_or(first, |c| intern(&hex(c | 0xff)));
        let mut o =
            Output::new(self.next_id(), title, kind, first).colored(Coloring::Packed, second);
        o.main = self
            .known_early(get("force_overlay"))?
            .is_some_and(|v| v.yes());
        let column = self.output(o);
        let mut nodes = vec![Node::Out(column, Paint::Color, Box::new(color.node))];
        self.common(column, get("offset"), get("display"), &mut nodes)?;
        Ok(Self::shown_as(nodes, column))
    }

    fn candles(&mut self, bars: bool, args: &[Arg]) -> Res<Val> {
        let params: &[&str] = if bars {
            &[
                "open",
                "high",
                "low",
                "close",
                "title",
                "color",
                "editable",
                "show_last",
                "display",
            ]
        } else {
            &[
                "open",
                "high",
                "low",
                "close",
                "title",
                "color",
                "wickcolor",
                "editable",
                "show_last",
                "bordercolor",
                "display",
            ]
        };
        let found = self.arrange(if bars { "plotbar" } else { "plotcandle" }, params, args);
        let get = |name: &str| {
            params
                .iter()
                .position(|p| *p == name)
                .and_then(|i| found[i])
        };
        let title = self.title_of(get("title"), None, "Candles")?;
        let column = self.output(Output::new(self.next_id(), title, Plot::Ohlc, PLAIN_BLUE));
        let mut nodes = Vec::new();
        let mut parts = [""; 3];
        for (i, what) in ["open", "high", "low", "close"].into_iter().enumerate() {
            let Some(e) = get(what) else {
                return self.fail("Candles need open, high, low and close");
            };
            let v = self.expr(e)?;
            let target = if i == 3 {
                column
            } else {
                let (helper, id) = self.helper(column, what);
                parts[i] = id;
                helper
            };
            nodes.push(Node::Out(target, Paint::Number, Box::new(v.node)));
        }
        let color = get("color").map(|e| self.expr(e)).transpose()?;
        self.paint(column, color, PLAIN_BLUE, &mut nodes);
        self.outputs[column as usize].candle = Some(parts);
        self.common(column, None, get("display"), &mut nodes)?;
        Ok(Self::shown_as(nodes, column))
    }

    fn condition(&mut self, args: &[Arg]) -> Res<Val> {
        let found = self.arrange("alertcondition", &["condition", "title", "message"], args);
        let Some(test) = found[0] else {
            return self.fail("alertcondition() needs a condition");
        };
        let test = self.expr(test)?;
        let title = self.title_of(found[1], None, "Alert")?;
        let message = self.words(found[2])?.unwrap_or_default();
        let id = intern(&format!(
            "a{}",
            self.outputs
                .iter()
                .filter(|o| o.plot == Plot::Alert)
                .count()
        ));
        let mut o = Output::new(id, title, Plot::Alert, PLAIN_BLUE);
        o.message = intern(message.trim());
        let column = self.output(o);
        Ok(Val::series(
            Node::Out(column, Paint::Flag, Box::new(test.node)),
            Ty::Void,
        ))
    }

    /// The output that tells when `alert()` was called.
    pub(crate) fn alert_output(&mut self) {
        if self.alert_column.is_none() {
            self.alert_column = Some(self.output(Output::new(
                "alert",
                "Any alert of the script",
                Plot::Alert,
                PLAIN_BLUE,
            )));
        }
    }
}

/// The word behind `type=` of versions up to 4.
fn old_kind(e: &Expr) -> &'static str {
    let name = match &e.kind {
        Ex::Name(n) => &**n,
        Ex::Member(_, n) => &**n,
        _ => "",
    };
    match name {
        "integer" => "int",
        "float" => "float",
        "bool" => "bool",
        "string" => "string",
        "color" => "color",
        "source" => "source",
        "resolution" => "timeframe",
        "session" => "session",
        "symbol" => "symbol",
        "time" => "time",
        "price" => "price",
        _ => "",
    }
}

/// `fastLength` and `fast_length` as words.
fn spoken(name: &str) -> String {
    let mut out = String::new();
    let mut before = ' ';
    for c in name.chars() {
        if c == '_' {
            out.push(' ');
        } else {
            if c.is_uppercase() && before.is_lowercase() {
                out.push(' ');
            }
            out.push(c);
        }
        before = c;
    }
    let out = out.trim();
    let mut chars = out.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

/// A step that can reach every digit of the default.
fn finest(x: f64) -> f64 {
    let s = crate::text::number(x);
    let digits = s.split_once('.').map_or(1, |(_, d)| d.len().max(1));
    libm::pow(10.0, -(digits as f64))
}

fn color_name(v: &V) -> String {
    match v {
        V::Color(c) => hex(*c),
        _ => "#00000000".into(),
    }
}

/// The fixed colors that a node may give, in the order they are written.
fn colors_in(node: &Node, c: &Compiler, out: &mut Vec<u32>) {
    match node {
        Node::Const(V::Color(color)) => {
            if color & 0xff != 0 && !out.contains(color) {
                out.push(*color);
            }
        }
        Node::Input(i) => {
            if let Some(V::Color(color)) = c.inputs.get(*i as usize).map(|i| &i.default) {
                colors_in(&Node::Const(V::Color(*color)), c, out);
            }
        }
        // The first part only decides between the two others.
        Node::Choose(parts) => parts[1..].iter().for_each(|n| colors_in(n, c, out)),
        Node::Shared(body, _) => body
            .nodes
            .last()
            .into_iter()
            .for_each(|n| colors_in(n, c, out)),
        other => other.each(&mut |n| colors_in(n, c, out)),
    }
}

pub fn plot_kind(style: &str) -> Plot {
    match style {
        "linebr" => Plot::Breaks,
        "stepline" | "steplinebr" | "stepline_diamond" => Plot::Step,
        "histogram" => Plot::Histogram,
        "columns" => Plot::Columns,
        "area" | "areabr" => Plot::Area,
        "circles" => Plot::Dots,
        "cross" => Plot::Crosses,
        _ => Plot::Line,
    }
}

pub fn dash_kind(style: &str) -> Dash {
    match style {
        "dashed" => Dash::Dashed,
        "dotted" => Dash::Dotted,
        _ => Dash::Solid,
    }
}

pub fn place_kind(place: &str) -> Place {
    match place {
        "belowbar" => Place::Below,
        "top" => Place::Top,
        "bottom" => Place::Bottom,
        "absolute" => Place::Value,
        _ => Place::Above,
    }
}

pub fn sign_kind(style: &str) -> Sign {
    match style {
        "triangleup" => Sign::Up,
        "triangledown" => Sign::Down,
        "arrowup" => Sign::ArrowUp,
        "arrowdown" => Sign::ArrowDown,
        "circle" => Sign::Dot,
        "cross" => Sign::Cross,
        "diamond" => Sign::Diamond,
        "square" => Sign::Square,
        "flag" => Sign::Flag,
        "labelup" | "labeldown" => Sign::Label,
        _ => Sign::X,
    }
}

pub fn size_kind(size: &str) -> u8 {
    ["auto", "tiny", "small", "normal", "large", "huge"]
        .iter()
        .position(|s| *s == size)
        .unwrap_or(0) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_become_words() {
        assert_eq!(spoken("fastLength"), "Fast Length");
        assert_eq!(spoken("fast_length"), "Fast length");
        assert_eq!(spoken("RSI"), "RSI");
        assert_eq!((finest(2.0), finest(0.25)), (0.1, 0.01));
    }
}
