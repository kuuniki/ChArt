//! Lists, maps, matrices, records and drawings. A script holds them by number, so two variables can
//! share one. What the newest bar changed can be undone; what nobody holds any more is swept away.

use std::{collections::HashMap, sync::Arc};

use crate::{
    program::Limits,
    value::{V, equal},
};

// Record types that every script has, in this order. Scripts' own types follow.
pub const POINT: u32 = 0;
pub const LINE: u32 = 1;
pub const LABEL: u32 = 2;
pub const BOX: u32 = 3;
pub const TABLE: u32 = 4;
pub const FILL: u32 = 5;
pub const POLY: u32 = 6;
pub const CELL: u32 = 7;
pub const FIRST_OWN: u32 = 8;

/// Name and fields of the types above. Setters and getters find their field by these names.
pub const BUILT_IN: [(&str, &[&str]); FIRST_OWN as usize] = [
    ("chart.point", &["time", "index", "price"]),
    (
        "line",
        &[
            "x1", "y1", "x2", "y2", "xloc", "extend", "color", "style", "width", "main",
        ],
    ),
    (
        "label",
        &[
            "x",
            "y",
            "text",
            "xloc",
            "yloc",
            "color",
            "style",
            "textcolor",
            "size",
            "textalign",
            "tooltip",
            "main",
        ],
    ),
    (
        "box",
        &[
            "left",
            "top",
            "right",
            "bottom",
            "border_color",
            "border_width",
            "border_style",
            "extend",
            "xloc",
            "bgcolor",
            "text",
            "text_size",
            "text_color",
            "text_halign",
            "text_valign",
            "text_wrap",
            "main",
        ],
    ),
    (
        "table",
        &[
            "position",
            "columns",
            "rows",
            "bgcolor",
            "frame_color",
            "frame_width",
            "border_color",
            "border_width",
            "cells",
            "main",
        ],
    ),
    ("linefill", &["line1", "line2", "color"]),
    (
        "polyline",
        &[
            "points",
            "curved",
            "closed",
            "xloc",
            "line_color",
            "fill_color",
            "line_style",
            "line_width",
            "main",
        ],
    ),
    (
        "cell",
        &[
            "text",
            "width",
            "height",
            "text_color",
            "text_halign",
            "text_valign",
            "text_size",
            "bgcolor",
            "tooltip",
            "columns",
            "rows",
        ],
    ),
];

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Key {
    Int(i64),
    Bits(u64),
    Text(Arc<String>),
    Other(u64),
}

fn key(v: &V) -> Key {
    match v {
        V::Int(n) => Key::Int(*n),
        // 1.0 and 1 are the same key.
        V::Num(x) if x.fract() == 0.0 && x.abs() < 1e15 => Key::Int(*x as i64),
        V::Num(x) => Key::Bits(x.to_bits()),
        V::Text(s) => Key::Text(s.clone()),
        V::Bool(b) => Key::Other(u64::from(*b)),
        V::Color(c) => Key::Other(1 << 40 | u64::from(*c)),
        V::Item(e, i) => Key::Other(1 << 41 | u64::from(*e) << 16 | u64::from(*i)),
        V::Ref(r) => Key::Other(1 << 42 | u64::from(*r)),
        _ => Key::Other(u64::MAX),
    }
}

/// A map that remembers the order in which its keys came.
#[derive(Debug, Clone, Default)]
pub struct Dict {
    pub keys: Vec<V>,
    pub values: Vec<V>,
    places: HashMap<Key, usize>,
}

impl Dict {
    pub fn get(&self, k: &V) -> Option<&V> {
        self.places.get(&key(k)).map(|i| &self.values[*i])
    }

    pub fn put(&mut self, k: V, v: V) -> Option<V> {
        if let Some(i) = self.places.get(&key(&k)) {
            return Some(std::mem::replace(&mut self.values[*i], v));
        }
        self.places.insert(key(&k), self.keys.len());
        self.keys.push(k);
        self.values.push(v);
        None
    }

