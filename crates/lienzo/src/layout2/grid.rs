//! CSS Grid as grid_layout_algorithm.cc and grid_track_sizing_algorithm.cc size it:
//! tracks grouped into sets between item lines and repeaters, intrinsic sizes from
//! item contributions, MaximizeTracks with equal distribution, ExpandFlexibleTracks
//! (fr sizes in raw LayoutUnits with the fractional leftover carried along) and
//! StretchAutoTracks; items placed by auto-placement and aligned in their areas.

use super::flex::{Align, parse_align};
use super::tree::Kind;
use super::{Ctx, Frag, Lu, Sides, Space, borders, bp, len_lu, margins};
use crate::style::Position;
use crate::style::{GRID_FLOW_COLUMN, GRID_FLOW_DENSE, GridLine, Track};
use crate::value::{Len, Sizing};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Breadth {
    Fixed(Len),
    Auto,
    MinContent,
    MaxContent,
    Flex(f32),
    /// fit-content(limit), as a maximum
    FitContent(Len),
}

#[derive(Clone, Copy, Debug)]
struct TrackDef {
    min: Breadth,
    max: Breadth,
}

const AUTO: TrackDef = TrackDef {
    min: Breadth::Auto,
    max: Breadth::Auto,
};

fn breadth(t: &Track) -> Breadth {
    match t {
        Track::Px(v) => Breadth::Fixed(Len::Px(*v)),
        Track::Pct(p) => Breadth::Fixed(Len::Pct(*p)),
        Track::Calc(l) => Breadth::Fixed(*l),
        Track::Fr(f) => Breadth::Flex(*f),
        Track::MinContent => Breadth::MinContent,
        Track::MaxContent => Breadth::MaxContent,
        _ => Breadth::Auto,
    }
}

fn def_of(t: &Track) -> TrackDef {
    match t {
        Track::MinMax(a, b) => TrackDef {
            min: breadth(a),
            max: breadth(b),
        },
        Track::Fr(f) => TrackDef {
            min: Breadth::Auto,
            max: Breadth::Flex(*f),
        },
        Track::FitContent(l) => TrackDef {
            min: Breadth::Auto,
            max: Breadth::FitContent(*l),
        },
        other => {
            let b = breadth(other);
            TrackDef { min: b, max: b }
        }
    }
}

/// A track's size for counting auto repetitions: its maximum if that is fixed, else its
/// minimum if that is (CSS Grid 1 §7.2.3.2).
fn fixed_size(d: &TrackDef, basis: Option<Lu>) -> Option<Lu> {
    let fixed = |b: Breadth| match b {
        Breadth::Fixed(l) => len_lu(l, basis),
        _ => None,
    };
    let min = fixed(d.min);
    match fixed(d.max) {
        Some(m) => Some(m.max(min.unwrap_or(Lu(0)))),
        None => min,
    }
}

/// One axis of the explicit grid: tracks with the repeater each belongs to, the names
/// of each line, and the tracks of a repeat(auto-fit) that may collapse.
struct Explicit {
    tracks: Vec<(TrackDef, usize)>,
    names: Vec<Vec<String>>,
    fit: Option<(usize, usize)>,
}

/// Expands a track list. `space`: the content box size that auto repetitions fill, and
/// whether it is a minimum (then they fill at least it); `gap` between tracks.
fn explicit(list: &[Track], space: Option<(Lu, bool)>, gap: Lu) -> Explicit {
    // subgrid outside a grid behaves as none
    let list = if list.first() == Some(&Track::Subgrid) {
        &[][..]
    } else {
        list
    };
    let mut tracks = Vec::new();
    let mut names: Vec<Vec<String>> = vec![Vec::new()];
    let mut fit = None;
    // auto repetitions: how many fit
    let reps = list.iter().find_map(|t| match t {
        Track::AutoRepeat(_, inner) => Some(inner),
        _ => None,
    });
    let reps = reps.map_or(0, |inner| {
        let basis = space.map(|s| s.0);
        let fixed: Option<Vec<Lu>> = list
            .iter()
            .filter(|t| !matches!(t, Track::AutoRepeat(..) | Track::Names(_)))
            .flat_map(|t| match t {
                Track::Repeat(n, l) => l
                    .iter()
                    .filter(|t| !matches!(t, Track::Names(_)))
                    .cycle()
                    .take(*n as usize * l.iter().filter(|t| !matches!(t, Track::Names(_))).count())
                    .collect::<Vec<_>>(),
                t => vec![t],
            })
            .map(|t| fixed_size(&def_of(t), basis))
            .collect();
        let inner_fixed: Option<Vec<Lu>> = inner
            .iter()
            .filter(|t| !matches!(t, Track::Names(_)))
            .map(|t| fixed_size(&def_of(t), basis))
            .collect();
        match (space, fixed, inner_fixed) {
            (Some((avail, is_min)), Some(fixed), Some(inner_fixed)) => {
                let count = fixed.len() + inner_fixed.len();
                let used: Lu = fixed.iter().copied().sum::<Lu>()
                    + inner_fixed.iter().copied().sum::<Lu>()
                    + gap * (count as i32 - 1);
                let step: Lu =
                    inner_fixed.iter().copied().sum::<Lu>() + gap * inner_fixed.len() as i32;
                if step <= Lu(0) {
                    1
                } else if is_min {
                    // the fewest that reach the minimum
                    let mut n = 1;
                    while used + step * (n - 1) < avail && n < 10000 {
                        n += 1;
                    }
                    n as usize
                } else if used > avail {
                    1
                } else {
                    (1 + ((avail - used).0 as i64 / step.0 as i64) as usize).min(10000)
                }
            }
            _ => 1,
        }
    });
    fn push(
        list: &[Track],
        tracks: &mut Vec<(TrackDef, usize)>,
        names: &mut Vec<Vec<String>>,
        r: usize,
    ) {
        for t in list {
            match t {
                Track::Names(n) => names.last_mut().unwrap().extend(n.iter().cloned()),
                _ => {
                    tracks.push((def_of(t), r));
                    names.push(Vec::new());
                }
            }
        }
    }
    for (repeater, t) in list.iter().enumerate() {
        match t {
            Track::Names(n) => names.last_mut().unwrap().extend(n.iter().cloned()),
            Track::Repeat(n, inner) => {
                for _ in 0..*n {
                    push(inner, &mut tracks, &mut names, repeater);
                }
            }
            Track::AutoRepeat(f, inner) => {
                let a = tracks.len();
                for _ in 0..reps {
                    push(inner, &mut tracks, &mut names, repeater);
                }
                if *f {
                    fit = Some((a, tracks.len()));
                }
            }
            other => push(
                std::slice::from_ref(other),
                &mut tracks,
                &mut names,
                repeater,
            ),
        }
    }
    Explicit { tracks, names, fit }
}

/// What a subgrid takes from its parent grid in one axis: the sizes of the tracks it
/// spans, the parent's gap there and the names of the lines (CSS Grid 2 §9).
#[derive(Clone, Debug)]
pub(crate) struct SubAxis {
    sizes: Vec<Lu>,
    gap: Lu,
    names: Vec<Vec<String>>,
    /// the subgrid's own border and padding at the start and end of the axis
    edges: (Lu, Lu),
    /// the subgrid's own gap, when not normal
    own_gap: Option<Lu>,
}

/// A contribution to a span of tracks: (start, end) lines and the size.
pub(crate) type LineContrib = ((usize, usize), Lu);

#[derive(Clone, Debug, Default)]
pub(crate) struct Sub {
    cols: Option<SubAxis>,
    rows: Option<SubAxis>,
}

/// A subgridded axis's explicit grid: the parent's tracks as fixed sizes, less the
/// subgrid's own border and padding at its edges, and with half of any difference
/// between its gap and the parent's given to the tracks on each side of a gutter.
fn sub_explicit(a: &SubAxis, list: &[Track]) -> Explicit {
    let n = a.sizes.len();
    let half = match a.own_gap {
        Some(g) => (a.gap - g) / 2,
        None => Lu(0),
    };
    let tracks = a
        .sizes
        .iter()
        .enumerate()
        .map(|(i, &sz)| {
            let mut v = sz;
            if i == 0 {
                v -= a.edges.0;
            }
            if i + 1 == n {
                v -= a.edges.1;
            }
            let inner = (i > 0) as i32 + (i + 1 < n) as i32;
            v += half * inner;
            let l = Len::Px(v.clamp_negative_to_zero().to_f32());
            (
                TrackDef {
                    min: Breadth::Fixed(l),
                    max: Breadth::Fixed(l),
                },
                i,
            )
        })
        .collect();
    let mut names = a.names.clone();
    names.resize(n + 1, Vec::new());
    // subgrid [a] [b]: one list per line, from the first; repeat(auto-fill, …) repeats
    // its lists as many whole times as the lines left allow
    let fixed = list
        .iter()
        .skip(1)
        .filter(|t| matches!(t, Track::Names(_)))
        .count();
    let mut own: Vec<&Vec<String>> = Vec::new();
    for t in list.iter().skip(1) {
        match t {
            Track::Names(v) => own.push(v),
            Track::AutoRepeat(_, inner) if !inner.is_empty() => {
                let k = (n + 1).saturating_sub(fixed) / inner.len();
                for _ in 0..k {
                    own.extend(inner.iter().filter_map(|t| {
                        if let Track::Names(v) = t {
                            Some(v)
                        } else {
                            None
                        }
                    }));
                }
            }
            _ => {}
        }
    }
    for (line, v) in names.iter_mut().zip(own) {
        line.extend(v.iter().cloned());
    }
    Explicit {
        tracks,
        names,
        fit: None,
    }
}

struct GItem {
    node: usize,
    col: (usize, usize),
    row: (usize, usize),
}

/// The grid: items in their areas, and every track of each axis (implicit ones too)
/// with its repeater, lines counted from the first track.
struct Grid {
    items: Vec<GItem>,
    cols: Vec<(TrackDef, usize)>,
    rows: Vec<(TrackDef, usize)>,
    /// tracks of a repeat(auto-fit) that hold no item
    col_collapsed: Vec<bool>,
    row_collapsed: Vec<bool>,
    /// explicit grid line 1 of each axis, and the line names, for out-of-flow items
    shift: (usize, usize),
    names: (Vec<Vec<String>>, Vec<Vec<String>>),
}

/// A side of a placement in one axis: lines relative to the explicit grid's first line.
#[derive(Clone, Copy, Debug)]
enum Span {
    Lines(i32, i32),
    Auto(u32),
}

