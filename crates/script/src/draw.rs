//! `line.*`, `label.*`, `box.*`, `table.*`, `linefill.*`, `polyline.*`, `chart.point.*`, and how
//! what they left behind gets to the page.

use wickit_indicators::{Cell, Dash, Extend, Form, Ink, Place, Shape, Stroke, Words};

use crate::{
    heap::{BOX, CELL, FILL, LABEL, LINE, Obj, POINT, POLY, TABLE},
    names::Table,
    program::Native,
    run::St,
    text,
    value::V,
};

const BLUE: V = V::Color(0x29_62_FF_FF);

fn or(v: &V, other: V) -> V {
    if v.given() { v.clone() } else { other }
}

fn word(v: &V, other: &str) -> V {
    if v.given() { v.clone() } else { V::text(other) }
}

fn time(st: &St, back: usize) -> V {
    st.price(crate::program::Price::Time, back)
}

/// The x and y of a `chart.point`.
fn point(st: &St, v: &V, by_time: bool) -> (V, V) {
    match v {
        V::Ref(id) => (
            st.heap.field(*id, usize::from(!by_time)),
            st.heap.field(*id, 2),
        ),
        _ => (V::Na, V::Na),
    }
}

fn by_time(v: &V) -> bool {
    v.str() == "bar_time"
}

fn draw(st: &mut St, ty: u32, fields: Vec<V>) -> V {
    st.heap.draw(ty, fields)
}

fn set<const AT: usize>(st: &mut St, _: u32, a: &[V]) -> V {
    put(st, &a[0], AT, a[1].clone())
}

/// Two fields at once, one after the other.
fn set_two<const X: usize, const Y: usize>(st: &mut St, _: u32, a: &[V]) -> V {
    put(st, &a[0], X, a[1].clone());
    put(st, &a[0], Y, a[2].clone())
}

/// Two fields from a `chart.point`; `XLOC` is where the drawing keeps how it counts.
fn set_point<const X: usize, const Y: usize, const XLOC: usize>(st: &mut St, _: u32, a: &[V]) -> V {
    let V::Ref(id) = a[0] else { return V::Na };
    let (x, y) = point(st, &a[1], by_time(&st.heap.field(id, XLOC)));
    put(st, &a[0], X, x);
    put(st, &a[0], Y, y)
}

fn put(st: &mut St, target: &V, at: usize, v: V) -> V {
    if let V::Ref(id) = target
        && let Obj::Record(_, fields) = st.heap.change(*id)
        && let Some(f) = fields.get_mut(at)
    {
        *f = v;
    }
    V::Na
}

fn get<const AT: usize>(st: &mut St, _: u32, a: &[V]) -> V {
    match a[0] {
        V::Ref(id) => st.heap.field(id, AT),
        _ => V::Na,
    }
}

fn delete(st: &mut St, _: u32, a: &[V]) -> V {
    if let V::Ref(id) = a[0] {
        st.heap.delete(id);
    }
    V::Na
}

fn copy<const TY: u32>(st: &mut St, _: u32, a: &[V]) -> V {
    let V::Ref(id) = a[0] else { return V::Na };
    match st.heap.get(id) {
        Obj::Record(_, fields) => {
            let fields = fields.clone();
            if TY == POINT {
                st.heap.add(Obj::Record(POINT, fields))
            } else {
                st.heap.draw(TY, fields)
            }
        }
        _ => V::Na,
    }
}

fn all<const TY: u32>(st: &mut St, _: u32, _: &[V]) -> V {
    let live = st.heap.on_chart(TY).iter().map(|id| V::Ref(*id)).collect();
    st.heap.list(live)
}

/// `more` is xloc, extend, color, style, width, force_overlay.
fn line(st: &mut St, at: [V; 4], more: &[V]) -> V {
    let [x1, y1, x2, y2] = at;
    draw(
        st,
        LINE,
        vec![
            x1,
            y1,
            x2,
            y2,
            word(&more[0], "bar_index"),
            word(&more[1], "none"),
            or(&more[2], BLUE),
            word(&more[3], "solid"),
            or(&more[4], V::Int(1)),
            V::Bool(more[5].yes()),
        ],
    )
}