    pub fn remove(&mut self, k: &V) -> Option<V> {
        let i = self.places.remove(&key(k))?;
        self.keys.remove(i);
        for place in self.places.values_mut() {
            *place -= usize::from(*place > i);
        }
        Some(self.values.remove(i))
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[derive(Debug, Clone, Default)]
pub struct Grid {
    pub rows: usize,
    pub columns: usize,
    /// Row by row.
    pub cells: Vec<V>,
}

#[derive(Debug, Clone, Default)]
pub enum Obj {
    #[default]
    Free,
    List(Vec<V>),
    Dict(Dict),
    Grid(Grid),
    Record(u32, Vec<V>),
}

/// The kinds of drawings that are kept in order of age.
const KINDS: [u32; 6] = [LINE, LABEL, BOX, TABLE, FILL, POLY];

#[derive(Default)]
pub struct Heap {
    items: Vec<Obj>,
    /// The bar run in which an item was made or copied away for undoing.
    stamps: Vec<u32>,
    free: Vec<u32>,
    stamp: u32,
    undo: Vec<(u32, Obj)>,
    born: Vec<u32>,
    guarded: bool,
    /// What is on the chart, per kind, oldest first.
    live: [Vec<u32>; KINDS.len()],
    live_before: [Vec<u32>; KINDS.len()],
    limits: [usize; KINDS.len()],
    /// Items in use after the last sweep.
    settled: usize,
    /// Rises with every change to something drawn.
    pub drawn: u64,
}

/// Far more than a sane script keeps.
const MOST: usize = 2_000_000;

impl Heap {
    pub fn new(limits: Limits) -> Self {
        Self {
            limits: [
                limits.lines,
                limits.labels,
                limits.boxes,
                30,
                1000,
                limits.polylines,
            ],
            stamp: 1,
            ..Self::default()
        }
    }

    pub fn full(&self) -> bool {
        self.items.len() - self.free.len() > MOST
    }

    pub fn add(&mut self, obj: Obj) -> V {
        let id = if let Some(id) = self.free.pop() {
            self.items[id as usize] = obj;
            self.stamps[id as usize] = self.stamp;
            id
        } else {
            self.items.push(obj);
            self.stamps.push(self.stamp);
            (self.items.len() - 1) as u32
        };
        if self.guarded {
            self.born.push(id);
        }
        V::Ref(id)
    }

    pub fn list(&mut self, items: Vec<V>) -> V {
        self.add(Obj::List(items))
    }

    pub fn get(&self, id: u32) -> &Obj {
        &self.items[id as usize]
    }

    /// For writing. Keeps a copy when the bar may have to be undone.
    pub fn change(&mut self, id: u32) -> &mut Obj {
        let i = id as usize;
        if self.guarded && self.stamps[i] != self.stamp {
            self.stamps[i] = self.stamp;
            self.undo.push((id, self.items[i].clone()));
        }
        if matches!(self.items[i], Obj::Record(LINE..=CELL, _)) {
            self.drawn += 1;
        }
        &mut self.items[i]
    }

    pub fn field(&self, id: u32, at: usize) -> V {
        match self.get(id) {
            Obj::Record(_, fields) => fields.get(at).cloned().unwrap_or(V::Na),
            _ => V::Na,
        }
    }

    /// The namespace whose functions work on it.
    pub fn space(&self, id: u32) -> &'static str {
        match self.get(id) {
            Obj::List(_) => "array",
            Obj::Dict(_) => "map",
            Obj::Grid(_) => "matrix",
            Obj::Record(ty, _) if *ty < FIRST_OWN => BUILT_IN[*ty as usize].0,
            _ => "",
        }
    }

    fn kind(ty: u32) -> Option<usize> {
        KINDS.iter().position(|k| *k == ty)
    }

    /// Puts a drawing on the chart. When there are too many of its kind, one goes: the oldest that
    /// nobody sees, or else the oldest.
    pub fn draw(&mut self, ty: u32, fields: Vec<V>) -> V {
        let pair = (ty == FILL).then(|| [fields[0].clone(), fields[1].clone()]);
        let made = self.add(Obj::Record(ty, fields));
        if let (Some(k), V::Ref(id)) = (Self::kind(ty), &made) {
            if let Some([a, b]) = pair {
                // Two lines have one area between them.
                let same = |id: &u32| {
                    [(0, &a), (1, &b)]
                        .iter()
                        .all(|(i, v)| equal(&self.field(*id, *i), v))
                };
                if let Some(i) = self.live[k].iter().rposition(same) {
                    self.live[k].remove(i);
                }
            }
            if self.live[k].len() >= self.limits[k] {
                let i = self.live[k]
                    .iter()
                    .position(|id| self.unseen(ty, *id))
                    .unwrap_or(0);
                self.live[k].remove(i);
            }
            self.live[k].push(*id);
            self.drawn += 1;
        }
        made
    }

    fn unseen(&self, ty: u32, id: u32) -> bool {
        let Obj::Record(_, f) = self.get(id) else {
            return true;
        };
        let clear = |v: &V| !matches!(v, V::Color(c) if c & 0xff != 0);
        let nowhere = |n: usize| f[..n].iter().any(V::is_na);
        match ty {
            LINE => nowhere(4) || clear(&f[6]) && !self.borders(id),
            LABEL => nowhere(1) || (clear(&f[5]) || f[6].str() == "none") && f[2].str().is_empty(),
            BOX => nowhere(4) || clear(&f[4]) && clear(&f[9]) && f[10].str().is_empty(),
            _ => false,
        }
    }

    /// Whether an area ends at this line.
    fn borders(&self, line: u32) -> bool {
        let fills = &self.live[4];
        fills
            .iter()
            .any(|f| (0..2).any(|i| matches!(self.field(*f, i), V::Ref(id) if id == line)))
    }

    pub fn delete(&mut self, id: u32) {
        let Obj::Record(ty, _) = self.get(id) else {
            return;
        };
        if let Some(k) = Self::kind(*ty) {
            // The newest go first in most scripts.
            if let Some(i) = self.live[k].iter().rposition(|x| *x == id) {
                self.live[k].remove(i);
                self.drawn += 1;
            }
        }
    }

    pub fn is_live(&self, id: u32) -> bool {
        match self.get(id) {
            Obj::Record(ty, _) => Self::kind(*ty).is_some_and(|k| self.live[k].contains(&id)),
            _ => false,
        }
    }

    pub fn on_chart(&self, ty: u32) -> &[u32] {
        Self::kind(ty).map_or(&[], |k| &self.live[k])
    }

    // Undoing.

    pub fn begin(&mut self, guarded: bool) {
        self.undo.clear();
        self.born.clear();
        self.stamp += 1;
        self.guarded = guarded;
        if guarded {
            self.live_before.clone_from(&self.live);
        }
    }

    pub fn put_back(&mut self) {
        // Also when nothing was drawn: the picture before may have been another one.
        self.drawn += 1;
        for (id, obj) in self.undo.drain(..).rev() {
            self.items[id as usize] = obj;
        }
        for id in self.born.drain(..) {
            self.items[id as usize] = Obj::Free;
            self.free.push(id);
        }
        self.live.clone_from(&self.live_before);
        self.stamp += 1;
    }

    // Sweeping.

    pub fn crowded(&self) -> bool {
        self.items.len() - self.free.len() > 2 * self.settled + 5000
    }

    pub fn sweep<'a>(&mut self, roots: impl Iterator<Item = &'a V>) {
        let mut seen = vec![false; self.items.len()];
        let mut open: Vec<u32> = self.live.iter().flatten().copied().collect();
        roots.for_each(|v| reach(v, &mut open));
        while let Some(id) = open.pop() {
            if std::mem::replace(&mut seen[id as usize], true) {
                continue;
            }
            match &self.items[id as usize] {
                Obj::Free => {}
                Obj::List(items) | Obj::Record(_, items) => {
                    items.iter().for_each(|v| reach(v, &mut open))
                }
                Obj::Dict(d) => d.values.iter().for_each(|v| reach(v, &mut open)),
                Obj::Grid(g) => g.cells.iter().for_each(|v| reach(v, &mut open)),
            }
        }
        self.free.clear();
        for (i, seen) in seen.iter().enumerate().rev() {
            if !seen {
                self.items[i] = Obj::Free;
                self.free.push(i as u32);
            }
        }
        self.settled = self.items.len() - self.free.len();
        self.undo.clear();
        self.born.clear();
    }
}

