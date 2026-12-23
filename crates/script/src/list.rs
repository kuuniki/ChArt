//! `array.*`, `map.*` and `matrix.*`

use wickit_indicators::ta;

use crate::{
    heap::{Dict, Grid, Obj},
    names::Table,
    run::St,
    ta::{mode, percentile_linear, percentile_nearest, variance},
    text,
    value::{V, equal, rank},
};

const EMPTY: &[V] = &[];
/// As on TradingView.
const LONGEST: usize = 100_000;

fn items<'a>(st: &'a St, v: &V) -> &'a [V] {
    match v {
        V::Ref(id) => match st.heap.get(*id) {
            Obj::List(items) => items,
            Obj::Grid(g) => &g.cells,
            _ => EMPTY,
        },
        _ => EMPTY,
    }
}

fn change<T>(st: &mut St, v: &V, f: impl FnOnce(&mut Vec<V>) -> T) -> Option<T> {
    match v {
        V::Ref(id) => match st.heap.change(*id) {
            Obj::List(items) => {
                let made = f(items);
                items.truncate(LONGEST);
                Some(made)
            }
            _ => None,
        },
        _ => None,
    }
}

/// Below zero counts from the end.
fn place(i: &V, len: usize) -> Option<usize> {
    let i = i.i()?;
    let i = if i < 0 { i + len as i64 } else { i };
    usize::try_from(i).ok().filter(|i| *i < len)
}

fn outside(st: &mut St, what: &str, i: &V, len: usize) -> V {
    let i = text::show(st, i);
    st.note(&format!(
        "The script asked for item {i} of {what} that holds {len}."
    ));
    V::Na
}

/// The numbers in a list, without those that are missing.
fn numbers(st: &St, v: &V) -> Vec<f64> {
    items(st, v)
        .iter()
        .map(V::f)
        .filter(|x| !x.is_nan())
        .collect()
}

fn over(st: &St, v: &V, f: impl FnOnce(&[f64]) -> f64) -> V {
    let all = numbers(st, v);
    if all.is_empty() {
        V::Na
    } else {
        V::num(f(&all))
    }
}

/// Whole numbers stay whole.
fn like(st: &St, list: &V, x: V) -> V {
    match (items(st, list).first(), &x) {
        (Some(V::Int(_)), V::Num(n)) if n.fract() == 0.0 => V::Int(*n as i64),
        _ => x,
    }
}

fn nth(st: &St, a: &[V], high: bool) -> V {
    let mut all = numbers(st, &a[0]);
    all.sort_by(|x, y| if high { y.total_cmp(x) } else { x.total_cmp(y) });
    all.get(a[1].i_or(0).max(0) as usize)
        .map_or(V::Na, |x| like(st, &a[0], V::Num(*x)))
}

fn sorted(st: &St, v: &V) -> Vec<f64> {
    let mut all = numbers(st, v);
    all.sort_by(f64::total_cmp);
    all
}

/// The field to compare records by: its name or number, else the first.
fn field_of(st: &St, item: &V, name: &V) -> Option<usize> {
    let V::Ref(id) = item else { return None };
    let Obj::Record(ty, _) = st.heap.get(*id) else {
        return None;
    };
    match name {
        V::Text(name) => st.prog.records[*ty as usize]
            .fields
            .iter()
            .position(|(n, _)| **n == *name.as_str()),
        n => Some(n.i_or(0).max(0) as usize),
    }
}

fn sort_key(st: &St, v: &V, field: Option<usize>) -> V {
    match (v, field) {
        (V::Ref(id), Some(at)) => st.heap.field(*id, at),
        _ => v.clone(),
    }
}

fn order(st: &St, a: &[V]) -> Vec<usize> {
    let all = items(st, &a[0]);
    let field = all.first().and_then(|v| field_of(st, v, &a[2]));
    let keys: Vec<V> = all.iter().map(|v| sort_key(st, v, field)).collect();
    let down = a[1].str() == "descending";
    let mut order: Vec<usize> = (0..keys.len()).collect();
    order.sort_by(|x, y| {
        let (x, y) = (&keys[*x], &keys[*y]);
        if down && !x.is_na() && !y.is_na() {
            rank(y, x)
        } else {
            rank(x, y)
        }
    });
    order
}

/// Where `x` is in a sorted list, or where it would be: to the left (-1) or right (1) of it, or -1.
fn search(st: &St, a: &[V], side: i64) -> V {
    let all = items(st, &a[0]);
    let field = all.first().and_then(|v| field_of(st, v, &a[2]));
    let below = all.partition_point(|v| rank(&sort_key(st, v, field), &a[1]).is_lt());
    let upto = all.partition_point(|v| rank(&sort_key(st, v, field), &a[1]).is_le());
    let found = upto > below;
    V::Int(match side {
        0 if found => below as i64,
        0 => -1,
        // Between two items the left search gives the one before, the right search the one after.
        -1 if found => below as i64,
        -1 => below as i64 - 1,
        _ if found => upto as i64 - 1,
        _ => below as i64,
    })
}