/// `more` is text, xloc, yloc, color, style, textcolor, size, textalign, tooltip, font, force_overlay.
fn label(st: &mut St, x: V, y: V, more: &[V]) -> V {
    let ink = if st.prog.version >= 6 {
        0xFF_FF_FF_FF
    } else {
        0x36_3A_45_FF
    };
    draw(
        st,
        LABEL,
        vec![
            x,
            y,
            word(&more[0], ""),
            word(&more[1], "bar_index"),
            word(&more[2], "price"),
            or(&more[3], BLUE),
            word(&more[4], "label_down"),
            or(&more[5], V::Color(ink)),
            word(&more[6], "normal"),
            word(&more[7], "center"),
            word(&more[8], ""),
            V::Bool(more[10].yes()),
        ],
    )
}

/// `more` is border_color, border_width, border_style, extend, xloc, bgcolor, and what the text
/// looks like.
fn rect(st: &mut St, at: [V; 4], more: &[V]) -> V {
    let [left, top, right, bottom] = at;
    draw(
        st,
        BOX,
        vec![
            left,
            top,
            right,
            bottom,
            or(&more[0], BLUE),
            or(&more[1], V::Int(1)),
            word(&more[2], "solid"),
            word(&more[3], "none"),
            word(&more[4], "bar_index"),
            or(&more[5], BLUE),
            word(&more[6], ""),
            word(&more[7], "auto"),
            or(&more[8], V::Color(0x36_3A_45_FF)),
            word(&more[9], "center"),
            word(&more[10], "center"),
            word(&more[11], "none"),
            V::Bool(more[13].yes()),
        ],
    )
}

fn table(st: &mut St, _: u32, a: &[V]) -> V {
    let (columns, rows) = (a[1].i_or(1).clamp(0, 100), a[2].i_or(1).clamp(0, 1000));
    let cells = st.heap.list(vec![V::Na; (columns * rows) as usize]);
    draw(
        st,
        TABLE,
        vec![
            a[0].clone(),
            V::Int(columns),
            V::Int(rows),
            or(&a[3], V::Na),
            or(&a[4], V::Na),
            or(&a[5], V::Int(0)),
            or(&a[6], V::Na),
            or(&a[7], V::Int(0)),
            cells,
            V::Bool(a[8].yes()),
        ],
    )
}

/// The list of cells of a table and the place of one of them in it.
fn cell_at(st: &St, table: &V, column: &V, row: &V) -> Option<(u32, usize)> {
    let V::Ref(id) = table else { return None };
    let (columns, rows) = (st.heap.field(*id, 1).i()?, st.heap.field(*id, 2).i()?);
    let (c, r) = (column.i()?, row.i()?);
    let V::Ref(cells) = st.heap.field(*id, 8) else {
        return None;
    };
    ((0..columns).contains(&c) && (0..rows).contains(&r))
        .then_some((cells, (r * columns + c) as usize))
}

fn put_cell(st: &mut St, (cells, i): (u32, usize), cell: V) {
    if let Obj::List(all) = st.heap.change(cells) {
        all[i] = cell;
    }
    st.heap.drawn += 1;
}

fn cell(st: &mut St, _: u32, a: &[V]) -> V {
    let Some(at) = cell_at(st, &a[0], &a[1], &a[2]) else {
        st.note("The script filled a cell outside of its table.");
        return V::Na;
    };
    let fields = vec![
        word(&a[3], ""),
        or(&a[4], V::Int(0)),
        or(&a[5], V::Int(0)),
        or(&a[6], V::Color(0x36_3A_45_FF)),
        word(&a[7], "center"),
        word(&a[8], "center"),
        word(&a[9], "normal"),
        or(&a[10], V::Na),
        word(&a[11], ""),
        V::Int(1),
        V::Int(1),
    ];
    let made = st.heap.add(Obj::Record(CELL, fields));
    put_cell(st, at, made);
    V::Na
}