/// The line `l` (one side of an item) resolves to, given the other side `other` when it
/// is a definite line (CSS Grid 1 §8.3.1). None: auto, or a span from the other side.
fn named(names: &[Vec<String>], name: &str, n: i32) -> i32 {
    let lines: Vec<i32> = names
        .iter()
        .enumerate()
        .filter(|(_, v)| v.iter().any(|x| x == name))
        .map(|(i, _)| i as i32)
        .collect();
    let last = names.len() as i32 - 1;
    if n > 0 {
        match lines.get(n as usize - 1) {
            Some(&l) => l,
            // implicit lines all have the name
            None => last + n - lines.len() as i32,
        }
    } else {
        let k = (-n) as usize;
        if k <= lines.len() {
            lines[lines.len() - k]
        } else {
            -((k - lines.len()) as i32)
        }
    }
}

fn definite(names: &[Vec<String>], l: &GridLine, start: bool) -> Option<i32> {
    let last = names.len() as i32 - 1;
    match l {
        GridLine::Line(n, None) => Some(if *n > 0 { n - 1 } else { last + 1 + n }),
        GridLine::Line(n, Some(name)) => Some(named(names, name, *n)),
        GridLine::Name(name) => {
            let edge = format!("{name}-{}", if start { "start" } else { "end" });
            if names.iter().any(|v| v.contains(&edge)) {
                Some(named(names, &edge, 1))
            } else {
                Some(named(names, name, 1))
            }
        }
        _ => None,
    }
}

/// A span searched from a definite line `from`, forwards or backwards.
fn span_from(
    names: &[Vec<String>],
    from: i32,
    n: u32,
    name: &Option<String>,
    forward: bool,
) -> i32 {
    let Some(name) = name else {
        return if forward {
            from + n as i32
        } else {
            from - n as i32
        };
    };
    let last = names.len() as i32 - 1;
    let has = |l: i32| l >= 0 && l <= last && names[l as usize].iter().any(|x| x == name);
    let mut left = n;
    let mut l = from;
    loop {
        l += if forward { 1 } else { -1 };
        // lines outside the explicit grid all have the name
        if has(l) || l > last || l < 0 {
            left -= 1;
            if left == 0 {
                return l;
            }
        }
    }
}

fn resolve(names: &[Vec<String>], s: &GridLine, e: &GridLine) -> Span {
    let (a, b) = (definite(names, s, true), definite(names, e, false));
    let (a, b) = match (a, b) {
        (Some(a), Some(b)) => (a, b),
        (Some(a), None) => match e {
            GridLine::Span(n, name) => (a, span_from(names, a, *n, name, true)),
            _ => (a, a + 1),
        },
        (None, Some(b)) => match s {
            GridLine::Span(n, name) => (span_from(names, b, *n, name, false), b),
            _ => (b - 1, b),
        },
        (None, None) => {
            // a named span with no definite side spans one track
            let span = |l: &GridLine| match l {
                GridLine::Span(n, None) => *n,
                _ => 1,
            };
            let n = if matches!(s, GridLine::Span(..)) {
                span(s)
            } else {
                span(e)
            };
            return Span::Auto(n.max(1));
        }
    };
    match a.cmp(&b) {
        std::cmp::Ordering::Less => Span::Lines(a, b),
        std::cmp::Ordering::Greater => Span::Lines(b, a),
        std::cmp::Ordering::Equal => Span::Lines(a, a + 1),
    }
}

/// Line names with the implicit `<area>-start` / `<area>-end` names of
/// grid-template-areas (`rows`: the row axis).
fn area_names(names: &mut Vec<Vec<String>>, areas: &[Vec<String>], rows: bool) {
    let mut done = std::collections::HashSet::new();
    for (r, row) in areas.iter().enumerate() {
        for (c, a) in row.iter().enumerate() {
            if a == "." || !done.insert(a.clone()) {
                continue;
            }
            let (mut lo, mut hi) = (usize::MAX, 0);
            for (r2, row2) in areas.iter().enumerate() {
                for (c2, a2) in row2.iter().enumerate() {
                    if a2 == a {
                        let i = if rows { r2 } else { c2 };
                        lo = lo.min(i);
                        hi = hi.max(i + 1);
                    }
                }
            }
            let _ = (r, c);
            while names.len() <= hi {
                names.push(Vec::new());
            }
            names[lo].push(format!("{a}-start"));
            names[hi].push(format!("{a}-end"));
        }
    }
}

/// Builds the grid of container `n`: the explicit grid at the given content box sizes
/// (`Some((size, is_min))`), the items placed (CSS Grid 1 §8.5), the implicit tracks.
fn build_grid(
    ctx: &Ctx,
    n: usize,
    inline: Option<(Lu, bool)>,
    block: Option<(Lu, bool)>,
    gaps: (Lu, Lu),
) -> Grid {
    let s = ctx.style(n);
    let sub = ctx.subgrid.get(&n);
    let (sub_c, sub_r) = (
        sub.and_then(|x| x.cols.as_ref()),
        sub.and_then(|x| x.rows.as_ref()),
    );
    let mut ec = match sub_c {
        Some(a) => sub_explicit(a, &s.grid_template_columns),
        None => explicit(&s.grid_template_columns, inline, gaps.1),
    };
    let mut er = match sub_r {
        Some(a) => sub_explicit(a, &s.grid_template_rows),
        None => explicit(&s.grid_template_rows, block, gaps.0),
    };
    if let Some(a) = &s.grid_areas {
        area_names(&mut ec.names, a, false);
        area_names(&mut er.names, a, true);
    }
    // the explicit grid spans the track lists and the areas
    let (ncols, nrows) = (ec.names.len() - 1, er.names.len() - 1);
    let mut kids: Vec<usize> = ctx.in_flow(n).collect();
    kids.sort_by_key(|&c| ctx.style(c).order);
    let auto = [
        GridLine::Auto,
        GridLine::Auto,
        GridLine::Auto,
        GridLine::Auto,
    ];
    let spans: Vec<(Span, Span)> = kids
        .iter()
        .map(|&c| {
            let l = ctx.style(c).grid_lines.as_deref().unwrap_or(&auto);
            // a subgridded axis has no implicit tracks: lines clamp into it
            let clamp = |sp: Span, n: usize, on: bool| match (sp, on) {
                (Span::Lines(a, b), true) => {
                    let a = a.clamp(0, n.saturating_sub(1) as i32);
                    Span::Lines(a, b.clamp(a + 1, (n as i32).max(a + 1)))
                }
                (Span::Auto(k), true) => Span::Auto(k.min(n.max(1) as u32)),
                (sp, false) => sp,
            };
            (
                clamp(
                    resolve(&er.names, &l[0], &l[2]),
                    er.tracks.len(),
                    sub_r.is_some(),
                ),
                clamp(
                    resolve(&ec.names, &l[1], &l[3]),
                    ec.tracks.len(),
                    sub_c.is_some(),
                ),
            )
        })
        .collect();
    // implicit tracks before the explicit grid
    let lo = |f: fn(&(Span, Span)) -> Span| {
        spans
            .iter()
            .filter_map(|x| match f(x) {
                Span::Lines(a, _) => Some(a),
                _ => None,
            })
            .min()
            .unwrap_or(0)
            .min(0)
    };
    let (row0, col0) = ((-lo(|x| x.0)) as usize, (-lo(|x| x.1)) as usize);
    let column_flow = s.grid_auto_flow & GRID_FLOW_COLUMN != 0;
    let dense = s.grid_auto_flow & GRID_FLOW_DENSE != 0;
    // in the flow's terms: `a` is the axis the cursor walks along (columns for row flow)
    let (a0, b0, na) = if column_flow {
        (row0, col0, nrows)
    } else {
        (col0, row0, ncols)
    };
    let to_ab = |sp: &(Span, Span)| {
        if column_flow {
            (sp.0, sp.1)
        } else {
            (sp.1, sp.0)
        }
    };
    let abs = |sp: Span, z: usize| match sp {
        Span::Lines(x, y) => Ok(((x + z as i32) as usize, (y + z as i32) as usize)),
        Span::Auto(n) => Err(n as usize),
    };
    let mut a_count = a0 + na;
    for sp in &spans {
        let (a, _) = to_ab(sp);
        match abs(a, a0) {
            Ok((_, y)) => a_count = a_count.max(y),
            Err(span) => a_count = a_count.max(span),
        }
    }
    let mut occ: Vec<Vec<bool>> = Vec::new();
    let fits = |occ: &Vec<Vec<bool>>, b: usize, a: usize, bs: usize, as_: usize| -> bool {
        (b..b + bs).all(|bb| {
            (a..a + as_).all(|aa| {
                !occ.get(bb)
                    .and_then(|r| r.get(aa))
                    .copied()
                    .unwrap_or(false)
            })
        })
    };
    let mark = |occ: &mut Vec<Vec<bool>>, b: usize, a: usize, bs: usize, as_: usize| {
        while occ.len() < b + bs {
            occ.push(Vec::new());
        }
        for row in &mut occ[b..b + bs] {
            if row.len() < a + as_ {
                row.resize(a + as_, false);
            }
            row[a..a + as_].iter_mut().for_each(|x| *x = true);
        }
    };
    type Area = ((usize, usize), (usize, usize));
    let mut placed: Vec<Option<Area>> = vec![None; kids.len()];
    // 1. definite in both axes
    for (i, sp) in spans.iter().enumerate() {
        let (a, b) = to_ab(sp);
        if let (Ok(a), Ok(b)) = (abs(a, a0), abs(b, b0)) {
            mark(&mut occ, b.0, a.0, b.1 - b.0, a.1 - a.0);
            placed[i] = Some((a, b));
        }
    }
    // 2. locked to a row (row flow): definite in b, auto in a
    let mut row_cursor: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
    for (i, sp) in spans.iter().enumerate() {
        let (a, b) = to_ab(sp);
        if let (Err(span), Ok(b)) = (abs(a, a0), abs(b, b0)) {
            let mut x = if dense {
                0
            } else {
                row_cursor.get(&b.0).copied().unwrap_or(0)
            };
            while !fits(&occ, b.0, x, b.1 - b.0, span) {
                x += 1;
            }
            mark(&mut occ, b.0, x, b.1 - b.0, span);
            a_count = a_count.max(x + span);
            row_cursor.insert(b.0, x + span);
            placed[i] = Some(((x, x + span), b));
        }
    }
    // 4. the rest, with the auto-placement cursor
    let (mut cb, mut ca) = (0usize, 0usize);
    for (i, sp) in spans.iter().enumerate() {
        if placed[i].is_some() {
            continue;
        }
        let (a, b) = to_ab(sp);
        let bspan = match abs(b, b0) {
            Err(n) => n,
            Ok(_) => unreachable!(),
        };
        let (pa, pb) = match abs(a, a0) {
            Ok(a) => {
                let w = a.1 - a.0;
                if dense {
                    cb = 0;
                } else if a.0 < ca {
                    cb += 1;
                }
                ca = a.0;
                while !fits(&occ, cb, a.0, bspan, w) {
                    cb += 1;
                }
                (a, (cb, cb + bspan))
            }
            Err(w) => {
                if dense {
                    cb = 0;
                    ca = 0;
                }
                loop {
                    if ca + w > a_count {
                        ca = 0;
                        cb += 1;
                        continue;
                    }
                    if fits(&occ, cb, ca, bspan, w) {
                        break;
                    }
                    ca += 1;
                }
                ((ca, ca + w), (cb, cb + bspan))
            }
        };
        mark(&mut occ, pb.0, pa.0, pb.1 - pb.0, pa.1 - pa.0);
        if !dense {
            ca = pa.0;
        }
        placed[i] = Some((pa, pb));
    }
    let items: Vec<GItem> = kids
        .iter()
        .zip(placed)
        .map(|(&node, p)| {
            let (a, b) = p.unwrap();
            let (col, row) = if column_flow { (b, a) } else { (a, b) };
            GItem { node, col, row }
        })
        .collect();
    // items auto-placed past a subgridded axis's end stay in its last track
    let mut items = items;
    for it in &mut items {
        let fit = |l: &mut (usize, usize), n: usize| {
            if l.1 > n && n > 0 {
                let span = (l.1 - l.0).min(n);
                *l = (n - span, n);
            }
        };
        if sub_c.is_some() {
            fit(&mut it.col, ncols);
        }
        if sub_r.is_some() {
            fit(&mut it.row, nrows);
        }
    }
    let ncols_all = items
        .iter()
        .map(|i| i.col.1)
        .max()
        .unwrap_or(0)
        .max(col0 + ncols);
    let nrows_all = items
        .iter()
        .map(|i| i.row.1)
        .max()
        .unwrap_or(0)
        .max(row0 + nrows);
    let tracks =
        |e: &Explicit, auto_list: &[Track], z: usize, total: usize| -> Vec<(TrackDef, usize)> {
            let autos: Vec<TrackDef> = if auto_list.is_empty() {
                vec![AUTO]
            } else {
                auto_list.iter().map(def_of).collect()
            };
            let k = autos.len() as i64;
            let reps = e.tracks.last().map_or(0, |t| t.1 + 1);
            (0..total)
                .map(|i| {
                    let x = i as i64 - z as i64;
                    if x >= 0 && (x as usize) < e.tracks.len() {
                        e.tracks[x as usize]
                    } else {
                        // implicit tracks repeat grid-auto-*, outward from the explicit grid
                        let rel = if x < 0 { x } else { x - e.tracks.len() as i64 };
                        (autos[rel.rem_euclid(k) as usize], reps + i)
                    }
                })
                .collect()
        };
    let cols = tracks(&ec, &s.grid_auto_columns, col0, ncols_all);
    let rows = tracks(&er, &s.grid_auto_rows, row0, nrows_all);
    let collapsed = |fit: Option<(usize, usize)>,
                     z: usize,
                     total: usize,
                     used: &dyn Fn(usize) -> bool|
     -> Vec<bool> {
        (0..total)
            .map(|i| fit.is_some_and(|(a, b)| i >= a + z && i < b + z && !used(i)))
            .collect()
    };
    let col_collapsed = collapsed(ec.fit, col0, ncols_all, &|t| {
        items.iter().any(|it| it.col.0 <= t && t < it.col.1)
    });
    let row_collapsed = collapsed(er.fit, row0, nrows_all, &|t| {
        items.iter().any(|it| it.row.0 <= t && t < it.row.1)
    });
    Grid {
        items,
        cols,
        rows,
        col_collapsed,
        row_collapsed,
        shift: (col0, row0),
        names: (ec.names, er.names),
    }
}