fn covariance(x: &[V], y: &[V], biased: bool) -> f64 {
    let pairs: Vec<(f64, f64)> = x
        .iter()
        .zip(y)
        .map(|(a, b)| (a.f(), b.f()))
        .filter(|(a, b)| !(a + b).is_nan())
        .collect();
    let n = pairs.len() as f64;
    let (mx, my) = (
        pairs.iter().map(|p| p.0).sum::<f64>() / n,
        pairs.iter().map(|p| p.1).sum::<f64>() / n,
    );
    pairs.iter().map(|(a, b)| (a - mx) * (b - my)).sum::<f64>() / if biased { n } else { n - 1.0 }
}

fn new_list(st: &mut St, _: u32, a: &[V]) -> V {
    let n = a[0].i_or(0).clamp(0, LONGEST as i64) as usize;
    let first = if a[1].given() { a[1].clone() } else { V::Na };
    st.heap.list(vec![first; n])
}

/// The key and value at a place in a list, map, or matrix (whose rows come one by one).
pub fn entry(st: &mut St, id: u32, i: usize) -> Option<(V, V)> {
    match st.heap.get(id) {
        Obj::List(all) => all.get(i).map(|v| (V::Int(i as i64), v.clone())),
        Obj::Dict(d) => d.keys.get(i).map(|k| (k.clone(), d.values[i].clone())),
        Obj::Grid(g) => {
            let row = (i < g.rows).then(|| g.cells[i * g.columns..(i + 1) * g.columns].to_vec())?;
            let row = st.heap.list(row);
            Some((V::Int(i as i64), row))
        }
        _ => None,
    }
}

fn copy(st: &mut St, _: u32, a: &[V]) -> V {
    match &a[0] {
        V::Ref(id) => {
            let same = st.heap.get(*id).clone();
            st.heap.add(same)
        }
        _ => V::Na,
    }
}

// Maps.

fn dict<'a>(st: &'a St, v: &V) -> Option<&'a Dict> {
    match v {
        V::Ref(id) => match st.heap.get(*id) {
            Obj::Dict(d) => Some(d),
            _ => None,
        },
        _ => None,
    }
}

fn change_dict<T>(st: &mut St, v: &V, f: impl FnOnce(&mut Dict) -> T) -> Option<T> {
    match v {
        V::Ref(id) => match st.heap.change(*id) {
            Obj::Dict(d) => Some(f(d)),
            _ => None,
        },
        _ => None,
    }
}

// Matrices.

fn grid(st: &St, v: &V) -> Grid {
    match v {
        V::Ref(id) => match st.heap.get(*id) {
            Obj::Grid(g) => g.clone(),
            // A list counts as one column.
            Obj::List(items) => Grid {
                rows: items.len(),
                columns: 1,
                cells: items.clone(),
            },
            _ => Grid::default(),
        },
        _ => Grid::default(),
    }
}

fn change_grid<T>(st: &mut St, v: &V, f: impl FnOnce(&mut Grid) -> T) -> Option<T> {
    match v {
        V::Ref(id) => match st.heap.change(*id) {
            Obj::Grid(g) => Some(f(g)),
            _ => None,
        },
        _ => None,
    }
}

fn make(st: &mut St, rows: usize, columns: usize, f: impl Fn(usize, usize) -> V) -> V {
    let cells = (0..rows)
        .flat_map(|r| (0..columns).map(move |c| (r, c)))
        .map(|(r, c)| f(r, c))
        .collect();
    st.heap.add(Obj::Grid(Grid {
        rows,
        columns,
        cells,
    }))
}

fn at(g: &Grid, r: usize, c: usize) -> &V {
    &g.cells[r * g.columns + c]
}

/// As plain numbers, row by row.
fn plain(g: &Grid) -> Vec<Vec<f64>> {
    (0..g.rows)
        .map(|r| (0..g.columns).map(|c| at(g, r, c).f()).collect())
        .collect()
}

fn from_plain(st: &mut St, m: &[Vec<f64>]) -> V {
    let columns = m.first().map_or(0, Vec::len);
    make(st, m.len(), columns, |r, c| V::num(m[r][c]))
}

fn times(a: &[Vec<f64>], b: &[Vec<f64>]) -> Vec<Vec<f64>> {
    let columns = b.first().map_or(0, Vec::len);
    let cell = |row: &[f64], c: usize| row.iter().zip(b).map(|(x, r)| x * r[c]).sum();
    a.iter()
        .map(|row| (0..columns).map(|c| cell(row, c)).collect())
        .collect()
}

fn turned(a: &[Vec<f64>]) -> Vec<Vec<f64>> {
    (0..a.first().map_or(0, Vec::len))
        .map(|c| a.iter().map(|r| r[c]).collect())
        .collect()
}