fn set_cell<const AT: usize>(st: &mut St, site: u32, a: &[V]) -> V {
    let Some((cells, i)) = cell_at(st, &a[0], &a[1], &a[2]) else {
        return V::Na;
    };
    let held = |st: &St| match st.heap.get(cells) {
        Obj::List(all) => all[i].clone(),
        _ => V::Na,
    };
    if held(st).is_na() {
        let mut empty = vec![V::Void; 14];
        empty[..3].clone_from_slice(&a[..3]);
        cell(st, site, &empty);
    }
    let target = held(st);
    put(st, &target, AT, a[3].clone())
}

/// `table.clear`, and the cells under a merged one.
fn clear(st: &mut St, a: &[V]) {
    let (c0, r0) = (a[1].i_or(0), a[2].i_or(0));
    for r in r0..=a[4].i_or(r0).min(r0 + 1000) {
        for c in c0..=a[3].i_or(c0).min(c0 + 100) {
            if let Some(at) = cell_at(st, &a[0], &V::Int(c), &V::Int(r)) {
                put_cell(st, at, V::Na);
            }
        }
    }
}

fn merge(st: &mut St, site: u32, a: &[V]) -> V {
    let spans = [(9, &a[3], &a[1]), (10, &a[4], &a[2])]
        .map(|(f, to, from)| (f, to.i_or(0) - from.i_or(0) + 1));
    for (field, n) in spans {
        let head = [a[0].clone(), a[1].clone(), a[2].clone(), V::Int(n)];
        if field == 9 {
            set_cell::<9>(st, site, &head)
        } else {
            set_cell::<10>(st, site, &head)
        };
    }
    V::Na
}

fn line_price(st: &mut St, _: u32, a: &[V]) -> V {
    let V::Ref(id) = a[0] else { return V::Na };
    let [x1, y1, x2, y2] = [0, 1, 2, 3].map(|i| st.heap.field(id, i).f());
    V::num(if x1 == x2 {
        y1
    } else {
        y1 + (y2 - y1) * (a[1].f() - x1) / (x2 - x1)
    })
}

