//! CSS Grid as grid_layout_algorithm.cc and grid_track_sizing_algorithm.cc size it:
//! tracks grouped into sets between item lines and repeaters, intrinsic sizes from
//! item contributions, MaximizeTracks with equal distribution, ExpandFlexibleTracks
//! (fr sizes in raw LayoutUnits with the fractional leftover carried along) and
//! StretchAutoTracks; items placed by auto-placement and aligned in their areas.

use super::flex::{Align, Dist, initial_offset, parse_align, parse_content};
use super::tree::Kind;
use super::{Ctx, Frag, Lu, Space, bp, len_lu, margins};
use crate::style::Track;
use crate::value::Len;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Breadth {
    Fixed(Len),
    Auto,
    MinContent,
    MaxContent,
    Flex(f32),
}

#[derive(Clone, Copy, Debug)]
struct TrackDef {
    min: Breadth,
    max: Breadth,
}

fn breadth(t: &Track) -> Breadth {
    match t {
        Track::Px(v) => Breadth::Fixed(Len::Px(*v)),
        Track::Pct(p) => Breadth::Fixed(Len::Pct(*p)),
        Track::Fr(f) => Breadth::Flex(*f),
        Track::Auto => Breadth::Auto,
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
        other => {
            let b = breadth(other);
            TrackDef { min: b, max: b }
        }
    }
}

/// The explicit tracks with the repeater each belongs to.
fn expand(list: &[Track]) -> Vec<(TrackDef, usize)> {
    let mut out = Vec::new();
    for (r, t) in list.iter().enumerate() {
        match t {
            Track::Repeat(n, inner) => {
                for _ in 0..*n {
                    for it in inner {
                        out.push((def_of(it), r));
                    }
                }
            }
            other => out.push((def_of(other), r)),
        }
    }
    out
}

struct GItem {
    node: usize,
    col: (usize, usize),
    row: (usize, usize),
}

struct Set {
    def: TrackDef,
    count: usize,
    base: Lu,
    growth: Option<Lu>,
    incurred: Lu,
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
            Breadth::Auto | Breadth::MinContent | Breadth::MaxContent
        )
    }
}

/// Resolves a grid-line pair (as style.rs encodes it) to 0-based [start, end), or a
/// span for auto placement.
fn resolve_lines(v: Option<(i16, i16)>, explicit: usize) -> (Option<usize>, usize) {
    let line = |l: i16| -> usize {
        if l > 0 {
            (l - 1) as usize
        } else {
            (explicit as i16 + 1 + l).max(0) as usize
        }
    };
    match v {
        None => (None, 1),
        Some((0, span)) => (None, span.max(1) as usize),
        Some((s, e)) if e < 0 => (Some(line(s)), (-e) as usize),
        Some((s, e)) => {
            let a = line(s);
            let b = line(e - 1000);
            let (a, b) = if b < a { (b, a) } else { (a, b) };
            (Some(a), (b - a).max(1))
        }
    }
}