fn reach(v: &V, open: &mut Vec<u32>) {
    match v {
        V::Ref(id) => open.push(*id),
        V::Tuple(items) => items.iter().for_each(|v| reach(v, open)),
        _ => {}
    }
}

/// A copy of `v` and everything it holds in another heap.
pub fn carry(v: &V, from: &Heap, to: &mut Heap, depth: usize) -> V {
    let many = |items: &[V], to: &mut Heap| {
        items
            .iter()
            .map(|x| carry(x, from, to, depth + 1))
            .collect::<Vec<_>>()
    };
    match v {
        V::Tuple(items) => V::Tuple(Arc::new(many(items, to))),
        V::Ref(_) if depth > 20 => V::Na,
        V::Ref(id) => {
            let copy = match from.get(*id) {
                Obj::Free => return V::Na,
                Obj::List(items) => Obj::List(many(items, to)),
                Obj::Record(ty, items) => Obj::Record(*ty, many(items, to)),
                Obj::Grid(g) => Obj::Grid(Grid {
                    cells: many(&g.cells, to),
                    ..*g
                }),
                Obj::Dict(d) => {
                    let mut copy = Dict::default();
                    for (k, v) in d.keys.iter().zip(&d.values) {
                        let v = carry(v, from, to, depth + 1);
                        copy.put(k.clone(), v);
                    }
                    Obj::Dict(copy)
                }
            };
            to.add(copy)
        }
        _ => v.clone(),
    }
}