pub const TABLE_OF_NAMES: Table = &[
    (
        "chart.point.new(time,index,price):chart.point",
        |st, _, a| st.heap.add(Obj::Record(POINT, a.to_vec())),
    ),
    (
        "chart.point.from_index(index,price):chart.point",
        |st, _, a| {
            st.heap
                .add(Obj::Record(POINT, vec![V::Na, a[0].clone(), a[1].clone()]))
        },
    ),
    (
        "chart.point.from_time(time,price):chart.point",
        |st, _, a| {
            st.heap
                .add(Obj::Record(POINT, vec![a[0].clone(), V::Na, a[1].clone()]))
        },
    ),
    ("chart.point.now(price?):chart.point", |st, _, a| {
        let price = or(&a[0], st.price(crate::program::Price::Close, 0));
        let fields = vec![time(st, 0), V::Int(st.at() as i64), price];
        st.heap.add(Obj::Record(POINT, fields))
    }),
    ("chart.point.copy(id):chart.point", copy::<POINT>),
    (
        "line.new(first_point:chart.point,second_point:chart.point,xloc?,extend?,color?,style?,width?,force_overlay?):line",
        |st, _, a| {
            let (x1, y1) = point(st, &a[0], by_time(&a[2]));
            let (x2, y2) = point(st, &a[1], by_time(&a[2]));
            line(st, [x1, y1, x2, y2], &a[2..])
        },
    ),
    (
        "line.new(x1,y1,x2,y2,xloc?,extend?,color?,style?,width?,force_overlay?):line",
        |st, _, a| {
            line(
                st,
                [a[0].clone(), a[1].clone(), a[2].clone(), a[3].clone()],
                &a[4..],
            )
        },
    ),
    ("line.copy(id):line", copy::<LINE>),
    ("line.delete(id):v", delete),
    ("line.all():[line]", all::<LINE>),
    ("line.set_x1(id,x):v", set::<0>),
    ("line.set_y1(id,y):v", set::<1>),
    ("line.set_x2(id,x):v", set::<2>),
    ("line.set_y2(id,y):v", set::<3>),
    ("line.set_xy1(id,x,y):v", set_two::<0, 1>),
    ("line.set_xy2(id,x,y):v", set_two::<2, 3>),
    ("line.set_first_point(id,point):v", set_point::<0, 1, 4>),
    ("line.set_second_point(id,point):v", set_point::<2, 3, 4>),
    ("line.set_xloc(id,x1,x2,xloc):v", |st, _, a| {
        put(st, &a[0], 0, a[1].clone());
        put(st, &a[0], 2, a[2].clone());
        put(st, &a[0], 4, a[3].clone())
    }),
    ("line.set_extend(id,extend):v", set::<5>),
    ("line.set_color(id,color):v", set::<6>),
    ("line.set_style(id,style):v", set::<7>),
    ("line.set_width(id,width):v", set::<8>),
    ("line.get_x1(id):i", get::<0>),
    ("line.get_y1(id):f", get::<1>),
    ("line.get_x2(id):i", get::<2>),
    ("line.get_y2(id):f", get::<3>),
    ("line.get_price(id,x):f", line_price),
    (
        "label.new(point:chart.point,text?,xloc?,yloc?,color?,style?,textcolor?,size?,textalign?,tooltip?,\
         text_font_family?,force_overlay?,text_formatting?):label",
        |st, _, a| {
            let (x, y) = point(st, &a[0], by_time(&a[2]));
            label(st, x, y, &a[1..])
        },
    ),
    (
        "label.new(x,y,text?,xloc?,yloc?,color?,style?,textcolor?,size?,textalign?,tooltip?,\
         text_font_family?,force_overlay?,text_formatting?):label",
        |st, _, a| label(st, a[0].clone(), a[1].clone(), &a[2..]),
    ),
    ("label.copy(id):label", copy::<LABEL>),
    ("label.delete(id):v", delete),
    ("label.all():[label]", all::<LABEL>),
    ("label.set_x(id,x):v", set::<0>),
    ("label.set_y(id,y):v", set::<1>),
    ("label.set_xy(id,x,y):v", set_two::<0, 1>),
    ("label.set_point(id,point):v", set_point::<0, 1, 3>),
    ("label.set_text(id,text):v", set::<2>),
    ("label.set_xloc(id,x,xloc):v", set_two::<0, 3>),
    ("label.set_yloc(id,yloc):v", set::<4>),
    ("label.set_color(id,color):v", set::<5>),
    ("label.set_style(id,style):v", set::<6>),
    ("label.set_textcolor(id,textcolor):v", set::<7>),
    ("label.set_size(id,size):v", set::<8>),
    ("label.set_textalign(id,textalign):v", set::<9>),
    ("label.set_tooltip(id,tooltip):v", set::<10>),
    (
        "label.set_text_font_family(id,text_font_family):v",
        |_, _, _| V::Na,
    ),
    (
        "label.set_text_formatting(id,text_formatting):v",
        |_, _, _| V::Na,
    ),
    ("label.get_x(id):i", get::<0>),
    ("label.get_y(id):f", get::<1>),
    ("label.get_text(id):s", get::<2>),
    (
        "box.new(top_left:chart.point,bottom_right:chart.point,border_color?,border_width?,border_style?,extend?,xloc?,\
         bgcolor?,text?,text_size?,text_color?,text_halign?,text_valign?,text_wrap?,text_font_family?,force_overlay?,\
         text_formatting?):box",
        |st, _, a| {
            let (x1, y1) = point(st, &a[0], by_time(&a[6]));
            let (x2, y2) = point(st, &a[1], by_time(&a[6]));
            rect(st, [x1, y1, x2, y2], &a[2..])
        },
    ),
    (
        "box.new(left,top,right,bottom,border_color?,border_width?,border_style?,extend?,xloc?,bgcolor?,text?,text_size?,\
         text_color?,text_halign?,text_valign?,text_wrap?,text_font_family?,force_overlay?,text_formatting?):box",
        |st, _, a| {
            rect(
                st,
                [a[0].clone(), a[1].clone(), a[2].clone(), a[3].clone()],
                &a[4..],
            )
        },
    ),
    ("box.copy(id):box", copy::<BOX>),
    ("box.delete(id):v", delete),
    ("box.all():[box]", all::<BOX>),
    ("box.set_left(id,left):v", set::<0>),
    ("box.set_top(id,top):v", set::<1>),
    ("box.set_right(id,right):v", set::<2>),
    ("box.set_bottom(id,bottom):v", set::<3>),
    ("box.set_lefttop(id,left,top):v", set_two::<0, 1>),
    ("box.set_rightbottom(id,right,bottom):v", set_two::<2, 3>),
    ("box.set_top_left_point(id,point):v", set_point::<0, 1, 8>),
    (
        "box.set_bottom_right_point(id,point):v",
        set_point::<2, 3, 8>,
    ),
    ("box.set_xloc(id,left,right,xloc):v", |st, _, a| {
        put(st, &a[0], 0, a[1].clone());
        put(st, &a[0], 2, a[2].clone());
        put(st, &a[0], 8, a[3].clone())
    }),
    ("box.set_border_color(id,color):v", set::<4>),
    ("box.set_border_width(id,width):v", set::<5>),
    ("box.set_border_style(id,style):v", set::<6>),
    ("box.set_extend(id,extend):v", set::<7>),
    ("box.set_bgcolor(id,color):v", set::<9>),
    ("box.set_text(id,text):v", set::<10>),
    ("box.set_text_size(id,text_size):v", set::<11>),
    ("box.set_text_color(id,text_color):v", set::<12>),
    ("box.set_text_halign(id,text_halign):v", set::<13>),
    ("box.set_text_valign(id,text_valign):v", set::<14>),
    ("box.set_text_wrap(id,text_wrap):v", set::<15>),
    (
        "box.set_text_font_family(id,text_font_family):v",
        |_, _, _| V::Na,
    ),
    (
        "box.set_text_formatting(id,text_formatting):v",
        |_, _, _| V::Na,
    ),
    ("box.get_left(id):i", get::<0>),
    ("box.get_top(id):f", get::<1>),
    ("box.get_right(id):i", get::<2>),
    ("box.get_bottom(id):f", get::<3>),
    (
        "table.new(position,columns,rows,bgcolor?,frame_color?,frame_width?,border_color?,border_width?,force_overlay?):table",
        table,
    ),
    (
        "table.cell(table_id,column,row,text?,width?,height?,text_color?,text_halign?,text_valign?,text_size?,bgcolor?,\
         tooltip?,text_font_family?,text_formatting?):v",
        cell,
    ),
    (
        "table.cell_set_text(table_id,column,row,text):v",
        set_cell::<0>,
    ),
    (
        "table.cell_set_width(table_id,column,row,width):v",
        set_cell::<1>,
    ),
    (
        "table.cell_set_height(table_id,column,row,height):v",
        set_cell::<2>,
    ),
    (
        "table.cell_set_text_color(table_id,column,row,text_color):v",
        set_cell::<3>,
    ),
    (
        "table.cell_set_text_halign(table_id,column,row,text_halign):v",
        set_cell::<4>,
    ),
    (
        "table.cell_set_text_valign(table_id,column,row,text_valign):v",
        set_cell::<5>,
    ),
    (
        "table.cell_set_text_size(table_id,column,row,text_size):v",
        set_cell::<6>,
    ),
    (
        "table.cell_set_bgcolor(table_id,column,row,bgcolor):v",
        set_cell::<7>,
    ),
    (
        "table.cell_set_tooltip(table_id,column,row,tooltip):v",
        set_cell::<8>,
    ),
    (
        "table.cell_set_text_font_family(table_id,column,row,text_font_family):v",
        |_, _, _| V::Na,
    ),
    (
        "table.cell_set_text_formatting(table_id,column,row,text_formatting):v",
        |_, _, _| V::Na,
    ),
    (
        "table.clear(table_id,start_column,start_row,end_column?,end_row?):v",
        |st, _, a| {
            clear(st, a);
            V::Na
        },
    ),
    (
        "table.merge_cells(table_id,start_column,start_row,end_column,end_row):v",
        merge,
    ),
    ("table.set_position(table_id,position):v", set::<0>),
    ("table.set_bgcolor(table_id,bgcolor):v", set::<3>),
    ("table.set_frame_color(table_id,frame_color):v", set::<4>),
    ("table.set_frame_width(table_id,frame_width):v", set::<5>),
    ("table.set_border_color(table_id,border_color):v", set::<6>),
    ("table.set_border_width(table_id,border_width):v", set::<7>),
    ("table.delete(table_id):v", delete),
    ("table.all():[table]", all::<TABLE>),
    ("linefill.new(line1,line2,color):linefill", |st, _, a| {
        draw(st, FILL, a.to_vec())
    }),
    ("linefill.set_color(id,color):v", set::<2>),
    ("linefill.get_line1(id):line", get::<0>),
    ("linefill.get_line2(id):line", get::<1>),
    ("linefill.delete(id):v", delete),
    ("linefill.all():[linefill]", all::<FILL>),
    (
        "polyline.new(points,curved?,closed?,xloc?,line_color?,fill_color?,line_style?,line_width?,force_overlay?):polyline",
        |st, _, a| {
            // The list may change later without changing the drawing.
            let points = match &a[0] {
                V::Ref(id) => match st.heap.get(*id) {
                    Obj::List(all) => all.clone(),
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            };
            let points = st.heap.list(points);
            let fields = vec![
                points,
                V::Bool(a[1].yes()),
                V::Bool(a[2].yes()),
                word(&a[3], "bar_index"),
                or(&a[4], BLUE),
                or(&a[5], V::Na),
                word(&a[6], "solid"),
                or(&a[7], V::Int(1)),
                V::Bool(a[8].yes()),
            ];
            draw(st, POLY, fields)
        },
    ),
    ("polyline.delete(id):v", delete),
    ("polyline.all():[polyline]", all::<POLY>),
];

// To the page.

/// Names of the outputs that switch each kind of drawing on and off.
pub const OUTPUTS: [(u32, &str, &str); 6] = [
    (FILL, "fills", "Areas"),
    (BOX, "boxes", "Boxes"),
    (LINE, "lines", "Lines"),
    (POLY, "paths", "Paths"),
    (LABEL, "labels", "Labels"),
    (TABLE, "tables", "Table"),
];

const HIDDEN: u32 = 0;

fn ink(v: &V) -> Option<Ink> {
    match v {
        V::Color(c) if c & 0xff != HIDDEN => Some(Ink::Rgba(*c)),
        _ => None,
    }
}

fn dash(v: &V) -> Dash {
    match v.str() {
        "dashed" => Dash::Dashed,
        "dotted" => Dash::Dotted,
        _ => Dash::Solid,
    }
}

fn stroke(color: &V, width: &V, style: &V) -> Option<Stroke> {
    let width = width.f_or(1.0);
    Some(Stroke {
        ink: ink(color).filter(|_| width > 0.0)?,
        width,
        dash: dash(style),
    })
}

fn extend(v: &V) -> Extend {
    match v.str() {
        "left" => Extend::Left,
        "right" => Extend::Right,
        "both" => Extend::Both,
        _ => Extend::None,
    }
}

fn size(v: &V) -> f64 {
    match v.str() {
        "" => v.f_or(0.0),
        "tiny" => 8.0,
        "small" => 10.0,
        "normal" => 14.0,
        "large" => 20.0,
        "huge" => 36.0,
        _ => 0.0,
    }
}

fn side(v: &V) -> i8 {
    match v.str() {
        "left" | "top" => -1,
        "right" | "bottom" => 1,
        _ => 0,
    }
}

struct Page<'a> {
    st: &'a St,
    /// Seconds per bar, for places after the last one.
    span: f64,
}