struct Set {
    def: TrackDef,
    count: usize,
    base: Lu,
    growth: Option<Lu>,
    incurred: Lu,
    /// an empty repeat(auto-fit) track: no size and no gutters
    collapsed: bool,
}

impl Set {
    fn is_flex(&self) -> bool {
        matches!(self.def.max, Breadth::Flex(_))
    }
    fn flex_factor(&self) -> f32 {
        match self.def.max {
            Breadth::Flex(f) => f * self.count as f32,
            _ => 0.,
        }
    }
    fn min_intrinsic(&self) -> bool {
        matches!(
            self.def.min,
            Breadth::Auto | Breadth::MinContent | Breadth::MaxContent
        )
    }
    fn max_intrinsic(&self) -> bool {
        matches!(
            self.def.max,
            Breadth::Auto | Breadth::MinContent | Breadth::MaxContent | Breadth::FitContent(_)
        )
    }
    /// A growth limit, clamped by a fit-content() argument.
    fn clamp_growth(&self, g: Lu, basis: Option<Lu>) -> Lu {
        match self.def.max {
            Breadth::FitContent(l) => match len_lu(l, basis) {
                Some(l) => g.min(l.max(self.base)),
                None => g,
            },
            _ => g,
        }
    }
}

/// Sets: tracks between consecutive boundaries (item lines and repeater edges).
fn build_sets(
    defs: &[(TrackDef, usize)],
    collapsed: &[bool],
    items: &[(usize, usize)],
    available: Option<Lu>,
) -> (Vec<Set>, Vec<usize>) {
    let total = defs.len();
    let mut bounds = vec![0, total];
    for &(a, b) in items {
        bounds.push(a);
        bounds.push(b);
    }
    let mut prev_rep = usize::MAX;
    for (i, (_, r)) in defs.iter().enumerate() {
        if *r != prev_rep {
            bounds.push(i);
            prev_rep = *r;
        }
        if collapsed.get(i).copied().unwrap_or(false) {
            bounds.push(i);
            bounds.push(i + 1);
        }
    }
    bounds.sort();
    bounds.dedup();
    let mut sets = Vec::new();
    // line index → set index at that line
    let mut line_set = vec![0usize; total + 1];
    for w in bounds.windows(2) {
        let (a, b) = (w[0], w[1]);
        for l in a..b {
            line_set[l] = sets.len();
        }
        let mut def = defs.get(a).map(|d| d.0).unwrap_or(AUTO);
        let gone = collapsed.get(a).copied().unwrap_or(false);
        if gone {
            def = TrackDef {
                min: Breadth::Fixed(Len::Px(0.)),
                max: Breadth::Fixed(Len::Px(0.)),
            };
        }
        // percentages against an indefinite size behave as auto
        if available.is_none() {
            let indefinite =
                |b: Breadth| matches!(b, Breadth::Fixed(l) if len_lu(l, None).is_none());
            if indefinite(def.min) {
                def.min = Breadth::Auto;
            }
            if indefinite(def.max) {
                def.max = Breadth::Auto;
            }
            if matches!(def.max, Breadth::FitContent(l) if len_lu(l, None).is_none()) {
                def.max = Breadth::MaxContent;
            }
        }
        if matches!(def.min, Breadth::Flex(_)) {
            def.min = Breadth::Auto;
        }
        sets.push(Set {
            def,
            count: b - a,
            base: Lu(0),
            growth: None,
            incurred: Lu(0),
            collapsed: gone,
        });
    }
    line_set[total] = sets.len();
    (sets, line_set)
}

#[derive(Clone, Copy, PartialEq)]
enum Constraint {
    Layout,
    MinContent,
    MaxContent,
}

/// An item's contributions in one axis: (intrinsic minimum, min-content, max-content),
/// margins included.
type Contrib = (Lu, Lu, Lu);

fn total_size(sets: &[Set], gutter: Lu) -> Lu {
    let tracks: usize = sets.iter().filter(|s| !s.collapsed).map(|s| s.count).sum();
    if tracks == 0 {
        return Lu(0);
    }
    sets.iter().map(|s| s.base).sum::<Lu>() + gutter * (tracks as i32 - 1)
}