/// Gauss-Jordan on `m`, doing the same to `side`. The answer is the determinant; `rank` counts pivots.
fn solve(m: &mut [Vec<f64>], side: &mut [Vec<f64>]) -> (f64, usize) {
    let n = m.len();
    let columns = m.first().map_or(0, Vec::len);
    let (mut det, mut row) = (1.0, 0);
    for c in 0..columns {
        let best = (row..n).max_by(|a, b| m[*a][c].abs().total_cmp(&m[*b][c].abs()));
        let Some(best) = best.filter(|r| m[*r][c].abs() > 1e-12) else {
            det = 0.0;
            continue;
        };
        if best != row {
            m.swap(best, row);
            if !side.is_empty() {
                side.swap(best, row);
            }
            det = -det;
        }
        let p = m[row][c];
        det *= p;
        m[row].iter_mut().for_each(|x| *x /= p);
        if let Some(s) = side.get_mut(row) {
            s.iter_mut().for_each(|x| *x /= p);
        }
        for r in 0..n {
            let by = m[r][c];
            if r == row || by == 0.0 {
                continue;
            }
            take(m, r, row, by);
            if !side.is_empty() {
                take(side, r, row, by);
            }
        }
        row += 1;
    }
    (det, row)
}

/// Takes `by` times one row off another.
fn take(m: &mut [Vec<f64>], from: usize, row: usize, by: f64) {
    let off = m[row].clone();
    m[from].iter_mut().zip(&off).for_each(|(x, y)| *x -= by * y);
}

fn inverse(m: &[Vec<f64>]) -> Option<Vec<Vec<f64>>> {
    let n = m.len();
    if m.iter().any(|r| r.len() != n) || n == 0 {
        return None;
    }
    let mut side: Vec<Vec<f64>> = (0..n)
        .map(|r| (0..n).map(|c| f64::from(u8::from(r == c))).collect())
        .collect();
    let (det, _) = solve(&mut m.to_vec(), &mut side);
    (det != 0.0).then_some(side)
}

fn cellwise(st: &mut St, a: &[V], f: impl Fn(f64, f64) -> f64) -> V {
    let g = grid(st, &a[0]);
    if matches!(a[1], V::Ref(_)) {
        let h = grid(st, &a[1]);
        if (h.rows, h.columns) != (g.rows, g.columns) {
            return st.fail("The two matrices differ in size");
        }
        make(st, g.rows, g.columns, |r, c| {
            V::num(f(at(&g, r, c).f(), at(&h, r, c).f()))
        })
    } else {
        let y = a[1].f();
        make(st, g.rows, g.columns, |r, c| V::num(f(at(&g, r, c).f(), y)))
    }
}

fn insert_line(st: &mut St, a: &[V], row: bool) -> V {
    let line = if a[2].given() {
        items(st, &a[2]).to_vec()
    } else {
        Vec::new()
    };
    let i = a[1].i();
    change_grid(st, &a[0], |g| {
        if g.rows == 0 || g.columns == 0 {
            (g.rows, g.columns) = if row {
                (0, line.len())
            } else {
                (line.len(), 0)
            };
            g.cells.clear();
        }
        let count = if row { g.rows } else { g.columns };
        let i = i.map_or(count, |i| (i.max(0) as usize).min(count));
        let get = |k: usize| line.get(k).cloned().unwrap_or(V::Na);
        if row {
            let new: Vec<V> = (0..g.columns).map(get).collect();
            g.cells.splice(i * g.columns..i * g.columns, new);
            g.rows += 1;
        } else {
            for r in (0..g.rows).rev() {
                g.cells.insert(r * g.columns + i, get(r));
            }
            g.columns += 1;
        }
    });
    V::Na
}

fn remove_line(st: &mut St, a: &[V], row: bool) -> V {
    let g = grid(st, &a[0]);
    let count = if row { g.rows } else { g.columns };
    let last = V::Int(count as i64 - 1);
    let Some(i) = place(if a[1].given() { &a[1] } else { &last }, count) else {
        return V::Na;
    };
    let line = if row { row_of(&g, i) } else { column_of(&g, i) };
    change_grid(st, &a[0], |g| {
        let columns = g.columns;
        if row {
            g.cells.drain(i * columns..(i + 1) * columns);
            g.rows -= 1;
        } else {
            let mut k = 0;
            g.cells.retain(|_| {
                k += 1;
                (k - 1) % columns != i
            });
            g.columns -= 1;
        }
    });
    st.heap.list(line)
}

fn row_of(g: &Grid, r: usize) -> Vec<V> {
    g.cells[r * g.columns..(r + 1) * g.columns].to_vec()
}

fn column_of(g: &Grid, c: usize) -> Vec<V> {
    (0..g.rows).map(|r| at(g, r, c).clone()).collect()
}