impl Page<'_> {
    /// Bars from the first; a moment belongs to the bar it falls in.
    fn x(&self, v: &V, xloc: &V) -> f64 {
        if !by_time(xloc) {
            return v.f();
        }
        let Some(ms) = v.i() else { return f64::NAN };
        let (bars, clock) = (&self.st.bars, self.st.env.clock);
        let t = ms.div_euclid(1000);
        let n = bars.partition_point(|b| clock.opens(b.t) <= t);
        let end = clock.opens(bars[bars.len() - 1].t);
        if n == 0 {
            (t - clock.opens(bars[0].t)) as f64 / self.span
        } else if n == bars.len() {
            (n - 1) as f64 + (t - end).div_euclid(self.span as i64) as f64
        } else {
            (n - 1) as f64
        }
    }

    fn corners(&self, f: &[V], xloc: &V) -> Option<[f64; 4]> {
        let at = [self.x(&f[0], xloc), f[1].f(), self.x(&f[2], xloc), f[3].f()];
        at.iter().all(|x| x.is_finite()).then_some(at)
    }

    fn words(&self, text: &V, color: &V, font: &V, across: &V, down: &V) -> Words {
        Words {
            text: text::show(self.st, text),
            ink: ink(color).unwrap_or(Ink::Rgba(HIDDEN)),
            size: size(font),
            across: side(across),
            down: side(down),
            wrap: false,
        }
    }

    fn line(&self, f: &[V]) -> Option<Form> {
        Some(Form::Line {
            at: self.corners(f, &f[4])?,
            stroke: stroke(&f[6], &f[8], &f[7])?,
            extend: extend(&f[5]),
            heads: match f[7].str() {
                "arrow_left" => [true, false],
                "arrow_right" => [false, true],
                "arrow_both" => [true, true],
                _ => [false, false],
            },
            words: None,
        })
    }

    fn rect(&self, f: &[V]) -> Option<Form> {
        let at = self.corners(f, &f[8])?;
        let (stroke, fill) = (stroke(&f[4], &f[5], &f[6]), ink(&f[9]));
        let words =
            Some(self.words(&f[10], &f[12], &f[11], &f[13], &f[14])).filter(|w| !w.text.is_empty());
        let words = words.map(|w| Words {
            wrap: f[15].str() == "auto",
            ..w
        });
        (stroke.is_some() || fill.is_some() || words.is_some()).then_some(Form::Box {
            at,
            stroke,
            fill,
            extend: extend(&f[7]),
            words,
        })
    }

    fn label(&self, f: &[V]) -> Option<Form> {
        let place = match f[4].str() {
            "abovebar" => Place::Above,
            "belowbar" => Place::Below,
            _ => Place::Value,
        };
        let (x, y) = (self.x(&f[0], &f[3]), f[1].f());
        let words = self.words(&f[2], &f[7], &f[8], &f[9], &V::Na);
        let ink = ink(&f[5]);
        let nothing = (ink.is_none() || f[6].str() == "none") && words.text.is_empty();
        let known = x.is_finite() && (y.is_finite() || place != Place::Value);
        (known && !nothing).then(|| Form::Label {
            x,
            y: if y.is_finite() { y } else { 0.0 },
            place,
            style: f[6].str().into(),
            ink,
            words,
            tip: f[10].str().into(),
        })
    }

    fn between(&self, f: &[V]) -> Option<Form> {
        let line = |v: &V| match v {
            V::Ref(id) if self.st.heap.is_live(*id) => match self.st.heap.get(*id) {
                Obj::Record(LINE, l) => Some((self.corners(l, &l[4])?, extend(&l[5]))),
                _ => None,
            },
            _ => None,
        };
        let ((a, way), (b, _)) = (line(&f[0])?, line(&f[1])?);
        Some(Form::Between {
            a,
            b,
            extend: way,
            ink: ink(&f[2])?,
        })
    }

    fn path(&self, f: &[V]) -> Option<Form> {
        let V::Ref(id) = f[0] else { return None };
        let Obj::List(points) = self.st.heap.get(id) else {
            return None;
        };
        let points: Vec<[f64; 2]> = points
            .iter()
            .map(|p| {
                let (x, y) = point(self.st, p, by_time(&f[3]));
                [self.x(&x, &f[3]), y.f()]
            })
            .filter(|p| p.iter().all(|x| x.is_finite()))
            .collect();
        (!points.is_empty()).then(|| Form::Path {
            points,
            stroke: stroke(&f[4], &f[7], &f[6]),
            fill: ink(&f[5]),
            curved: f[1].yes(),
            closed: f[2].yes(),
        })
    }

    fn table(&self, f: &[V]) -> Option<Form> {
        let V::Ref(cells) = f[8] else { return None };
        let Obj::List(cells) = self.st.heap.get(cells) else {
            return None;
        };
        let columns = f[1].i_or(0).max(1) as usize;
        let mut rows: Vec<Vec<Cell>> = cells
            .chunks(columns)
            .map(|r| r.iter().map(|c| self.cell(c)).collect())
            .collect();
        for r in 0..rows.len() {
            for c in 0..columns {
                let [wide, high] = rows[r][c].span.map(usize::from);
                for (y, row) in rows.iter_mut().enumerate().skip(r).take(high) {
                    for (x, cell) in row.iter_mut().enumerate().skip(c).take(wide) {
                        if (x, y) != (c, r) {
                            cell.span = [0, 0];
                        }
                    }
                }
            }
        }
        // Scripts often ask for more rows than they fill.
        let used = |cell: &Cell| cell.fill.is_some() || !cell.words.text.is_empty();
        rows.retain(|r| r.iter().any(used));
        let nothing = V::Na;
        (!rows.is_empty()).then(|| Form::Table {
            place: f[0].str().into(),
            fill: ink(&f[3]),
            frame: stroke(&f[4], &f[5], &nothing),
            lines: stroke(&f[6], &f[7], &nothing),
            rows,
        })
    }

    fn cell(&self, v: &V) -> Cell {
        let V::Ref(id) = v else {
            return Cell {
                span: [1, 1],
                ..Cell::default()
            };
        };
        let Obj::Record(CELL, f) = self.st.heap.get(*id) else {
            return Cell::default();
        };
        Cell {
            words: self.words(&f[0], &f[3], &f[6], &f[4], &f[5]),
            fill: ink(&f[7]),
            span: [&f[9], &f[10]].map(|n| n.i_or(1).clamp(1, 1000) as u16),
            width: f[1].f_or(0.0),
            height: f[2].f_or(0.0),
            tip: f[8].str().into(),
        }
    }
}