/// DistributeExtraSpaceToSetsEqually for free space (growth potential = limit − base),
/// optionally beyond the limits.
fn distribute_free(sets: &mut [Set], idx: &[usize], extra: Option<Lu>, beyond: bool) {
    let potential = |s: &Set| -> Lu { s.growth.unwrap_or(s.base) - s.base };
    let Some(mut extra) = extra else {
        for &i in idx {
            sets[i].incurred = potential(&sets[i]);
        }
        return;
    };
    let mut order: Vec<usize> = idx.to_vec();
    let mut growable = 0usize;
    for &i in &order {
        sets[i].incurred = Lu(0);
        if potential(&sets[i]) != Lu(0) {
            growable += sets[i].count;
        }
    }
    order.sort_by_key(|&i| potential(&sets[i]));
    let share =
        |sets: &mut [Set], i: usize, pot: Option<Lu>, growable: &mut usize, extra: &mut Lu| -> Lu {
            if pot == Some(Lu(0)) {
                return Lu(0);
            }
            let mut count = sets[i].count;
            let s = if count == *growable {
                count = *growable;
                *extra
            } else {
                Lu((extra.0 as i64 * count as i64 / *growable as i64) as i32)
            };
            let s = match pot {
                Some(p) => s.min(p),
                None => s,
            };
            *growable -= count;
            *extra -= s;
            s
        };
    for &i in &order {
        if growable == 0 {
            break;
        }
        let p = potential(&sets[i]);
        sets[i].incurred = share(sets, i, Some(p), &mut growable, &mut extra);
    }
    if beyond && extra != Lu(0) {
        growable = idx.iter().map(|&i| sets[i].count).sum();
        for &i in &order {
            if growable == 0 {
                break;
            }
            let s = share(sets, i, None, &mut growable, &mut extra);
            sets[i].incurred += s;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn size_tracks(
    sets: &mut [Set],
    gutter: Lu,
    available: Option<Lu>,
    constraint: Constraint,
    spans: &[(usize, usize)],
    contribs: &[Contrib],
    stretch: bool,
) {
    // 1. initialize
    for s in sets.iter_mut() {
        let fixed = |b: Breadth| match b {
            Breadth::Fixed(l) => len_lu(l, available),
            _ => None,
        };
        s.base = fixed(s.def.min)
            .map(|v| v * s.count as i32)
            .unwrap_or(Lu(0));
        s.growth = fixed(s.def.max).map(|v| (v * s.count as i32).max(s.base));
    }
    // 2. intrinsic sizes: non-spanning items not crossing flexible tracks
    let crosses_flex = |sets: &[Set], (a, b): (usize, usize)| (a..b).any(|i| sets[i].is_flex());
    let span_tracks =
        |sets: &[Set], (a, b): (usize, usize)| (a..b).map(|i| sets[i].count).sum::<usize>();
    for (k, &sp) in spans.iter().enumerate() {
        if sp.1 - sp.0 != 1 || span_tracks(sets, sp) != 1 || crosses_flex(sets, sp) {
            continue;
        }
        let (imin, mn, mx) = contribs[k];
        let s = &mut sets[sp.0];
        let under_max = constraint == Constraint::MaxContent;
        match s.def.min {
            Breadth::Auto => s.base = s.base.max(if under_max { mx } else { imin }),
            Breadth::MinContent => s.base = s.base.max(mn),
            Breadth::MaxContent => s.base = s.base.max(mx),
            _ => {}
        }
        if s.max_intrinsic() {
            let c = if s.def.max == Breadth::MinContent {
                mn
            } else {
                mx
            };
            let g = s.growth.map_or(c, |g| g.max(c));
            s.growth = Some(s.clamp_growth(g, available));
        }
    }
    for s in sets.iter_mut() {
        if let Some(g) = s.growth
            && g < s.base
        {
            s.growth = Some(s.base);
        }
    }
    // spanning items over non-flexible intrinsic tracks: grow base sizes equally
    for (k, &sp) in spans.iter().enumerate() {
        if span_tracks(sets, sp) <= 1 || crosses_flex(sets, sp) {
            continue;
        }
        let (imin, _, mx) = contribs[k];
        let idx: Vec<usize> = (sp.0..sp.1).filter(|&i| sets[i].min_intrinsic()).collect();
        if idx.is_empty() {
            continue;
        }
        let spanned: Lu = (sp.0..sp.1).map(|i| sets[i].base).sum::<Lu>()
            + gutter * (span_tracks(sets, sp) as i32 - 1);
        let extra = imin - spanned;
        if extra > Lu(0) {
            let each = extra / idx.len() as i32;
            let mut rest = extra;
            for (j, &i) in idx.iter().enumerate() {
                let add = if j + 1 == idx.len() { rest } else { each };
                sets[i].base += add;
                rest -= add;
            }
        }
        let gl: Lu = (sp.0..sp.1)
            .map(|i| sets[i].growth.unwrap_or(sets[i].base))
            .sum::<Lu>()
            + gutter * (span_tracks(sets, sp) as i32 - 1);
        if mx > gl {
            let infinite: Vec<usize> = idx
                .iter()
                .copied()
                .filter(|&i| sets[i].max_intrinsic())
                .collect();
            if !infinite.is_empty() {
                let extra = mx - gl;
                let each = extra / infinite.len() as i32;
                for &i in &infinite {
                    let g = sets[i].growth.unwrap_or(sets[i].base);
                    sets[i].growth = Some(sets[i].clamp_growth(g + each, available));
                }
            }
        }
        for s in sets.iter_mut() {
            if let Some(g) = s.growth
                && g < s.base
            {
                s.growth = Some(s.base);
            }
        }
    }
    // items crossing flexible tracks: minimum contributions to the flexible sets
    for (k, &sp) in spans.iter().enumerate() {
        if !crosses_flex(sets, sp) {
            continue;
        }
        let (imin, _, mx) = contribs[k];
        let contribution = if constraint == Constraint::MaxContent {
            mx
        } else {
            imin
        };
        let spanned: Lu = (sp.0..sp.1).map(|i| sets[i].base).sum::<Lu>()
            + gutter * (span_tracks(sets, sp) as i32 - 1);
        let mut extra = contribution - spanned;
        if extra <= Lu(0) {
            continue;
        }
        // minmax(0, 1fr) does not grow for its items
        let flex: Vec<usize> = (sp.0..sp.1)
            .filter(|&i| sets[i].is_flex() && sets[i].min_intrinsic())
            .collect();
        let mut sum: f32 = flex.iter().map(|&i| sets[i].flex_factor()).sum();
        for &i in &flex {
            let f = sets[i].flex_factor();
            let share = if (f - sum).abs() < f32::EPSILON {
                extra
            } else {
                Lu(((extra.0 as f32 * f) / sum) as i32)
            };
            sets[i].base += share;
            extra -= share;
            sum -= f;
        }
    }
    if constraint == Constraint::MinContent {
        for s in sets.iter_mut() {
            if s.growth.is_none() {
                s.growth = Some(s.base);
            }
        }
        return;
    }
    // set infinite growth limits to base sizes
    for s in sets.iter_mut() {
        if s.growth.is_none() {
            s.growth = Some(s.base);
        }
    }
    let free = |sets: &[Set]| -> Option<Lu> {
        match constraint {
            Constraint::MaxContent => None,
            Constraint::MinContent => Some(Lu(0)),
            Constraint::Layout => {
                available.map(|a| (a - total_size(sets, gutter)).clamp_negative_to_zero())
            }
        }
    };
    // 3. maximize tracks
    let f = free(sets);
    if f != Some(Lu(0)) {
        let idx: Vec<usize> = (0..sets.len()).collect();
        distribute_free(sets, &idx, f, false);
        for s in sets.iter_mut() {
            s.base += s.incurred;
            if let Some(g) = s.growth
                && g < s.base
            {
                s.growth = Some(s.base);
            }
        }
    }
    // 4. expand flexible tracks
    if sets.iter().any(|s| s.is_flex()) && free(sets) != Some(Lu(0)) {
        let fr_size = match (free(sets), available) {
            (Some(_), Some(avail)) => find_fr_size(sets, (0..sets.len()).collect(), avail, gutter),
            _ => {
                let mut fr = 0f32;
                for (k, &sp) in spans.iter().enumerate() {
                    if crosses_flex(sets, sp) {
                        fr = fr.max(find_fr_size(
                            sets,
                            (sp.0..sp.1).collect(),
                            contribs[k].2,
                            gutter,
                        ));
                    }
                }
                for s in sets.iter() {
                    if s.is_flex() {
                        let f = s.flex_factor().min(s.count as f32);
                        fr = fr.max(s.base.0 as f32 / f);
                    }
                }
                fr
            }
        };
        let mut leftover = 0f32;
        for s in sets.iter_mut() {
            if !s.is_flex() {
                continue;
            }
            let share = fr_size * s.flex_factor() + leftover;
            let expanded = Lu((share + f32::EPSILON) as i32);
            if expanded >= s.base {
                s.base = expanded;
                leftover = (share - expanded.0 as f32).max(0.);
            }
        }
    }
    // 5. stretch auto tracks
    if stretch {
        let idx: Vec<usize> = (0..sets.len())
            .filter(|&i| sets[i].def.max == Breadth::Auto)
            .collect();
        if !idx.is_empty()
            && let Some(f) = free(sets)
            && f > Lu(0)
        {
            distribute_free(sets, &idx, Some(f), true);
            for &i in &idx {
                let inc = sets[i].incurred;
                sets[i].base += inc;
            }
        }
    }
}

/// FindFrSize, in raw LayoutUnits as a float.
fn find_fr_size(sets: &[Set], idx: Vec<usize>, space: Lu, gutter: Lu) -> f32 {
    let mut leftover = space;
    let mut sum = 0f32;
    let mut flex: Vec<usize> = Vec::new();
    let mut tracks = 0usize;
    for &i in &idx {
        let s = &sets[i];
        if s.is_flex() && s.flex_factor().abs() >= f32::EPSILON {
            sum += s.flex_factor();
            flex.push(i);
        } else {
            leftover -= s.base;
        }
        tracks += s.count;
    }
    leftover -= gutter * (tracks as i32 - 1);
    if leftover < Lu(0) || flex.is_empty() {
        return 0.;
    }
    flex.sort_by(|&a, &b| {
        let l = sets[a].base.0 as f32 * sets[b].flex_factor();
        let r = sets[b].base.0 as f32 * sets[a].flex_factor();
        r.partial_cmp(&l).unwrap()
    });
    let mut cur = 0;
    while leftover > Lu(0) && cur < flex.len() {
        sum = sum.max(1.);
        let mut next = cur;
        while next < flex.len()
            && sets[flex[next]].flex_factor() * (leftover.0 as f32)
                < sets[flex[next]].base.0 as f32 * sum
        {
            next += 1;
        }
        if cur == next {
            return leftover.0 as f32 / sum;
        }
        for &i in &flex[cur..next] {
            sum -= sets[i].flex_factor();
            leftover -= sets[i].base;
        }
        cur = next;
    }
    0.
}

/// What the tracks an item spans let its automatic minimum size be.
#[derive(Clone, Copy)]
struct Spanned {
    /// one has an `auto` minimum, and it does not span several with a flexible one: the
    /// automatic minimum is the content's (CSS Grid 2 §6.6)
    content_minimum: bool,
    /// the room of tracks that all have a definite maximum, which caps it
    room: Option<Lu>,
}

impl Spanned {
    fn new(sets: &[Set], (a, b): (usize, usize), gutter: Lu, basis: Option<Lu>) -> Spanned {
        let tracks: usize = sets[a..b].iter().map(|s| s.count).sum();
        let flexible = sets[a..b].iter().any(Set::is_flex);
        let room = sets[a..b].iter().try_fold(Lu(0), |sum, s| {
            let max = match s.def.max {
                Breadth::Fixed(l) | Breadth::FitContent(l) => len_lu(l, basis)?,
                _ => return None,
            };
            Some(sum + max * s.count as i32)
        });
        Spanned {
            content_minimum: sets[a..b].iter().any(|s| s.def.min == Breadth::Auto)
                && !(flexible && tracks > 1),
            room: room.map(|r| r + gutter * (tracks as i32 - 1).max(0)),
        }
    }

    /// The minimum contribution of an item whose size there is automatic, or a share of
    /// its area: `size` is its content's and `min` its own minimum, if any; `edges` its
    /// borders and padding, all with the margins.
    fn minimum(self, size: Lu, min: Option<Lu>, edges: Lu, scrolls: bool) -> Lu {
        match min {
            Some(min) => min,
            None if !self.content_minimum || scrolls => edges,
            None => self.room.map_or(size, |room| size.min(room.max(edges))),
        }
    }
}

fn contribution_w(
    ctx: &mut Ctx,
    n: usize,
    c: usize,
    area_h: Option<Lu>,
    spanned: Spanned,
) -> Contrib {
    let s = ctx.style(c);
    let m = margins(s, Lu(0));
    let stretch_h = area_h
        .filter(|_| stretches(ctx, c, ctx.style(n).align_items.as_deref()))
        .map(|h| h - m.v());
    let (mn, mx) = ctx.contribution_at(c, Lu(0), area_h, stretch_h);
    let bpad = bp(s, Lu(0));
    let imin = if depends_on_area(s.width) {
        let min = (s.min_width != Len::Auto).then(|| {
            ctx.width_of(c, s.min_width, Lu(0), bpad)
                .unwrap_or(bpad.h())
                + m.h()
        });
        spanned.minimum(mn, min, bpad.h() + m.h(), s.scrolls())
    } else {
        mn
    };
    (imin, mn, mx)
}

/// A size that is automatic or comes from the grid area: a minimum contribution takes
/// the item's minimum size instead.
fn depends_on_area(l: Len) -> bool {
    matches!(
        l,
        Len::Auto | Len::Pct(_) | Len::Calc(..) | Len::Size(Sizing::Stretch | Sizing::FitContent)
    )
}

fn gaps(ctx: &Ctx, n: usize, inner_w: Lu, inner_h: Option<Lu>) -> (Lu, Lu) {
    let s = ctx.style(n);
    let row_gap = len_lu(s.gap.0, inner_h.or(Some(Lu(0)))).unwrap_or(Lu(0));
    let col_gap = len_lu(s.gap.1, Some(inner_w)).unwrap_or(Lu(0));
    (row_gap, col_gap)
}

fn column_sets(
    ctx: &mut Ctx,
    n: usize,
    g: &Grid,
    avail: Option<Lu>,
    constraint: Constraint,
    col_gap: Lu,
    heights: &[Option<Lu>],
) -> (Vec<Set>, Vec<usize>) {
    // a subgrid's items contribute to the tracks they sit in; the subgrid itself adds
    // nothing in its subgridded axes (CSS Grid 2 §9)
    let mut lines: Vec<(usize, usize)> = g.items.iter().map(|i| i.col).collect();
    let mut who: Vec<(usize, Lu)> = g.items.iter().map(|i| (i.node, Lu(0))).collect();
    let mut skip = vec![false; g.items.len()];
    for (k, it) in g.items.iter().enumerate() {
        let (cols, rows) = (
            sub_axis(ctx, g, it, true, &[], &[], col_gap, Lu(0)),
            sub_axis(ctx, g, it, false, &[], &[], Lu(0), Lu(0)),
        );
        if cols.is_none() && rows.is_none() {
            continue;
        }
        // placeholders: the subgrid's track counts and names, sizes not known yet
        let e = ctx.subgrid.entry(it.node).or_default();
        if e.cols.is_none() {
            e.cols = cols.clone();
        }
        if e.rows.is_none() {
            e.rows = rows;
        }
        let Some(cols) = cols else { continue };
        skip[k] = true;
        let inner = build_grid(ctx, it.node, None, None, (Lu(0), Lu(0)));
        let span = cols.sizes.len();
        // the subgrid's own edges, as items of that size in its first and last tracks
        if span > 0 {
            lines.push((it.col.0, it.col.0 + 1));
            who.push((
                usize::MAX,
                cols.edges.0 + if span == 1 { cols.edges.1 } else { Lu(0) },
            ));
            lines.push((it.col.0 + span - 1, it.col.0 + span));
            who.push((usize::MAX, cols.edges.1));
        }
        let half = cols.own_gap.map_or(Lu(0), |g| (g - col_gap) / 2);
        for si in &inner.items {
            let edge = if si.col.0 == 0 { cols.edges.0 } else { half }
                + if si.col.1 >= span { cols.edges.1 } else { half };
            lines.push((it.col.0 + si.col.0, it.col.0 + si.col.1.min(span)));
            who.push((si.node, edge));
        }
    }
    let (mut sets, line_set) = build_sets(&g.cols, &g.col_collapsed, &lines, avail);
    let spans: Vec<(usize, usize)> = lines
        .iter()
        .map(|l| (line_set[l.0], line_set[l.1]))
        .collect();
    let mut contribs = Vec::new();
    for (k, &(node, edge)) in who.iter().enumerate() {
        if skip.get(k).copied().unwrap_or(false) {
            contribs.push((Lu(0), Lu(0), Lu(0)));
            continue;
        }
        if node == usize::MAX {
            contribs.push((edge, edge, edge));
            continue;
        }
        let spanned = Spanned::new(&sets, spans[k], col_gap, avail);
        let area_h = heights.get(k).copied().flatten();
        let (a, b, c) = contribution_w(ctx, n, node, area_h, spanned);
        contribs.push((a + edge, b + edge, c + edge));
    }
    let s = ctx.style(n);
    let stretch = matches!(
        s.justify_content.as_deref(),
        None | Some("normal") | Some("stretch")
    );
    size_tracks(
        &mut sets, col_gap, avail, constraint, &spans, &contribs, stretch,
    );
    (sets, spans.iter().flat_map(|&(a, b)| [a, b]).collect())
}

/// The size an axis's auto repetitions fill: the content box size if definite, else the
/// maximum, else the minimum (then `(size, true)`). `extra`: border and padding.
fn repeat_space(
    s: &crate::style::Computed,
    size: Len,
    min: Len,
    max: Len,
    basis: Option<Lu>,
    extra: Lu,
) -> Option<(Lu, bool)> {
    let inner = |v: Lu| {
        if s.box_sizing_border {
            (v - extra).clamp_negative_to_zero()
        } else {
            v
        }
    };
    let min_v = len_lu(min, basis).map(inner);
    if let Some(v) = len_lu(size, basis).map(inner) {
        return Some((v.max(min_v.unwrap_or(Lu(0))), false));
    }
    if let Some(v) = len_lu(max, basis).map(inner) {
        return Some((v.max(min_v.unwrap_or(Lu(0))), false));
    }
    min_v.map(|v| (v, true))
}

pub fn min_max(ctx: &mut Ctx, n: usize) -> (Lu, Lu) {
    let (_, col_gap) = gaps(ctx, n, Lu(0), None);
    let s = ctx.style(n);
    let bpad = bp(s, Lu(0));
    // the content size ignores the box's own width: only its limits bound the repetitions
    let space = repeat_space(s, Len::Auto, s.min_width, s.max_width, None, bpad.h());
    let bspace = repeat_space(s, s.height, s.min_height, s.max_height, None, bpad.v());
    let g = build_grid(ctx, n, space, bspace, (Lu(0), col_gap));
    let (a, _) = column_sets(ctx, n, &g, None, Constraint::MinContent, col_gap, &[]);
    let (b, _) = column_sets(ctx, n, &g, None, Constraint::MaxContent, col_gap, &[]);
    (total_size(&a, col_gap), total_size(&b, col_gap))
}

/// Line offsets of the sets and the space from one track to the next, with `free`
/// space given out by justify-content or align-content (CSS Box Alignment 3 §5.1).
fn offsets(sets: &[Set], gutter: Lu, free: Lu, mode: Option<&str>) -> (Vec<Lu>, Lu) {
    let tracks: usize = sets.iter().filter(|s| !s.collapsed).map(|s| s.count).sum();
    let mode = mode.unwrap_or("normal").trim();
    let safe = mode.starts_with("safe ");
    let mode = mode
        .trim_start_matches("safe ")
        .trim_start_matches("unsafe ")
        .trim();
    let (mut start, mut between) = (Lu(0), Lu(0));
    let positional = |m: &str| -> Lu {
        let f = if safe { free.max(Lu(0)) } else { free };
        match m {
            "center" => f / 2,
            "end" | "flex-end" | "right" => f,
            _ => Lu(0),
        }
    };
    match mode {
        "space-between" if tracks > 1 && free > Lu(0) => between = free / (tracks as i32 - 1),
        "space-around" if tracks > 0 && free > Lu(0) => {
            between = free / tracks as i32;
            start = between / 2;
        }
        "space-evenly" if free > Lu(0) => {
            between = free / (tracks as i32 + 1);
            start = between;
        }
        // the fallbacks: start for space-between, safe center for the others
        "space-between" => {}
        "space-around" | "space-evenly" => start = free.max(Lu(0)) / 2,
        m => start = positional(m),
    }
    let mut v = vec![start];
    let mut x = start;
    for s in sets {
        x += s.base;
        if !s.collapsed {
            x += (gutter + between) * s.count as i32;
        }
        v.push(x);
    }
    (v, gutter + between)
}

fn self_align(v: Option<&str>, fallback: Option<&str>) -> Option<Align> {
    let v = v.filter(|v| *v != "auto").or(fallback).unwrap_or("normal");
    if v == "normal" || v == "legacy" {
        return None;
    }
    Some(parse_align(v))
}

/// The sized tracks of both axes.
struct Axes {
    csets: Vec<Set>,
    /// each item's first and last column set, in pairs
    cspans: Vec<usize>,
    col_off: Vec<Lu>,
    col_step: Lu,
    rsets: Vec<Set>,
    rspans: Vec<(usize, usize)>,
    /// the lines and heights that sized the rows: the items', then the subgrids' items'
    row_lines: Vec<(usize, usize)>,
    contribs: Vec<Contrib>,
}

/// An area's offset and size between two sets' offsets.
fn area(off: &[Lu], step: Lu, a: usize, b: usize) -> (Lu, Lu) {
    (off[a], (off[b] - step - off[a]).clamp_negative_to_zero())
}

/// The height of the area of each item whose width depends on it (none for the others):
/// one with an aspect ratio, of its own or natural, that stretches to the row or whose
/// height is a percentage of it.
fn row_heights(ctx: &Ctx, n: usize, g: &Grid, axes: &Axes, row_gap: Lu) -> Vec<Option<Lu>> {
    let align_items = ctx.style(n).align_items.as_deref();
    let (off, step) = offsets(&axes.rsets, row_gap, Lu(0), None);
    let of_area = |l: Len| matches!(l, Len::Pct(_) | Len::Calc(..) | Len::Size(Sizing::Stretch));
    g.items
        .iter()
        .zip(&axes.rspans)
        .map(|(it, &(a, b))| {
            let s = ctx.style(it.node);
            let ratio = match &ctx.tree.boxes[it.node].kind {
                Kind::Replaced(r) => s.aspect_ratio.is_some() || r.ratio.is_some(),
                _ => ctx.has_ratio(it.node),
            };
            let depends = ratio
                && s.width == Len::Auto
                && (stretches(ctx, it.node, align_items)
                    || of_area(s.height)
                    || s.height == Len::Auto && (of_area(s.min_height) || of_area(s.max_height)));
            depends.then(|| area(&off, step, a, b).1)
        })
        .collect()
}

/// Whether an item shares a baseline with the others in its row: its last one (true) or
/// its first (false). Auto margins take the place of align-self.
fn shared_baseline(ctx: &Ctx, n: usize, c: usize) -> Option<bool> {
    let s = ctx.style(c);
    if s.margin[0] == Len::Auto || s.margin[2] == Len::Auto {
        return None;
    }
    match self_align(s.align_self.as_deref(), ctx.style(n).align_items.as_deref())? {
        Align::Baseline => Some(false),
        Align::LastBaseline => Some(true),
        _ => None,
    }
}

/// From the top of an item's margin box to its first baseline.
fn from_first(f: &Frag, m: &Sides) -> Lu {
    m.top + f.first_baseline.unwrap_or(f.h)
}

/// From an item's last baseline to the bottom of its margin box.
fn from_last(f: &Frag, m: &Sides) -> Lu {
    f.h - f.last_baseline.unwrap_or(f.h) + m.bottom
}

/// Whether align-self stretches item `c`; normal does unless it is replaced.
fn stretches(ctx: &Ctx, c: usize, align_items: Option<&str>) -> bool {
    let s = ctx.style(c);
    let align = match self_align(s.align_self.as_deref(), align_items) {
        None => !matches!(ctx.tree.boxes[c].kind, Kind::Replaced(_)),
        a => a == Some(Align::Stretch),
    };
    align && s.height == Len::Auto && s.margin[0] != Len::Auto && s.margin[2] != Len::Auto
}

/// Sizes the columns, then the rows with the items laid out at those widths. `heights`:
/// the areas' heights from an earlier pass, for the items whose width depends on them.
#[allow(clippy::too_many_arguments)]
fn size_axes(
    ctx: &mut Ctx,
    n: usize,
    g: &Grid,
    inner_w: Lu,
    inner_h: Option<Lu>,
    (row_gap, col_gap): (Lu, Lu),
    sub: &Sub,
    heights: &[Option<Lu>],
) -> Axes {
    let s = ctx.style(n);
    let jc = s.justify_content.clone().filter(|_| sub.cols.is_none());
    let ac = s.align_content.clone().filter(|_| sub.rows.is_none());
    let (csets, cspans) = column_sets(
        ctx,
        n,
        g,
        Some(inner_w),
        Constraint::Layout,
        col_gap,
        heights,
    );
    let (col_off, col_step) = offsets(
        &csets,
        col_gap,
        inner_w - total_size(&csets, col_gap),
        jc.as_deref(),
    );
    let area_w = |k: usize| area(&col_off, col_step, cspans[2 * k], cspans[2 * k + 1]);
    // rows: contributions are the items' block sizes at their column widths; a subgrid
    // in the row axis gives its items' instead (measured by its own layout)
    let mut row_spans_lines: Vec<(usize, usize)> = g.items.iter().map(|i| i.row).collect();
    let mut contribs = Vec::new();
    // the subgrids' items after the grid's own, so items keep their indices
    let mut virtual_lines = Vec::new();
    let mut virtual_contribs = Vec::new();
    // what each item takes above (or, for the last baseline, below) its baseline
    let mut to_baseline: Vec<Option<(usize, bool, Lu)>> = vec![None; g.items.len()];
    for (k, it) in g.items.iter().enumerate() {
        let (_, aw) = area_w(k);
        let cols = sub_axis(ctx, g, it, true, &csets, &col_off, col_step, aw);
        let rows = sub_axis(ctx, g, it, false, &[], &[], row_gap, aw);
        if cols.is_some() || rows.is_some() {
            ctx.subgrid.insert(
                it.node,
                Sub {
                    cols,
                    rows: rows.clone(),
                },
            );
        }
        let sp = item_space(ctx, n, it.node, aw, None, None);
        let f = ctx.layout(it.node, &sp).frag;
        let m = margins(ctx.style(it.node), aw);
        let h = f.h + m.v();
        to_baseline[k] = shared_baseline(ctx, n, it.node).map(|last| {
            let v = if last {
                from_last(&f, &m)
            } else {
                from_first(&f, &m)
            };
            (if last { it.row.1 } else { it.row.0 }, last, v)
        });
        match ctx
            .sub_contribs
            .get(&it.node)
            .cloned()
            .filter(|_| rows.is_some())
        {
            Some(inner) => {
                contribs.push((Lu(0), Lu(0), Lu(0)));
                for ((a, b), h) in inner {
                    virtual_lines.push((it.row.0 + a, it.row.0 + b));
                    virtual_contribs.push((h, h, h));
                }
            }
            None => contribs.push((h, h, h)),
        }
    }
    // items that share a baseline need the room it moves them by (the baseline shim of
    // GridLayoutAlgorithm::ContributionSizeForGridItem)
    let mut groups: std::collections::HashMap<(usize, bool), Lu> = Default::default();
    for &(line, last, v) in to_baseline.iter().flatten() {
        let e = groups.entry((line, last)).or_insert(v);
        *e = (*e).max(v);
    }
    for (c, own) in contribs.iter_mut().zip(&to_baseline) {
        if let Some((line, last, v)) = own {
            let h = c.0 + groups[&(*line, *last)] - *v;
            *c = (h, h, h);
        }
    }
    row_spans_lines.extend(virtual_lines);
    contribs.extend(virtual_contribs);
    if let Some(a) = &sub.rows {
        let span = a.sizes.len();
        // the items' (and nested subgrids' items'), with this subgrid's edges as extra
        // margin at its first and last rows, and the edges alone
        // a gap of its own unlike the parent's: half the difference on each inner side
        let half = a.own_gap.map_or(Lu(0), |g| (g - a.gap) / 2);
        let mut rec: Vec<((usize, usize), Lu)> = row_spans_lines
            .iter()
            .zip(&contribs)
            .map(|(&l, c)| {
                (
                    l,
                    c.0 + if l.0 == 0 { a.edges.0 } else { half }
                        + if l.1 >= span { a.edges.1 } else { half },
                )
            })
            .collect();
        if span > 0 {
            rec.push((
                (0, 1),
                a.edges.0 + if span == 1 { a.edges.1 } else { Lu(0) },
            ));
            rec.push(((span - 1, span), a.edges.1));
        }
        ctx.sub_contribs.insert(n, rec);
    }
    let (mut rsets, line_set) = build_sets(&g.rows, &g.row_collapsed, &row_spans_lines, inner_h);
    let rspans: Vec<(usize, usize)> = row_spans_lines
        .iter()
        .map(|l| (line_set[l.0], line_set[l.1]))
        .collect();
    // an item's minimum contribution, where its height is automatic
    for (k, it) in g.items.iter().enumerate() {
        let s = ctx.style(it.node);
        if !depends_on_area(s.height) || ctx.sub_contribs.contains_key(&it.node) {
            continue;
        }
        let (_, aw) = area_w(k);
        let (bpad, m) = (bp(s, aw), margins(s, aw));
        let min = (s.min_height != Len::Auto).then(|| {
            ctx.resolve_height(s.min_height, s, None, bpad)
                .unwrap_or(bpad.v())
                + m.v()
        });
        let spanned = Spanned::new(&rsets, rspans[k], row_gap, inner_h);
        contribs[k].0 = spanned.minimum(contribs[k].0, min, bpad.v() + m.v(), s.scrolls());
    }
    let stretch_rows = matches!(ac.as_deref(), None | Some("normal") | Some("stretch"));
    size_tracks(
        &mut rsets,
        row_gap,
        inner_h,
        Constraint::Layout,
        &rspans,
        &contribs,
        stretch_rows,
    );
    Axes {
        csets,
        cspans,
        col_off,
        col_step,
        rsets,
        rspans,
        row_lines: row_spans_lines,
        contribs,
    }
}

pub fn layout(ctx: &mut Ctx, n: usize, space: &Space) -> Frag {
    let s = ctx.style(n);
    let w = ctx.inline_size(n, space);
    let bpad = bp(s, space.avail_w);
    let inner_w = (w - bpad.h()).clamp_negative_to_zero();
    let definite_h = ctx.definite_height(n, space, w, bpad);
    let inner_h = definite_h.map(|h| (h - bpad.v()).clamp_negative_to_zero());
    let (row_gap, col_gap) = gaps(ctx, n, inner_w, inner_h);
    // a subgrid's gaps: its own, or its parent's where it says normal
    let sub = ctx.subgrid.get(&n).cloned().unwrap_or_default();
    let col_gap = sub
        .cols
        .as_ref()
        .map_or(col_gap, |a| a.own_gap.unwrap_or(a.gap));
    let row_gap = sub
        .rows
        .as_ref()
        .map_or(row_gap, |a| a.own_gap.unwrap_or(a.gap));
    let bspace = match inner_h {
        Some(h) => Some((h, false)),
        None => repeat_space(
            s,
            Len::Auto,
            s.min_height,
            s.max_height,
            space.cb_h,
            bpad.v(),
        ),
    };
    let g = build_grid(ctx, n, Some((inner_w, false)), bspace, (row_gap, col_gap));
    let s = ctx.style(n);
    let ac = s.align_content.clone().filter(|_| sub.rows.is_none());
    let mut axes = size_axes(ctx, n, &g, inner_w, inner_h, (row_gap, col_gap), &sub, &[]);
    // the width of an item with an aspect ratio may come from its row's height: then the
    // columns are sized again with those heights, and the rows again after them, once
    // (css-grid-2 §12.1 step 3)
    let heights = row_heights(ctx, n, &g, &axes, row_gap);
    if heights.iter().any(Option::is_some) {
        axes = size_axes(
            ctx,
            n,
            &g,
            inner_w,
            inner_h,
            (row_gap, col_gap),
            &sub,
            &heights,
        );
    }
    let Axes {
        csets,
        cspans,
        col_off,
        col_step,
        mut rsets,
        rspans,
        row_lines: row_spans_lines,
        contribs,
    } = axes;
    let area_w = |k: usize| area(&col_off, col_step, cspans[2 * k], cspans[2 * k + 1]);
    let stretch_rows = matches!(ac.as_deref(), None | Some("normal") | Some("stretch"));
    let mut content_h = total_size(&rsets, row_gap);
    let h = ctx.block_size(n, space, w, content_h, bpad);
    let intrinsic_h = content_h + bpad.v();
    // percentage rows of an auto-height grid sized as auto; they resolve against the
    // height that gave (grid_layout_algorithm.cc sizes the rows again)
    let pct = |b: Breadth| matches!(b, Breadth::Fixed(l) if len_lu(l, None).is_none());
    let inner = (h - bpad.v()).clamp_negative_to_zero();
    // and flexible and stretched ones share what a min-height adds
    let grown = s.min_height != Len::Auto && inner > content_h;
    if inner_h.is_none() && (grown || g.rows.iter().any(|(d, _)| pct(d.min) || pct(d.max))) {
        let (sets, _) = build_sets(&g.rows, &g.row_collapsed, &row_spans_lines, Some(inner));
        rsets = sets;
        size_tracks(
            &mut rsets,
            row_gap,
            Some(inner),
            Constraint::Layout,
            &rspans,
            &contribs,
            stretch_rows,
        );
        content_h = total_size(&rsets, row_gap);
    }
    let mut frag = Frag::new(n, w, h);
    frag.intrinsic_h = intrinsic_h;
    let (row_off, row_step) = offsets(&rsets, row_gap, h - bpad.v() - content_h, ac.as_deref());
    let s = ctx.style(n);
    let (justify_items, align_items) = (s.justify_items.clone(), s.align_items.clone());
    let mut areas = Vec::with_capacity(g.items.len());
    for (k, it) in g.items.iter().enumerate() {
        let (ax, aw) = area_w(k);
        let (ra, rb) = rspans[k];
        let ay = row_off[ra];
        let ah = (row_off[rb] - row_step - row_off[ra]).clamp_negative_to_zero();
        let cols = sub_axis(ctx, &g, it, true, &csets, &col_off, col_step, aw);
        let rows = sub_axis(ctx, &g, it, false, &rsets, &row_off, row_step, aw);
        if cols.is_some() || rows.is_some() {
            ctx.subgrid.insert(it.node, Sub { cols, rows });
        }
        areas.push((ax, aw, ay, ah));
    }
    // baseline-sharing groups: items aligned to their first baseline in the same start
    // row share the largest ascent, to their last baseline in the same end row the
    // largest descent
    let mut shared: std::collections::HashMap<(usize, bool), Lu> = Default::default();
    for (k, it) in g.items.iter().enumerate() {
        let Some(last) = shared_baseline(ctx, n, it.node) else {
            continue;
        };
        let (_, aw, _, ah) = areas[k];
        let sp = item_space(ctx, n, it.node, aw, Some(ah), Some(ah));
        let f = ctx.layout(it.node, &sp).frag;
        let m = margins(ctx.style(it.node), aw);
        let (key, v) = if last {
            (rspans[k].1, from_last(&f, &m))
        } else {
            (rspans[k].0, from_first(&f, &m))
        };
        let e = shared.entry((key, last)).or_insert(v);
        *e = (*e).max(v);
    }
    for (k, it) in g.items.iter().enumerate() {
        let (ax, aw, ay, ah) = areas[k];
        let sp = item_space(ctx, n, it.node, aw, Some(ah), Some(ah));
        let mut f = ctx.layout(it.node, &sp).frag;
        let cs = ctx.style(it.node);
        let m = margins(cs, aw);
        let js = self_align(cs.justify_self.as_deref(), justify_items.as_deref());
        let al = self_align(cs.align_self.as_deref(), align_items.as_deref());
        let baseline_y = shared_baseline(ctx, n, it.node).map(|last| {
            if last {
                let room = shared[&(rspans[k].1, true)] - from_last(&f, &m);
                ah - m.bottom - f.h - room
            } else {
                m.top + shared[&(rspans[k].0, false)] - from_first(&f, &m)
            }
        });
        let off = |a: Option<Align>,
                   area: Lu,
                   size: Lu,
                   ms: Lu,
                   me: Lu,
                   auto_s: bool,
                   auto_e: bool|
         -> Lu {
            if auto_s && auto_e {
                return ms + ((area - size - ms - me) / 2).max(Lu(0));
            }
            if auto_s {
                return area - me - size;
            }
            match a {
                Some(Align::Center) => ms + (area - size - ms - me) / 2,
                Some(Align::End) => area - me - size,
                _ => ms,
            }
        };
        let x = ax
            + off(
                js,
                aw,
                f.w,
                m.left,
                m.right,
                cs.margin[3] == Len::Auto,
                cs.margin[1] == Len::Auto,
            );
        let y = ay
            + baseline_y.unwrap_or_else(|| {
                off(
                    al,
                    ah,
                    f.h,
                    m.top,
                    m.bottom,
                    cs.margin[0] == Len::Auto,
                    cs.margin[2] == Len::Auto,
                )
            });
        if k == 0 {
            frag.first_baseline = Some(bpad.top + y + f.first_baseline.unwrap_or(f.h));
        }
        frag.last_baseline = Some(bpad.top + y + f.last_baseline.unwrap_or(f.h));
        let (rx, ry) = ctx.relative_offset(it.node, aw, Some(ah));
        f.oof.retain(|_| true);
        frag.place(bpad.left + x + rx, bpad.top + y + ry, f);
    }
    // out-of-flow children: a positioned grid is the containing block, and their grid
    // lines give the area (auto lines and lines past the grid: the padding edges)
    let positioned = ctx.style(n).position != Position::Static;
    let bord = borders(ctx.style(n));
    let pad = (bpad.left - bord.left, bpad.top - bord.top);
    let pad_size = (w - bord.h(), h - bord.v());
    for c in ctx.tree.boxes[n].children.clone() {
        if !ctx.tree.boxes[c].is_oof() {
            continue;
        }
        if !positioned || ctx.style(c).position != Position::Absolute {
            // the static position: the padding box's start, as for the sole item of an
            // area the size of the padding box
            frag.oof.push((c, bord.left, bord.top));
            ctx.oof_static.insert(c, pad_size);
            continue;
        }
        let auto = [
            GridLine::Auto,
            GridLine::Auto,
            GridLine::Auto,
            GridLine::Auto,
        ];
        let l = ctx.style(c).grid_lines.as_deref().unwrap_or(&auto);
        let edges = |names: &[Vec<String>],
                     shift: usize,
                     total: usize,
                     s: &GridLine,
                     e: &GridLine,
                     pos: &dyn Fn(usize) -> Lu,
                     step: Lu,
                     pad0: Lu,
                     size: Lu|
         -> (Lu, Lu) {
            // a span against an auto side is auto too
            let a = definite(names, s, true).or_else(|| match (s, definite(names, e, false)) {
                (GridLine::Span(n, name), Some(b)) => Some(span_from(names, b, *n, name, false)),
                _ => None,
            });
            let b = definite(names, e, false).or_else(|| match (e, a) {
                (GridLine::Span(n, name), Some(a)) if definite(names, s, true).is_some() => {
                    Some(span_from(names, a, *n, name, true))
                }
                _ => None,
            });
            let line = |v: Option<i32>| {
                v.map(|v| v + shift as i32)
                    .filter(|v| *v >= 0 && *v as usize <= total)
                    .map(|v| v as usize)
            };
            let (a, b) = (line(a), line(b));
            let (a, b) = match (a, b) {
                (Some(x), Some(y)) if y < x => (Some(y), Some(x)),
                other => other,
            };
            let start = a.map_or(Lu(0), |a| pad0 + pos(a));
            let end = b.map_or(size, |b| pad0 + pos(b) - if b == 0 { Lu(0) } else { step });
            (start, (end - start).clamp_negative_to_zero())
        };
        let col_line = |i: usize| line_pos(&csets, &col_off, col_step, i);
        let row_line = |i: usize| line_pos(&rsets, &row_off, row_step, i);
        let (x, cw) = edges(
            &g.names.0,
            g.shift.0,
            g.cols.len(),
            &l[1],
            &l[3],
            &col_line,
            col_step,
            pad.0,
            pad_size.0,
        );
        let (y, ch) = edges(
            &g.names.1,
            g.shift.1,
            g.rows.len(),
            &l[0],
            &l[2],
            &row_line,
            row_step,
            pad.1,
            pad_size.1,
        );
        ctx.oof_area.insert(c, (x, y, cw, ch));
        ctx.oof_static.insert(c, (cw, ch));
        frag.oof.push((c, bord.left + x, bord.top + y));
    }
    frag
}

/// What item `it` takes from this grid in one axis (`cols` or rows) when that axis is a
/// subgrid: the tracks it spans, the gap, the line names.
#[allow(clippy::too_many_arguments)]
fn sub_axis(
    ctx: &Ctx,
    g: &Grid,
    it: &GItem,
    cols: bool,
    sets: &[Set],
    off: &[Lu],
    step: Lu,
    cb_w: Lu,
) -> Option<SubAxis> {
    let s = ctx.style(it.node);
    let list = if cols {
        &s.grid_template_columns
    } else {
        &s.grid_template_rows
    };
    if !s.display.is_grid() || list.first() != Some(&Track::Subgrid) {
        return None;
    }
    let (a, b) = if cols { it.col } else { it.row };
    // without sets (before sizing): placeholders of no size
    let sizes = if sets.is_empty() {
        vec![Lu(0); b - a]
    } else {
        (a..b)
            .map(|i| line_pos(sets, off, step, i + 1) - step - line_pos(sets, off, step, i))
            .map(|v| v.clamp_negative_to_zero())
            .collect()
    };
    let (names, shift) = if cols {
        (&g.names.0, g.shift.0)
    } else {
        (&g.names.1, g.shift.1)
    };
    let names = (a..=b)
        .map(|l| {
            (l as i64 - shift as i64)
                .try_into()
                .ok()
                .and_then(|i: usize| names.get(i))
                .cloned()
                .unwrap_or_default()
        })
        .collect();
    let m = margins(s, cb_w);
    let e = bp(s, cb_w);
    let edges = if cols {
        (m.left + e.left, m.right + e.right)
    } else {
        (m.top + e.top, m.bottom + e.bottom)
    };
    let own = if cols { s.gap.1 } else { s.gap.0 };
    let own_gap = if own == Len::Auto {
        None
    } else {
        len_lu(own, Some(cb_w))
    };
    Some(SubAxis {
        sizes,
        gap: step,
        names,
        edges,
        own_gap,
    })
}

/// The offset of track line `i` (counting every track, not sets) from the content box.
fn line_pos(sets: &[Set], off: &[Lu], step: Lu, i: usize) -> Lu {
    let mut first = 0;
    for (k, s) in sets.iter().enumerate() {
        if i < first + s.count {
            let per = s.base / s.count as i32;
            let gap = if s.collapsed { Lu(0) } else { step };
            return off[k] + (per + gap) * (i - first) as i32;
        }
        first += s.count;
    }
    *off.last().unwrap_or(&Lu(0))
}

/// The grid item's space: the area as available size; stretched sizes for normal and
/// stretch alignment (fit-content for replaced items under normal).
fn item_space(
    ctx: &mut Ctx,
    n: usize,
    c: usize,
    aw: Lu,
    ah: Option<Lu>,
    cb_h: Option<Lu>,
) -> Space {
    let s = ctx.style(n);
    let cs = ctx.style(c);
    let replaced = matches!(ctx.tree.boxes[c].kind, Kind::Replaced(_));
    let m = margins(cs, aw);
    let cbp = bp(cs, aw);
    let js = self_align(cs.justify_self.as_deref(), s.justify_items.as_deref());
    let al = self_align(cs.align_self.as_deref(), s.align_items.as_deref());
    // under normal alignment an item with an aspect ratio sizes like a block: as wide as
    // the area unless its height is known, and as tall as the ratio says
    let ratio = ctx.has_ratio(c);
    let stretch_h = (al.is_some() || !ratio) && stretches(ctx, c, s.align_items.as_deref());
    let fills_w = match js {
        None => !replaced,
        Some(Align::Stretch) => true,
        _ => false,
    } && cs.width == Len::Auto
        && cs.margin[1] != Len::Auto
        && cs.margin[3] != Len::Auto;
    let stretch_w = fills_w && (js.is_some() || !ratio);
    let fixed_w = if stretch_w {
        Some(ctx.clamp_width(c, aw - m.h(), aw, cbp))
    } else {
        None
    };
    let fixed_h = match (stretch_h, ah) {
        (true, Some(h)) => Some(ctx.clamp_height(c, h - m.v(), cb_h, cbp)),
        _ => None,
    };
    Space {
        avail_w: aw,
        cb_h,
        fixed_w,
        fixed_h,
        shrink: !fills_w,
        new_fc: true,
        fixed_h_definite: true,
        block_indefinite: false,
        share_indefinite: false,
        clamp: None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::inline::tests::rect;
    use super::super::tests::{geometry_of, nth_rect};

    fn grid(css: &str, items: &str) -> String {
        format!(
            "<style>body{{margin:0}}#g{{display:grid;width:400px;{css}}}#g>div{{height:10px}}</style><div id=g>{items}</div>"
        )
    }

    #[test]
    fn named_lines_and_areas_place_items() {
        let p = grid(
            "grid-template-columns:[a] 100px [b c] 100px [d] 1fr [e]",
            "<div id=x style='grid-column:c / e'></div><div id=y style='grid-column:a'></div>",
        );
        assert_eq!(rect(&p, "x")[0], 100.);
        assert_eq!(rect(&p, "x")[2], 300.);
        assert_eq!(rect(&p, "y")[2], 100.);
        // an area's implicit -start and -end lines
        let p = grid(
            "grid-template-areas:'h h' 's m';grid-template-columns:100px 1fr",
            "<div id=m style='grid-area:m'></div><div id=h style='grid-column:h-start / h-end'></div>",
        );
        assert_eq!(rect(&p, "m"), [100., 10., 300., 10.]);
        assert_eq!(rect(&p, "h")[2], 400.);
    }

    #[test]
    fn negative_lines_add_implicit_tracks_before() {
        let p = grid(
            "grid-template-columns:100px;grid-auto-columns:50px",
            "<div id=x style='grid-column:-3 / -2'></div><div id=y style='grid-column:1'></div>",
        );
        assert_eq!(rect(&p, "x")[0], 0.);
        assert_eq!(rect(&p, "x")[2], 50.);
        assert_eq!(rect(&p, "y")[0], 50.);
    }

    #[test]
    fn auto_repeat_fills_and_fits() {
        // auto-fill: 3 tracks of 100px plus 2 gaps of 10px fit in 400px
        let p = grid(
            "grid-template-columns:repeat(auto-fill, 100px);gap:10px",
            "<div></div><div></div><div></div><div id=x></div>",
        );
        assert_eq!(rect(&p, "x")[0], 0.);
        assert_eq!(rect(&p, "x")[1], 20.);
        // auto-fit collapses the empty tracks, so a 1fr track takes the rest
        let p = grid(
            "grid-template-columns:repeat(auto-fit, 100px) 1fr",
            "<div id=x></div>",
        );
        assert_eq!(rect(&p, "x")[2], 100.);
    }

    #[test]
    fn column_flow_and_dense_packing() {
        let p = grid(
            "grid-template-rows:10px 10px;grid-auto-flow:column;grid-auto-columns:50px",
            "<div></div><div></div><div id=x></div>",
        );
        assert_eq!(rect(&p, "x")[0], 50.);
        let p = grid(
            "grid-template-columns:repeat(3, 50px);grid-auto-flow:row dense",
            "<div></div><div style='grid-column:span 3'></div><div id=x></div>",
        );
        assert_eq!((rect(&p, "x")[0], rect(&p, "x")[1]), (50., 0.));
    }

    #[test]
    fn content_distribution() {
        let p = grid(
            "grid-template-columns:100px 100px;justify-content:space-between",
            "<div></div><div id=x></div>",
        );
        assert_eq!(rect(&p, "x")[0], 300.);
        let p = grid(
            "grid-template-columns:100px;justify-content:center",
            "<div id=x></div>",
        );
        assert_eq!(rect(&p, "x")[0], 150.);
    }

    #[test]
    fn grid_shorthand_and_fit_content() {
        let p = grid(
            "grid:auto-flow / 1fr fit-content(50px)",
            "<div></div><div id=x>wide wide wide wide</div>",
        );
        assert_eq!(rect(&p, "x")[2], 50.);
        assert_eq!(rect(&p, "x")[0], 350.);
    }

    #[test]
    fn subgrids_take_their_parents_tracks() {
        let p = grid(
            "grid-template-columns:100px 200px [x] 1fr;column-gap:10px",
            "<div style='display:grid;grid-column:span 2;grid-template-columns:subgrid'><div></div><div id=a style='grid-column:x -1'></div></div>",
        );
        assert_eq!((rect(&p, "a")[0], rect(&p, "a")[2]), (110., 200.));
        // its items size the parent's auto rows
        let p = grid(
            "grid-template-columns:50px 50px;grid-template-rows:auto auto",
            "<div style='display:grid;grid-row:1 / 3;grid-template-rows:subgrid;padding-top:5px;height:auto'><div id=a style='height:30px'></div><div id=b style='height:20px'></div></div><div id=c style='grid-row:2;grid-column:2'></div>",
        );
        assert_eq!(rect(&p, "b")[1], 35.);
        assert_eq!(rect(&p, "c")[1], 35.);
    }

    #[test]
    fn positioned_grid_is_the_containing_block_of_its_area() {
        let p = grid(
            "position:relative;grid-template-columns:100px 200px;grid-template-rows:30px 40px",
            "<div></div><i id=a style='position:absolute;grid-column:2 / 3;grid-row:2 / 3;left:0;right:0;top:0;bottom:0'></i><i id=b style='position:absolute;grid-column:2 / 3;width:10px;height:10px;justify-self:end'></i>",
        );
        assert_eq!(rect(&p, "a"), [100., 30., 200., 40.]);
        // auto lines are the padding edges; justify-self aligns in the area
        assert_eq!(rect(&p, "b"), [290., 0., 10., 10.]);
    }

    #[test]
    fn content_alignment_moves_the_tracks() {
        let grid = |css: &str| {
            let geo = geometry_of(
                &format!(
                    r#"<body style="margin:0"><div style="display:grid;width:500px;height:300px;
                    grid-template-columns:100px 100px;grid-template-rows:50px;{css}">
                    <p style="margin:0"></p><p style="margin:0"></p></div>"#
                ),
                800,
                600,
            );
            (nth_rect(&geo, "p", 0), nth_rect(&geo, "p", 1))
        };
        let (a, b) = grid("justify-content:center;align-content:end");
        assert_eq!((a[0], a[1], b[0]), (150., 250., 250.));
        let (a, b) = grid("justify-content:space-between");
        assert_eq!((a[0], b[0]), (0., 400.));
        let (a, b) = grid("justify-content:space-evenly;column-gap:10px");
        // 290px over three spaces, in LayoutUnits
        assert_eq!((a[0], b[0]), (96.65625, 303.3125));
    }

    #[test]
    fn baseline_items_share_a_baseline() {
        let geo = geometry_of(
            r#"<body style="margin:0"><div style="display:grid;grid-template-columns:100px 100px;
            align-items:baseline;line-height:20px">
            <p style="margin:0">a</p><p style="margin:0;padding-top:30px">b</p>
            </div>"#,
            800,
            600,
        );
        let (a, b) = (nth_rect(&geo, "p", 0), nth_rect(&geo, "p", 1));
        // the first item moves down by the second's padding
        assert_eq!(a[1], 30.);
        assert_eq!(b[1], 0.);
    }

    #[test]
    fn an_item_that_hides_its_overflow_has_no_automatic_minimum() {
        let width = |css: &str| {
            let p = grid(
                "width:100px;grid-template-columns:1fr 1fr",
                &format!(
                    "<div id=x style='{css}'><p style='margin:0;width:200px'></p></div><div></div>"
                ),
            );
            rect(&p, "x")[2]
        };
        assert_eq!(width(""), 200.);
        assert_eq!(width("overflow:hidden"), 50.);
    }

    #[test]
    fn a_row_makes_room_for_the_shift_of_its_baselines() {
        let height = |align: &str| {
            let html = format!(
                "<body style='margin:0'><div id=g style='display:grid;grid-template-columns:100px 100px;line-height:20px;align-items:{align}'><p style='margin:0;padding-bottom:30px'>a</p><p style='margin:0;padding-top:30px'>b</p></div>"
            );
            rect(&html, "g")[3]
        };
        assert_eq!(height("start"), 50.);
        // the first item moves 30px down to share the second's baseline
        assert_eq!(height("baseline"), 80.);
    }
}