fn line_of(st: &mut St, a: &[V], row: bool) -> V {
    let g = grid(st, &a[0]);
    let count = if row { g.rows } else { g.columns };
    match place(&a[1], count) {
        Some(i) => {
            let line = if row { row_of(&g, i) } else { column_of(&g, i) };
            st.heap.list(line)
        }
        None => outside(st, "a matrix", &a[1], count),
    }
}

/// Whether every cell is as `want(row, column, value)` says.
fn all_cells(st: &St, a: &[V], square: bool, want: impl Fn(&Grid, usize, usize, f64) -> bool) -> V {
    let g = grid(st, &a[0]);
    let fits = !square || g.rows == g.columns;
    V::Bool(fits && (0..g.rows).all(|r| (0..g.columns).all(|c| want(&g, r, c, at(&g, r, c).f()))))
}

pub const TABLE: Table = &[
    // `copy()` of the script's own types.
    ("__copy(id):=0", copy),
    ("array.new(size?,initial_value?):[*]", new_list),
    ("array.new_float(size?,initial_value?):[f]", new_list),
    ("array.new_int(size?,initial_value?):[i]", new_list),
    ("array.new_bool(size?,initial_value?):[b]", new_list),
    ("array.new_string(size?,initial_value?):[s]", new_list),
    ("array.new_color(size?,initial_value?):[c]", new_list),
    ("array.new_line(size?,initial_value?):[line]", new_list),
    ("array.new_label(size?,initial_value?):[label]", new_list),
    ("array.new_box(size?,initial_value?):[box]", new_list),
    ("array.new_table(size?,initial_value?):[table]", new_list),
    (
        "array.new_linefill(size?,initial_value?):[linefill]",
        new_list,
    ),
    ("array.from(arg...):[+]", |st, _, a| {
        let all = a.iter().filter(|v| v.given()).cloned().collect();
        st.heap.list(all)
    }),
    ("array.size(id):i", |st, _, a| {
        V::Int(items(st, &a[0]).len() as i64)
    }),
    ("array.get(id,index):e0", |st, _, a| {
        let all = items(st, &a[0]);
        match place(&a[1], all.len()) {
            Some(i) => all[i].clone(),
            None => {
                let len = all.len();
                outside(st, "a list", &a[1], len)
            }
        }
    }),
    ("array.set(id,index,value):v", |st, _, a| {
        let len = items(st, &a[0]).len();
        match place(&a[1], len) {
            Some(i) => {
                change(st, &a[0], |all| all[i] = a[2].clone());
                V::Na
            }
            None => outside(st, "a list", &a[1], len),
        }
    }),
    ("array.push(id,value):v", |st, _, a| {
        change(st, &a[0], |all| all.push(a[1].clone()));
        V::Na
    }),
    ("array.unshift(id,value):v", |st, _, a| {
        change(st, &a[0], |all| all.insert(0, a[1].clone()));
        V::Na
    }),
    ("array.insert(id,index,value):v", |st, _, a| {
        let i = a[1].i_or(0);
        change(st, &a[0], |all| {
            let i = if i < 0 { i + all.len() as i64 } else { i };
            all.insert((i.max(0) as usize).min(all.len()), a[2].clone());
        });
        V::Na
    }),
    ("array.pop(id):e0", |st, _, a| {
        change(st, &a[0], Vec::pop).flatten().unwrap_or(V::Na)
    }),
    ("array.shift(id):e0", |st, _, a| {
        change(st, &a[0], |all| {
            if all.is_empty() { V::Na } else { all.remove(0) }
        })
        .unwrap_or(V::Na)
    }),
    ("array.remove(id,index):e0", |st, _, a| {
        let len = items(st, &a[0]).len();
        match place(&a[1], len) {
            Some(i) => change(st, &a[0], |all| all.remove(i)).unwrap_or(V::Na),
            None => outside(st, "a list", &a[1], len),
        }
    }),
    ("array.clear(id):v", |st, _, a| {
        change(st, &a[0], Vec::clear);
        V::Na
    }),
    ("array.first(id):e0", |st, _, a| {
        items(st, &a[0]).first().cloned().unwrap_or(V::Na)
    }),
    ("array.last(id):e0", |st, _, a| {
        items(st, &a[0]).last().cloned().unwrap_or(V::Na)
    }),
    ("array.copy(id):=0", copy),
    ("array.concat(id1,id2):=0", |st, _, a| {
        let more = items(st, &a[1]).to_vec();
        change(st, &a[0], |all| all.extend(more));
        a[0].clone()
    }),
    ("array.slice(id,index_from,index_to):=0", |st, _, a| {
        let all = items(st, &a[0]);
        let to = (a[2].i_or(0).max(0) as usize).min(all.len());
        let from = (a[1].i_or(0).max(0) as usize).min(to);
        let part = all[from..to].to_vec();
        st.heap.list(part)
    }),
    ("array.join(id,separator?):s", |st, _, a| {
        let parts: Vec<String> = items(st, &a[0]).iter().map(|v| text::show(st, v)).collect();
        V::text(parts.join(if a[1].given() { a[1].str() } else { "," }))
    }),
    ("array.reverse(id):v", |st, _, a| {
        change(st, &a[0], |all| all.reverse());
        V::Na
    }),
    ("array.sort(id,order?,sort_field?):v", |st, _, a| {
        let order = order(st, a);
        change(st, &a[0], |all| {
            *all = order.iter().map(|i| all[*i].clone()).collect()
        });
        V::Na
    }),
    (
        "array.sort_indices(id,order?,sort_field?):[i]",
        |st, _, a| {
            let order = order(st, a).into_iter().map(|i| V::Int(i as i64)).collect();
            st.heap.list(order)
        },
    ),
    ("array.includes(id,value):b", |st, _, a| {
        V::Bool(items(st, &a[0]).iter().any(|v| equal(v, &a[1])))
    }),
    ("array.indexof(id,value):i", |st, _, a| {
        V::Int(
            items(st, &a[0])
                .iter()
                .position(|v| equal(v, &a[1]))
                .map_or(-1, |i| i as i64),
        )
    }),
    ("array.lastindexof(id,value):i", |st, _, a| {
        V::Int(
            items(st, &a[0])
                .iter()
                .rposition(|v| equal(v, &a[1]))
                .map_or(-1, |i| i as i64),
        )
    }),
    ("array.binary_search(id,val,sort_field?):i", |st, _, a| {
        search(st, a, 0)
    }),
    (
        "array.binary_search_leftmost(id,val,sort_field?):i",
        |st, _, a| search(st, a, -1),
    ),
    (
        "array.binary_search_rightmost(id,val,sort_field?):i",
        |st, _, a| search(st, a, 1),
    ),
    (
        "array.fill(id,value,index_from?,index_to?):v",
        |st, _, a| {
            change(st, &a[0], |all| {
                let to = (a[3].i_or(i64::MAX).max(0) as usize).min(all.len());
                let from = (a[2].i_or(0).max(0) as usize).min(to);
                all[from..to].fill(a[1].clone());
            });
            V::Na
        },
    ),
    ("array.every(id):b", |st, _, a| {
        V::Bool(items(st, &a[0]).iter().all(V::yes))
    }),
    ("array.some(id):b", |st, _, a| {
        V::Bool(items(st, &a[0]).iter().any(V::yes))
    }),
    ("array.sum(id):e0", |st, _, a| {
        let made = over(st, &a[0], |x| x.iter().sum());
        like(st, &a[0], made)
    }),
    ("array.avg(id):f", |st, _, a| over(st, &a[0], ta::mean)),
    ("array.min(id,nth?):e0", |st, _, a| nth(st, a, false)),
    ("array.max(id,nth?):e0", |st, _, a| nth(st, a, true)),
    ("array.range(id):e0", |st, _, a| {
        let s = sorted(st, &a[0]);
        s.last()
            .map_or(V::Na, |top| like(st, &a[0], V::num(top - s[0])))
    }),
    ("array.median(id):e0", |st, _, a| {
        let s = sorted(st, &a[0]);
        if s.is_empty() {
            V::Na
        } else {
            V::num(percentile_linear(&s, 50.0))
        }
    }),
    ("array.mode(id):e0", |st, _, a| {
        let s = sorted(st, &a[0]);
        like(st, &a[0], V::num(mode(&s)))
    }),
    ("array.stdev(id,biased?):f", |st, _, a| {
        over(st, &a[0], |x| variance(x, a[1].yes_or(true)).sqrt())
    }),
    ("array.variance(id,biased?):f", |st, _, a| {
        over(st, &a[0], |x| variance(x, a[1].yes_or(true)))
    }),
    ("array.covariance(id1,id2,biased?):f", |st, _, a| {
        V::num(covariance(
            items(st, &a[0]),
            items(st, &a[1]),
            a[2].yes_or(true),
        ))
    }),
    (
        "array.percentile_linear_interpolation(id,percentage):f",
        |st, _, a| {
            let s = sorted(st, &a[0]);
            if s.is_empty() {
                V::Na
            } else {
                V::num(percentile_linear(&s, a[1].f()))
            }
        },
    ),
    (
        "array.percentile_nearest_rank(id,percentage):f",
        |st, _, a| {
            let s = sorted(st, &a[0]);
            if s.is_empty() {
                V::Na
            } else {
                V::num(percentile_nearest(&s, a[1].f()))
            }
        },
    ),
    ("array.percentrank(id,index):f", |st, _, a| {
        let all = items(st, &a[0]);
        let Some(i) = place(&a[1], all.len()) else {
            return V::Na;
        };
        let x = all[i].f();
        let below = all.iter().filter(|v| v.f() <= x).count() - 1;
        V::num(100.0 * below as f64 / (all.len() - 1) as f64)
    }),
    ("array.abs(id):=0", |st, _, a| {
        let all = items(st, &a[0]).iter().map(|v| match v {
            V::Int(n) => V::Int(n.wrapping_abs()),
            v => V::num(v.f().abs()),
        });
        let all = all.collect();
        st.heap.list(all)
    }),
    ("array.standardize(id):[f]", |st, _, a| {
        let all = numbers(st, &a[0]);
        let (mean, dev) = ta::mean_stdev(&all);
        let made = items(st, &a[0]).iter().map(|v| {
            V::num(if dev == 0.0 {
                1.0
            } else {
                (v.f() - mean) / dev
            })
        });
        let made = made.collect();
        st.heap.list(made)
    }),
    ("map.new():*", |st, _, _| {
        st.heap.add(Obj::Dict(Dict::default()))
    }),
    ("map.put(id,key,value):m1", |st, _, a| {
        change_dict(st, &a[0], |d| d.put(a[1].clone(), a[2].clone()))
            .flatten()
            .unwrap_or(V::Na)
    }),
    ("map.get(id,key):m1", |st, _, a| {
        dict(st, &a[0])
            .and_then(|d| d.get(&a[1]))
            .cloned()
            .unwrap_or(V::Na)
    }),
    ("map.contains(id,key):b", |st, _, a| {
        V::Bool(dict(st, &a[0]).is_some_and(|d| d.get(&a[1]).is_some()))
    }),
    ("map.remove(id,key):m1", |st, _, a| {
        change_dict(st, &a[0], |d| d.remove(&a[1]))
            .flatten()
            .unwrap_or(V::Na)
    }),
    ("map.keys(id):m0", |st, _, a| {
        let keys = dict(st, &a[0]).map(|d| d.keys.clone()).unwrap_or_default();
        st.heap.list(keys)
    }),
    ("map.values(id):[m1]", |st, _, a| {
        let values = dict(st, &a[0])
            .map(|d| d.values.clone())
            .unwrap_or_default();
        st.heap.list(values)
    }),
    ("map.size(id):i", |st, _, a| {
        V::Int(dict(st, &a[0]).map_or(0, |d| d.keys.len()) as i64)
    }),
    ("map.clear(id):v", |st, _, a| {
        change_dict(st, &a[0], Dict::clear);
        V::Na
    }),
    ("map.copy(id):=0", copy),
    ("map.put_all(id,id2):v", |st, _, a| {
        if let Some(more) = dict(st, &a[1]).cloned() {
            change_dict(st, &a[0], |d| {
                for (k, v) in more.keys.into_iter().zip(more.values) {
                    d.put(k, v);
                }
            });
        }
        V::Na
    }),
    (
        "matrix.new(rows?,columns?,initial_value?):{*}",
        |st, _, a| {
            let (rows, columns) = (
                a[0].i_or(0).clamp(0, 5000) as usize,
                a[1].i_or(0).clamp(0, 5000) as usize,
            );
            if rows * columns > LONGEST {
                return st.fail("The matrix is too large");
            }
            let first = if a[2].given() { a[2].clone() } else { V::Na };
            make(st, rows, columns, |_, _| first.clone())
        },
    ),
    ("matrix.get(id,row,column):e0", |st, _, a| {
        let V::Ref(id) = &a[0] else { return V::Na };
        let Obj::Grid(g) = st.heap.get(*id) else {
            return V::Na;
        };
        match (place(&a[1], g.rows), place(&a[2], g.columns)) {
            (Some(r), Some(c)) => at(g, r, c).clone(),
            _ => {
                let len = g.rows;
                outside(st, "a matrix", &a[1], len)
            }
        }
    }),
    ("matrix.set(id,row,column,value):v", |st, _, a| {
        change_grid(st, &a[0], |g| {
            if let (Some(r), Some(c)) = (place(&a[1], g.rows), place(&a[2], g.columns)) {
                g.cells[r * g.columns + c] = a[3].clone();
            }
        });
        V::Na
    }),
    ("matrix.rows(id):i", |st, _, a| {
        V::Int(grid(st, &a[0]).rows as i64)
    }),
    ("matrix.columns(id):i", |st, _, a| {
        V::Int(grid(st, &a[0]).columns as i64)
    }),
    ("matrix.elements_count(id):i", |st, _, a| {
        V::Int(items(st, &a[0]).len() as i64)
    }),
    ("matrix.add_row(id,row?,array_id?):v", |st, _, a| {
        insert_line(st, a, true)
    }),
    ("matrix.add_col(id,column?,array_id?):v", |st, _, a| {
        insert_line(st, a, false)
    }),
    ("matrix.remove_row(id,row?):[e0]", |st, _, a| {
        remove_line(st, a, true)
    }),
    ("matrix.remove_col(id,column?):[e0]", |st, _, a| {
        remove_line(st, a, false)
    }),
    ("matrix.row(id,row):[e0]", |st, _, a| line_of(st, a, true)),
    ("matrix.col(id,column):[e0]", |st, _, a| {
        line_of(st, a, false)
    }),
    ("matrix.copy(id):=0", copy),
    (
        "matrix.fill(id,value,from_row?,to_row?,from_column?,to_column?):v",
        |st, _, a| {
            change_grid(st, &a[0], |g| {
                let (r1, c1) = (a[3].i_or(i64::MAX) as usize, a[5].i_or(i64::MAX) as usize);
                for r in a[2].i_or(0).max(0) as usize..r1.min(g.rows) {
                    for c in a[4].i_or(0).max(0) as usize..c1.min(g.columns) {
                        g.cells[r * g.columns + c] = a[1].clone();
                    }
                }
            });
            V::Na
        },
    ),
    (
        "matrix.submatrix(id,from_row?,to_row?,from_column?,to_column?):=0",
        |st, _, a| {
            let g = grid(st, &a[0]);
            let clip =
                |v: &V, other: usize, most: usize| (v.i_or(other as i64).max(0) as usize).min(most);
            let (r0, r1) = (clip(&a[1], 0, g.rows), clip(&a[2], g.rows, g.rows));
            let (c0, c1) = (clip(&a[3], 0, g.columns), clip(&a[4], g.columns, g.columns));
            make(st, r1.saturating_sub(r0), c1.saturating_sub(c0), |r, c| {
                at(&g, r + r0, c + c0).clone()
            })
        },
    ),
    ("matrix.reshape(id,rows,columns):v", |st, _, a| {
        let (rows, columns) = (a[1].i_or(0).max(0) as usize, a[2].i_or(0).max(0) as usize);
        change_grid(st, &a[0], |g| {
            if rows * columns == g.cells.len() {
                (g.rows, g.columns) = (rows, columns);
            }
        });
        V::Na
    }),
    ("matrix.reverse(id):v", |st, _, a| {
        change_grid(st, &a[0], |g| g.cells.reverse());
        V::Na
    }),
    ("matrix.transpose(id):=0", |st, _, a| {
        let g = grid(st, &a[0]);
        make(st, g.columns, g.rows, |r, c| at(&g, c, r).clone())
    }),
    ("matrix.swap_rows(id,row1,row2):v", |st, _, a| {
        change_grid(st, &a[0], |g| {
            if let (Some(x), Some(y)) = (place(&a[1], g.rows), place(&a[2], g.rows)) {
                (0..g.columns).for_each(|c| g.cells.swap(x * g.columns + c, y * g.columns + c));
            }
        });
        V::Na
    }),
    ("matrix.swap_columns(id,column1,column2):v", |st, _, a| {
        change_grid(st, &a[0], |g| {
            if let (Some(x), Some(y)) = (place(&a[1], g.columns), place(&a[2], g.columns)) {
                (0..g.rows).for_each(|r| g.cells.swap(r * g.columns + x, r * g.columns + y));
            }
        });
        V::Na
    }),
    ("matrix.sort(id,column?,order?):v", |st, _, a| {
        let g = grid(st, &a[0]);
        let c = place(&V::Int(a[1].i_or(0)), g.columns).unwrap_or(0);
        let mut rows: Vec<Vec<V>> = (0..g.rows).map(|r| row_of(&g, r)).collect();
        let down = a[2].str() == "descending";
        rows.sort_by(|x, y| {
            if down {
                rank(&y[c], &x[c])
            } else {
                rank(&x[c], &y[c])
            }
        });
        change_grid(st, &a[0], |g| g.cells = rows.concat());
        V::Na
    }),
    ("matrix.concat(id1,id2):=0", |st, _, a| {
        let more = grid(st, &a[1]);
        change_grid(st, &a[0], |g| {
            if more.columns == g.columns {
                g.rows += more.rows;
                g.cells.extend(more.cells);
            }
        });
        a[0].clone()
    }),
    ("matrix.sum(id1,id2):{f}", |st, _, a| {
        cellwise(st, a, |x, y| x + y)
    }),
    ("matrix.diff(id1,id2):{f}", |st, _, a| {
        cellwise(st, a, |x, y| x - y)
    }),
    ("matrix.mult(id1,id2):{f}", |st, _, a| {
        let V::Ref(id) = &a[1] else {
            return cellwise(st, a, |x, y| x * y);
        };
        let list = matches!(st.heap.get(*id), Obj::List(_));
        let (g, h) = (grid(st, &a[0]), grid(st, &a[1]));
        if g.columns != h.rows {
            return st.fail("The two matrices do not fit together");
        }
        let made = times(&plain(&g), &plain(&h));
        if list {
            let line = made.iter().map(|r| V::num(r[0])).collect();
            return st.heap.list(line);
        }
        from_plain(st, &made)
    }),
    ("matrix.pow(id,power):{f}", |st, _, a| {
        let m = plain(&grid(st, &a[0]));
        let mut made: Vec<Vec<f64>> = (0..m.len())
            .map(|r| (0..m.len()).map(|c| f64::from(u8::from(r == c))).collect())
            .collect();
        for _ in 0..a[1].i_or(0).clamp(0, 1000) {
            made = times(&made, &m);
        }
        from_plain(st, &made)
    }),
    ("matrix.kron(id1,id2):{f}", |st, _, a| {
        let (g, h) = (grid(st, &a[0]), grid(st, &a[1]));
        make(st, g.rows * h.rows, g.columns * h.columns, |r, c| {
            V::num(at(&g, r / h.rows, c / h.columns).f() * at(&h, r % h.rows, c % h.columns).f())
        })
    }),
    ("matrix.det(id):f", |st, _, a| {
        V::num(solve(&mut plain(&grid(st, &a[0])), &mut []).0)
    }),
    ("matrix.rank(id):i", |st, _, a| {
        V::Int(solve(&mut plain(&grid(st, &a[0])), &mut []).1 as i64)
    }),
    ("matrix.trace(id):f", |st, _, a| {
        let g = grid(st, &a[0]);
        V::num((0..g.rows.min(g.columns)).map(|i| at(&g, i, i).f()).sum())
    }),
    ("matrix.inv(id):{f}", |st, _, a| {
        let made = inverse(&plain(&grid(st, &a[0])));
        made.map_or(V::Na, |m| from_plain(st, &m))
    }),
    ("matrix.pinv(id):{f}", |st, _, a| {
        let m = plain(&grid(st, &a[0]));
        let t = turned(&m);
        let made = inverse(&m)
            .or_else(|| inverse(&times(&t, &m)).map(|x| times(&x, &t)))
            .or_else(|| inverse(&times(&m, &t)).map(|x| times(&t, &x)));
        made.map_or(V::Na, |m| from_plain(st, &m))
    }),
    ("matrix.avg(id):f", |st, _, a| over(st, &a[0], ta::mean)),
    ("matrix.min(id):e0", |st, _, a| {
        nth(st, &[a[0].clone(), V::Void], false)
    }),
    ("matrix.max(id):e0", |st, _, a| {
        nth(st, &[a[0].clone(), V::Void], true)
    }),
    ("matrix.median(id):f", |st, _, a| {
        let s = sorted(st, &a[0]);
        if s.is_empty() {
            V::Na
        } else {
            V::num(percentile_linear(&s, 50.0))
        }
    }),
    ("matrix.mode(id):e0", |st, _, a| {
        V::num(mode(&sorted(st, &a[0])))
    }),
    ("matrix.is_square(id):b", |st, _, a| {
        all_cells(st, a, true, |_, _, _, _| true)
    }),
    ("matrix.is_zero(id):b", |st, _, a| {
        all_cells(st, a, false, |_, _, _, x| x == 0.0)
    }),
    ("matrix.is_binary(id):b", |st, _, a| {
        all_cells(st, a, false, |_, _, _, x| x == 0.0 || x == 1.0)
    }),
    ("matrix.is_identity(id):b", |st, _, a| {
        all_cells(st, a, true, |_, r, c, x| x == f64::from(u8::from(r == c)))
    }),
    ("matrix.is_diagonal(id):b", |st, _, a| {
        all_cells(st, a, true, |_, r, c, x| r == c || x == 0.0)
    }),
    ("matrix.is_antidiagonal(id):b", |st, _, a| {
        all_cells(st, a, true, |g, r, c, x| r + c + 1 == g.rows || x == 0.0)
    }),
    ("matrix.is_symmetric(id):b", |st, _, a| {
        all_cells(st, a, true, |g, r, c, x| at(g, c, r).f() == x)
    }),
    ("matrix.is_antisymmetric(id):b", |st, _, a| {
        all_cells(st, a, true, |g, r, c, x| at(g, c, r).f() == -x)
    }),
    ("matrix.is_triangular(id):b", |st, _, a| {
        let upper = all_cells(st, a, true, |_, r, c, x| r <= c || x == 0.0).yes();
        V::Bool(upper || all_cells(st, a, true, |_, r, c, x| r >= c || x == 0.0).yes())
    }),
    ("matrix.is_stochastic(id):b", |st, _, a| {
        let m = plain(&grid(st, &a[0]));
        V::Bool(
            m.iter()
                .all(|r| r.iter().all(|x| *x >= 0.0) && (r.iter().sum::<f64>() - 1.0).abs() < 1e-9),
        )
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrices_invert() {
        let m = vec![vec![4.0, 7.0], vec![2.0, 6.0]];
        let back = times(&m, &inverse(&m).unwrap());
        assert!(
            back.iter()
                .flatten()
                .zip([1.0, 0.0, 0.0, 1.0])
                .all(|(a, b)| (a - b).abs() < 1e-12)
        );
        assert!((solve(&mut m.clone(), &mut []).0 - 10.0).abs() < 1e-12);
        assert_eq!(inverse(&[vec![1.0, 2.0], vec![2.0, 4.0]]), None);
        assert_eq!(solve(&mut [vec![1.0, 2.0], vec![2.0, 4.0]], &mut []).1, 1);
    }
}