/// Everything that is on the chart, from back to front.
pub fn shapes(st: &St) -> Vec<Shape> {
    let mut out = Vec::new();
    if st.bars.is_empty() {
        return out;
    }
    let page = Page {
        st,
        span: st.env.clock.span.secs() as f64,
    };
    for (ty, output, _) in OUTPUTS {
        for id in st.heap.on_chart(ty) {
            let Obj::Record(_, f) = st.heap.get(*id) else {
                continue;
            };
            // An area goes where its first line is.
            let main = match (ty, &f[0]) {
                (FILL, V::Ref(line)) => st.heap.field(*line, 9).yes(),
                (FILL, _) => false,
                _ => f.last().is_some_and(V::yes),
            };
            let form = match ty {
                LINE => page.line(f),
                LABEL => page.label(f),
                BOX => page.rect(f),
                TABLE => page.table(f),
                FILL => page.between(f),
                _ => page.path(f),
            };
            out.extend(form.map(|form| Shape { output, main, form }));
        }
    }
    out
}

/// The functions that make drawings of a kind.
pub fn makers(ty: u32) -> Vec<Native> {
    let space = crate::heap::BUILT_IN[ty as usize].0;
    let sigs = crate::names::sigs(&format!("{space}.new"));
    sigs.iter().map(|s| s.native).collect()
}