fn place(ctx: &Ctx, n: usize, ncols: usize, nrows_explicit: usize) -> (Vec<GItem>, usize, usize) {
    let mut kids: Vec<usize> = ctx.in_flow(n).collect();
    kids.sort_by_key(|&c| ctx.style(c).order);
    let mut out = Vec::new();
    let mut cols = ncols.max(1);
    let mut occupied: Vec<Vec<bool>> = Vec::new();
    let fits = |occ: &Vec<Vec<bool>>, r: usize, c: usize, rs: usize, cs: usize| -> bool {
        for rr in r..r + rs {
            for cc in c..c + cs {
                if occ
                    .get(rr)
                    .and_then(|row| row.get(cc))
                    .copied()
                    .unwrap_or(false)
                {
                    return false;
                }
            }
        }
        true
    };
    let mark = |occ: &mut Vec<Vec<bool>>, r: usize, c: usize, rs: usize, cs: usize, cols: usize| {
        while occ.len() < r + rs {
            occ.push(vec![false; cols]);
        }
        for row in occ.iter_mut() {
            if row.len() < cols {
                row.resize(cols, false);
            }
        }
        for rr in r..r + rs {
            for cc in c..c + cs {
                occ[rr][cc] = true;
            }
        }
    };
    // columns of the implicit grid from definite placements
    let resolved: Vec<_> = kids
        .iter()
        .map(|&c| {
            let s = ctx.style(c);
            // a named area: the rectangle its name covers in the container's areas
            if let (Some(name), Some(areas)) = (&s.grid_area, &ctx.style(n).grid_areas) {
                let cells: Vec<(usize, usize)> = areas
                    .iter()
                    .enumerate()
                    .flat_map(|(r, row)| {
                        row.iter()
                            .enumerate()
                            .filter(|(_, a)| *a == name)
                            .map(move |(c, _)| (r, c))
                    })
                    .collect();
                if let (Some(r0), Some(r1), Some(c0), Some(c1)) = (
                    cells.iter().map(|x| x.0).min(),
                    cells.iter().map(|x| x.0).max(),
                    cells.iter().map(|x| x.1).min(),
                    cells.iter().map(|x| x.1).max(),
                ) {
                    return ((Some(c0), c1 - c0 + 1), (Some(r0), r1 - r0 + 1));
                }
            }
            (
                resolve_lines(s.grid_column, ncols),
                resolve_lines(s.grid_row, nrows_explicit),
            )
        })
        .collect();
    for ((cs, cspan), _) in &resolved {
        if let Some(c0) = cs {
            cols = cols.max(c0 + cspan);
        } else {
            cols = cols.max(*cspan);
        }
    }
    // definite rows and columns first
    let mut placed: Vec<Option<(usize, usize, usize, usize)>> = vec![None; kids.len()];
    for (i, ((cs, cspan), (rs, rspan))) in resolved.iter().enumerate() {
        if let (Some(c0), Some(r0)) = (cs, rs) {
            mark(&mut occupied, *r0, *c0, *rspan, *cspan, cols);
            placed[i] = Some((*r0, *c0, *rspan, *cspan));
        }
    }
    // auto placement, row-major and sparse
    let (mut cr, mut cc) = (0usize, 0usize);
    for (i, ((cs, cspan), (rs, rspan))) in resolved.iter().enumerate() {
        if placed[i].is_some() {
            continue;
        }
        let (r, c) = match (cs, rs) {
            (Some(c0), None) => {
                if *c0 < cc {
                    cr += 1;
                }
                while !fits(&occupied, cr, *c0, *rspan, *cspan) {
                    cr += 1;
                }
                cc = *c0;
                (cr, *c0)
            }
            (None, Some(r0)) => {
                let mut c = 0;
                while !fits(&occupied, *r0, c, *rspan, *cspan) {
                    c += 1;
                }
                (*r0, c)
            }
            _ => loop {
                if cc + cspan > cols {
                    cc = 0;
                    cr += 1;
                    continue;
                }
                if fits(&occupied, cr, cc, *rspan, *cspan) {
                    break (cr, cc);
                }
                cc += 1;
            },
        };
        // an item placed past the last column widens the implicit grid
        cols = cols.max(c + cspan);
        mark(&mut occupied, r, c, *rspan, *cspan, cols);
        if cs.is_none() || rs.is_none() {
            cc = c + cspan;
            cr = r;
        }
        placed[i] = Some((r, c, *rspan, *cspan));
    }
    let mut rows = nrows_explicit;
    for (i, &c) in kids.iter().enumerate() {
        let (r, col, rs, cs) = placed[i].unwrap();
        rows = rows.max(r + rs);
        out.push(GItem {
            node: c,
            col: (col, col + cs),
            row: (r, r + rs),
        });
    }
    (out, cols, rows)
}

/// Sets: tracks between consecutive boundaries (item lines and repeater edges).
fn build_sets(
    defs: &[(TrackDef, usize)],
    total: usize,
    items: &[(usize, usize)],
    available: Option<Lu>,
) -> (Vec<Set>, Vec<usize>) {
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
    }
    bounds.push(defs.len().min(total));
    // implicit tracks are each their own repeater
    for i in defs.len()..total {
        bounds.push(i);
    }
    bounds.sort();
    bounds.dedup();
    let auto = TrackDef {
        min: Breadth::Auto,
        max: Breadth::Auto,
    };
    let mut sets = Vec::new();
    // line index → set index at that line
    let mut line_set = vec![0usize; total + 1];
    for w in bounds.windows(2) {
        let (a, b) = (w[0], w[1]);
        for l in a..b {
            line_set[l] = sets.len();
        }
        let mut def = defs.get(a).map(|d| d.0).unwrap_or(auto);
        // percentages against an indefinite size behave as auto
        if available.is_none() {
            if matches!(def.min, Breadth::Fixed(Len::Pct(_))) {
                def.min = Breadth::Auto;
            }
            if matches!(def.max, Breadth::Fixed(Len::Pct(_))) {
                def.max = Breadth::Auto;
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
    if sets.is_empty() {
        return Lu(0);
    }
    sets.iter()
        .map(|s| s.base + gutter * s.count as i32)
        .sum::<Lu>()
        - gutter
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
            s.growth = Some(s.growth.map_or(c, |g| g.max(c)));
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
                    sets[i].growth = Some(g + each);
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
        let flex: Vec<usize> = (sp.0..sp.1).filter(|&i| sets[i].is_flex()).collect();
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

fn contribution_w(ctx: &mut Ctx, c: usize, spans_auto_min: bool, special: bool) -> Contrib {
    let s = ctx.style(c);
    let m = margins(s, Lu(0));
    let (mn, mx) = ctx.contribution(c, Lu(0));
    let bpad = bp(s, Lu(0));
    let imin = if s.width != Len::Auto && !matches!(s.width, Len::Pct(_)) {
        mn
    } else if s.min_width != Len::Auto || !spans_auto_min || special || s.overflow_hidden {
        ctx.resolve_width(s.min_width, s, Lu(0), bpad)
            .unwrap_or(Lu(0))
            + m.h()
    } else {
        mn
    };
    (imin, mn, mx)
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
    items: &[GItem],
    ncols: usize,
    avail: Option<Lu>,
    constraint: Constraint,
    col_gap: Lu,
) -> (Vec<Set>, Vec<usize>) {
    let s = ctx.style(n);
    let defs = expand(&s.grid_template_columns);
    let spans_lines: Vec<(usize, usize)> = items.iter().map(|i| i.col).collect();
    let (mut sets, line_set) = build_sets(&defs, ncols, &spans_lines, avail);
    let spans: Vec<(usize, usize)> = items
        .iter()
        .map(|i| (line_set[i.col.0], line_set[i.col.1]))
        .collect();
    let mut contribs = Vec::new();
    for (k, it) in items.iter().enumerate() {
        let sp = spans[k];
        let auto_min = (sp.0..sp.1).any(|i| sets[i].def.min == Breadth::Auto);
        let flex = (sp.0..sp.1).any(|i| sets[i].is_flex());
        let tracks: usize = (sp.0..sp.1).map(|i| sets[i].count).sum();
        contribs.push(contribution_w(ctx, it.node, auto_min, flex && tracks > 1));
    }
    let stretch = matches!(
        s.justify_content.as_deref(),
        None | Some("normal") | Some("stretch")
    );
    size_tracks(
        &mut sets, col_gap, avail, constraint, &spans, &contribs, stretch,
    );
    (sets, spans.iter().flat_map(|&(a, b)| [a, b]).collect())
}

pub fn min_max(ctx: &mut Ctx, n: usize) -> (Lu, Lu) {
    let s = ctx.style(n);
    let (acols, arows) = areas_size(s);
    let ncols = expand(&s.grid_template_columns).len().max(acols);
    let nrows = expand(&s.grid_template_rows).len().max(arows);
    let (items, cols, _) = place(ctx, n, ncols, nrows);
    let (_, col_gap) = gaps(ctx, n, Lu(0), None);
    let (a, _) = column_sets(ctx, n, &items, cols, None, Constraint::MinContent, col_gap);
    let (b, _) = column_sets(ctx, n, &items, cols, None, Constraint::MaxContent, col_gap);
    (total_size(&a, col_gap), total_size(&b, col_gap))
}

fn offsets(sets: &[Set], gutter: Lu, start: Lu) -> Vec<Lu> {
    let mut v = vec![start];
    let mut x = start;
    for s in sets {
        x += s.base + gutter * s.count as i32;
        v.push(x);
    }
    v
}

/// The content-distribution start offset and the gutter it widens to (justify-content
/// and align-content over the tracks, as ComputeContentDistribution does): free space
/// shifts or spreads the tracks instead of piling up after the last one.
fn content_offsets(v: Option<&str>, free: Lu, sets: &[Set], gap: Lu) -> (Lu, Lu) {
    let n: usize = sets.iter().map(|s| s.count).sum();
    let d = parse_content(v);
    let start = initial_offset(d, free, n, false);
    let n = n as i32;
    let between = if free > Lu(0) {
        match d.0 {
            Dist::Between if n > 1 => free / (n - 1),
            Dist::Around if n > 0 => free / n,
            Dist::Evenly => free / (n + 1),
            _ => Lu(0),
        }
    } else {
        Lu(0)
    };
    (start, gap + between)
}

fn self_align(v: Option<&str>, fallback: Option<&str>) -> Option<Align> {
    let v = v.filter(|v| *v != "auto").or(fallback).unwrap_or("normal");
    if v == "normal" || v == "legacy" {
        return None;
    }
    Some(parse_align(v))
}

pub fn layout(ctx: &mut Ctx, n: usize, space: &Space) -> Frag {
    let s = ctx.style(n);
    let w = ctx.inline_size(n, space);
    let bpad = bp(s, space.avail_w);
    let inner_w = (w - bpad.h()).clamp_negative_to_zero();
    let definite_h = ctx.definite_height(n, space, bpad);
    let inner_h = definite_h.map(|h| (h - bpad.v()).clamp_negative_to_zero());
    let (row_gap, col_gap) = gaps(ctx, n, inner_w, inner_h);
    let (acols, arows) = areas_size(s);
    let ncols = expand(&s.grid_template_columns).len().max(acols);
    let row_defs = expand(&s.grid_template_rows);
    let (items, cols, rows) = place(ctx, n, ncols, row_defs.len().max(arows));
    let (csets, cspans) = column_sets(
        ctx,
        n,
        &items,
        cols,
        Some(inner_w),
        Constraint::Layout,
        col_gap,
    );
    let (col_start, col_gutter) = content_offsets(
        s.justify_content.as_deref(),
        inner_w - total_size(&csets, col_gap),
        &csets,
        col_gap,
    );
    let col_off = offsets(&csets, col_gutter, col_start);
    let area_w = |k: usize| -> (Lu, Lu) {
        let (a, b) = (cspans[2 * k], cspans[2 * k + 1]);
        (col_off[a], col_off[b] - col_gutter - col_off[a])
    };
    // rows: contributions are the items' block sizes at their column widths
    let row_spans_lines: Vec<(usize, usize)> = items.iter().map(|i| i.row).collect();
    let (mut rsets, line_set) = build_sets(&row_defs, rows, &row_spans_lines, inner_h);
    let rspans: Vec<(usize, usize)> = items
        .iter()
        .map(|i| (line_set[i.row.0], line_set[i.row.1]))
        .collect();
    let mut contribs = Vec::new();
    for (k, it) in items.iter().enumerate() {
        let (_, aw) = area_w(k);
        let sp = item_space(ctx, n, it.node, aw, None, None);
        let f = ctx.layout(it.node, &sp).frag;
        let m = margins(ctx.style(it.node), aw);
        let h = f.h + m.v();
        contribs.push((h, h, h));
    }
    let stretch_rows = matches!(
        s.align_content.as_deref(),
        None | Some("normal") | Some("stretch")
    );
    size_tracks(
        &mut rsets,
        row_gap,
        inner_h,
        Constraint::Layout,
        &rspans,
        &contribs,
        stretch_rows,
    );
    let content_h = total_size(&rsets, row_gap);
    let h = ctx.block_size(n, space, content_h, bpad);
    let mut frag = Frag::new(n, w, h);
    frag.intrinsic_h = content_h + bpad.v();
    let (row_start, row_gutter) = content_offsets(
        s.align_content.as_deref(),
        h - bpad.v() - content_h,
        &rsets,
        row_gap,
    );
    let row_off = offsets(&rsets, row_gutter, row_start);
    let area = |k: usize| {
        let (ax, aw) = area_w(k);
        let (ra, rb) = rspans[k];
        (ax, aw, row_off[ra], row_off[rb] - row_gutter - row_off[ra])
    };
    // baseline-sharing groups: items aligned to their first baseline in the same start
    // row share the largest ascent, to their last baseline in the same end row the
    // largest descent
    let mut shared: std::collections::HashMap<(usize, bool), Lu> = Default::default();
    for (k, it) in items.iter().enumerate() {
        let cs = ctx.style(it.node);
        let last = match self_align(cs.align_self.as_deref(), s.align_items.as_deref()) {
            Some(Align::Baseline) => false,
            Some(Align::LastBaseline) => true,
            _ => continue,
        };
        let (_, aw, _, ah) = area(k);
        let sp = item_space(ctx, n, it.node, aw, Some(ah), Some(ah));
        let f = ctx.layout(it.node, &sp).frag;
        let m = margins(cs, aw);
        let (key, v) = if last {
            let lb = f.last_baseline.unwrap_or(f.h);
            (rspans[k].1, f.h - lb + m.bottom)
        } else {
            (rspans[k].0, m.top + f.first_baseline.unwrap_or(f.h))
        };
        let e = shared.entry((key, last)).or_insert(v);
        *e = (*e).max(v);
    }
    for (k, it) in items.iter().enumerate() {
        let (ax, aw, ay, ah) = area(k);
        let sp = item_space(ctx, n, it.node, aw, Some(ah), Some(ah));
        let mut f = ctx.layout(it.node, &sp).frag;
        let cs = ctx.style(it.node);
        let m = margins(cs, aw);
        let js = self_align(cs.justify_self.as_deref(), s.justify_items.as_deref());
        let al = self_align(cs.align_self.as_deref(), s.align_items.as_deref());
        let auto_v = cs.margin[0] == Len::Auto || cs.margin[2] == Len::Auto;
        let baseline_y = match al {
            Some(Align::Baseline) if !auto_v => {
                let asc = m.top + f.first_baseline.unwrap_or(f.h);
                Some(m.top + shared[&(rspans[k].0, false)] - asc)
            }
            Some(Align::LastBaseline) if !auto_v => {
                let desc = f.h - f.last_baseline.unwrap_or(f.h) + m.bottom;
                Some(ah - m.bottom - f.h - (shared[&(rspans[k].1, true)] - desc))
            }
            _ => None,
        };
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
    for c in ctx.tree.boxes[n].children.clone() {
        if ctx.tree.boxes[c].is_oof() {
            frag.oof.push((c, bpad.left, bpad.top));
        }
    }
    frag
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
    let stretch_w = match js {
        None => !replaced,
        Some(Align::Stretch) => true,
        _ => false,
    } && cs.width == Len::Auto
        && cs.margin[1] != Len::Auto
        && cs.margin[3] != Len::Auto;
    let stretch_h = match al {
        None => !replaced,
        Some(Align::Stretch) => true,
        _ => false,
    } && cs.height == Len::Auto
        && cs.margin[0] != Len::Auto
        && cs.margin[2] != Len::Auto;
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
        shrink: true,
        new_fc: true,
        fixed_h_definite: true,
        block_indefinite: false,
    }
}

/// The explicit grid grid-template-areas implies: (columns, rows).
fn areas_size(s: &crate::style::Computed) -> (usize, usize) {
    s.grid_areas
        .as_ref()
        .map_or((0, 0), |a| (a.first().map_or(0, |r| r.len()), a.len()))
}

#[cfg(test)]
mod tests {
    use super::super::tests::{geometry_of, rect};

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
            (rect(&geo, "p", 0), rect(&geo, "p", 1))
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
        let (a, b) = (rect(&geo, "p", 0), rect(&geo, "p", 1));
        // the first item moves down by the second's padding
        assert_eq!(a[1], 30.);
        assert_eq!(b[1], 0.);
    }
}
