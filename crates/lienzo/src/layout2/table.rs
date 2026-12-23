//! Tables (CSS 2.1 §17, CSS Tables 3 as Blink's table layout follows it): row groups,
//! rows and cells with colspan/rowspan, columns sized from column elements and the
//! cells' constraints by the auto or the fixed table layout, border-spacing, and cells
//! aligned by vertical-align.
//!
//! Collapsed borders are resolved once the box tree is built (`collapse_borders`).
//! Not yet: baseline alignment (as top).

use super::*;
use crate::style::{Display, RowGroup};
use crate::value::{Color, LineStyle};
use std::rc::Rc;
use tree::Kind;

struct Cell {
    node: usize,
    row: usize,
    col: usize,
    rows: usize,
    cols: usize,
}

/// A row group as laid out: its box (None for an anonymous one) and its rows.
struct Group {
    node: Option<usize>,
    rows: Vec<Option<usize>>,
}

struct Structure {
    groups: Vec<Group>,
    cells: Vec<Cell>,
    nrows: usize,
    ncols: usize,
    captions: Vec<usize>,
}

/// The table's row groups (first header group first, first footer group last), their rows
/// and the cells placed on the grid.
fn structure(tree: &tree::Tree, n: usize) -> Structure {
    let in_flow = |b: usize| {
        tree.boxes[b]
            .children
            .iter()
            .copied()
            .filter(move |&c| !tree.boxes[c].is_oof() && !tree.boxes[c].is_float())
    };
    let style = |b: usize| -> &Computed { &tree.boxes[b].style };
    let mut captions = Vec::new();
    let mut groups: Vec<(Option<RowGroup>, Group)> = Vec::new();
    // rows of an anonymous group, cells of an anonymous row
    let mut loose_rows: Vec<Option<usize>> = Vec::new();
    let mut row_cells: Vec<Vec<usize>> = Vec::new();
    let mut loose_cells: Vec<usize> = Vec::new();
    let flush_cells = |loose_cells: &mut Vec<usize>,
                       loose_rows: &mut Vec<Option<usize>>,
                       row_cells: &mut Vec<Vec<usize>>| {
        if !loose_cells.is_empty() {
            loose_rows.push(None);
            row_cells.push(std::mem::take(loose_cells));
        }
    };
    let mut all_rows: Vec<(usize, Option<usize>, Vec<usize>)> = Vec::new(); // (group index, row, cells)
    let push_group = |groups: &mut Vec<(Option<RowGroup>, Group)>,
                      all_rows: &mut Vec<(usize, Option<usize>, Vec<usize>)>,
                      kind: Option<RowGroup>,
                      node: Option<usize>,
                      rows: Vec<Option<usize>>,
                      cells: Vec<Vec<usize>>| {
        let gi = groups.len();
        for (r, c) in rows.iter().zip(cells) {
            all_rows.push((gi, *r, c));
        }
        groups.push((kind, Group { node, rows }));
    };
    let row_kids = |r: usize| -> Vec<usize> { in_flow(r).collect() };
    for c in in_flow(n).collect::<Vec<_>>() {
        match style(c).display {
            Display::TableCaption => captions.push(c),
            Display::TableColumn | Display::None => {}
            Display::TableRowGroup(kind) => {
                flush_cells(&mut loose_cells, &mut loose_rows, &mut row_cells);
                if !loose_rows.is_empty() {
                    push_group(
                        &mut groups,
                        &mut all_rows,
                        None,
                        None,
                        std::mem::take(&mut loose_rows),
                        std::mem::take(&mut row_cells),
                    );
                }
                let mut rows = Vec::new();
                let mut cells = Vec::new();
                let mut stray = Vec::new();
                for r in in_flow(c).collect::<Vec<_>>() {
                    if style(r).display == Display::TableRow {
                        if !stray.is_empty() {
                            rows.push(None);
                            cells.push(std::mem::take(&mut stray));
                        }
                        rows.push(Some(r));
                        cells.push(row_kids(r));
                    } else {
                        stray.push(r);
                    }
                }
                if !stray.is_empty() {
                    rows.push(None);
                    cells.push(stray);
                }
                push_group(&mut groups, &mut all_rows, Some(kind), Some(c), rows, cells);
            }
            Display::TableRow => {
                flush_cells(&mut loose_cells, &mut loose_rows, &mut row_cells);
                loose_rows.push(Some(c));
                row_cells.push(row_kids(c));
            }
            _ => loose_cells.push(c),
        }
    }
    flush_cells(&mut loose_cells, &mut loose_rows, &mut row_cells);
    if !loose_rows.is_empty() {
        push_group(
            &mut groups,
            &mut all_rows,
            None,
            None,
            loose_rows,
            row_cells,
        );
    }
    // the first header group goes first and the first footer group last
    let mut order: Vec<usize> = (0..groups.len()).collect();
    if let Some(h) = groups.iter().position(|g| g.0 == Some(RowGroup::Header)) {
        order.retain(|&i| i != h);
        order.insert(0, h);
    }
    if let Some(f) = groups.iter().position(|g| g.0 == Some(RowGroup::Footer)) {
        order.retain(|&i| i != f);
        order.push(f);
    }
    // the grid: each row's cells take the first free columns; rowspans stop at their group
    let mut cells = Vec::new();
    let mut occupied: Vec<Vec<bool>> = Vec::new();
    let mut out_groups = Vec::new();
    let mut row = 0;
    let mut ncols = 0;
    for &gi in &order {
        let first = row;
        let g_rows: Vec<&(usize, Option<usize>, Vec<usize>)> =
            all_rows.iter().filter(|r| r.0 == gi).collect();
        let last = first + g_rows.len();
        for (_, _, row_cells) in &g_rows {
            let mut col = 0;
            for &c in row_cells {
                let s = style(c);
                let (cs, rs) = (
                    s.colspan.max(1) as usize,
                    (s.rowspan.max(1) as usize).min(last - row),
                );
                while occupied
                    .get(row)
                    .and_then(|r| r.get(col))
                    .copied()
                    .unwrap_or(false)
                {
                    col += 1;
                }
                for rr in row..row + rs {
                    while occupied.len() <= rr {
                        occupied.push(Vec::new());
                    }
                    let r = &mut occupied[rr];
                    if r.len() < col + cs {
                        r.resize(col + cs, false);
                    }
                    for v in &mut r[col..col + cs] {
                        *v = true;
                    }
                }
                cells.push(Cell {
                    node: c,
                    row,
                    col,
                    rows: rs,
                    cols: cs,
                });
                col += cs;
                ncols = ncols.max(col);
            }
            row += 1;
        }
        let (_, g) = &groups[gi];
        out_groups.push(Group {
            node: g.node,
            rows: g.rows.clone(),
        });
    }
    Structure {
        groups: out_groups,
        cells,
        nrows: row,
        ncols,
        captions,
    }
}

/// The collapsing border model (CSS 2 §17.6.2): each cell side's border is the winner
/// among the borders that meet there (the cell's, its neighbor's, the rows', row
/// groups', columns' and the table's): visible over none, wider, by style, then
/// cell, row, row group, column, table, and the top or left one. Cells take half of
/// each as their border, the table half of its outer edges; each edge is painted once,
/// by the cell below or to the right of it (the last row and column paint their outer
/// edges too).
pub fn collapse_borders(tree: &mut tree::Tree) {
    let tables: Vec<usize> = (0..tree.boxes.len())
        .filter(|&b| {
            tree.boxes[b].style.display.is_table()
                && tree.boxes[b].style.border_collapse
                && matches!(tree.boxes[b].kind, Kind::Element | Kind::Anon)
        })
        .collect();
    for t in tables {
        let st = structure(tree, t);
        if st.cells.is_empty() {
            continue;
        }
        let (nrows, ncols) = (st.nrows, st.ncols);
        // the row box and group box of each grid row
        let mut row_box = vec![None; nrows];
        let mut group_box = vec![None; nrows];
        let mut group_first = vec![false; nrows];
        let mut group_last = vec![false; nrows];
        let mut r = 0;
        for g in &st.groups {
            for (k, row) in g.rows.iter().enumerate() {
                if r < nrows {
                    row_box[r] = *row;
                    group_box[r] = g.node;
                    group_first[r] = k == 0;
                    group_last[r] = k + 1 == g.rows.len();
                }
                r += 1;
            }
        }
        // column and column group boxes per column
        let mut col_box: Vec<Option<usize>> = Vec::new();
        let mut colgroup_box: Vec<Option<usize>> = Vec::new();
        let kids: Vec<usize> = tree.boxes[t].children.clone();
        for c in kids {
            let s = &tree.boxes[c].style;
            if s.display != Display::TableColumn {
                continue;
            }
            let cols: Vec<usize> = tree.boxes[c]
                .children
                .iter()
                .copied()
                .filter(|&k| tree.boxes[k].style.display == Display::TableColumn)
                .collect();
            if cols.is_empty() {
                for _ in 0..s.colspan.max(1) {
                    col_box.push(None);
                    colgroup_box.push(Some(c));
                }
            } else {
                for k in cols {
                    for _ in 0..tree.boxes[k].style.colspan.max(1) {
                        col_box.push(Some(k));
                        colgroup_box.push(Some(c));
                    }
                }
            }
        }
        let mut at: Vec<Vec<Option<usize>>> = vec![vec![None; ncols]; nrows];
        for (i, c) in st.cells.iter().enumerate() {
            for row in at.iter_mut().take((c.row + c.rows).min(nrows)).skip(c.row) {
                for cell in row.iter_mut().take((c.col + c.cols).min(ncols)).skip(c.col) {
                    *cell = Some(i);
                }
            }
        }
        // a candidate: (visible, width, rank of the style, priority), its color and style
        type Cand = ((bool, f32, u8, u8), Color, LineStyle);
        let cand = |b: usize, side: usize, prio: u8| -> Cand {
            let s = &tree.boxes[b].style;
            let w = match s.border_style[side] {
                Some(_) => s.border_spec[side],
                None => 0.,
            };
            let style = s.border_style[side].unwrap_or_default();
            let rank = match style {
                LineStyle::Double => 7,
                LineStyle::Solid => 6,
                LineStyle::Dashed => 5,
                LineStyle::Dotted => 4,
                LineStyle::Ridge => 3,
                LineStyle::Outset => 2,
                LineStyle::Groove => 1,
                LineStyle::Inset => 0,
            };
            ((w > 0., w, rank, prio), s.border_paint(side), style)
        };
        let best = |v: Vec<Cand>| -> (f32, Color, LineStyle) {
            let w = v
                .into_iter()
                .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
                .unwrap();
            (if w.0.0 { w.0.1 } else { 0. }, w.1, w.2)
        };
        let mut resolved: Vec<[(f32, Color, LineStyle); 4]> = Vec::new();
        for c in &st.cells {
            let (r0, r1, c0, c1) = (
                c.row,
                (c.row + c.rows).min(nrows) - 1,
                c.col,
                (c.col + c.cols).min(ncols) - 1,
            );
            let mut sides = [(0., Color::BLACK, LineStyle::Solid); 4];
            for (side, slot) in sides.iter_mut().enumerate() {
                let mut v = vec![cand(c.node, side, 6)];
                let opp = (side + 2) % 4;
                // the neighbor across the edge (the top or left one wins ties)
                let nb = match side {
                    0 => r0.checked_sub(1).and_then(|r| at[r][c0]),
                    1 => at[r0].get(c1 + 1).copied().flatten(),
                    2 => at.get(r1 + 1).and_then(|row| row[c0]),
                    _ => c0.checked_sub(1).and_then(|k| at[r0][k]),
                };
                if let Some(nb) = nb {
                    let p = if side == 0 || side == 3 { 7 } else { 5 };
                    v.push(cand(st.cells[nb].node, opp, p));
                }
                let edge_row = |v: &mut Vec<Cand>, r: usize, sd: usize| {
                    if let Some(rb) = row_box[r] {
                        v.push(cand(rb, sd, 4));
                    }
                };
                match side {
                    0 | 2 => {
                        let r = if side == 0 { r0 } else { r1 };
                        edge_row(&mut v, r, side);
                        let other = if side == 0 {
                            r.checked_sub(1)
                        } else {
                            Some(r + 1).filter(|&x| x < nrows)
                        };
                        if let Some(o) = other {
                            edge_row(&mut v, o, opp);
                        }
                        let at_group_edge = if side == 0 {
                            group_first[r]
                        } else {
                            group_last[r]
                        };
                        if at_group_edge {
                            if let Some(g) = group_box[r] {
                                v.push(cand(g, side, 3));
                            }
                            if let Some(o) = other
                                && let Some(g) = group_box[o]
                            {
                                v.push(cand(g, opp, 3));
                            }
                        }
                        if other.is_none() {
                            for k in c0..=c1 {
                                if let Some(Some(cb)) = col_box.get(k) {
                                    v.push(cand(*cb, side, 2));
                                }
                                if let Some(Some(gb)) = colgroup_box.get(k) {
                                    v.push(cand(*gb, side, 1));
                                }
                            }
                            v.push(cand(t, side, 0));
                        }
                    }
                    _ => {
                        let k = if side == 3 { c0 } else { c1 };
                        if let Some(Some(cb)) = col_box.get(k) {
                            v.push(cand(*cb, side, 2));
                        }
                        let other = if side == 3 {
                            k.checked_sub(1)
                        } else {
                            Some(k + 1).filter(|&x| x < ncols)
                        };
                        if let Some(o) = other
                            && let Some(Some(cb)) = col_box.get(o)
                        {
                            v.push(cand(*cb, opp, 2));
                        }
                        let group_edge = |k: usize, o: Option<usize>| {
                            o.is_none_or(|o| {
                                colgroup_box.get(o).copied().flatten()
                                    != colgroup_box.get(k).copied().flatten()
                            })
                        };
                        if group_edge(k, other) {
                            if let Some(Some(gb)) = colgroup_box.get(k) {
                                v.push(cand(*gb, side, 1));
                            }
                            if let Some(o) = other
                                && let Some(Some(gb)) = colgroup_box.get(o)
                            {
                                v.push(cand(*gb, opp, 1));
                            }
                        }
                        if other.is_none() {
                            for (r, g) in group_box.iter().enumerate().take(r1 + 1).skip(r0) {
                                edge_row(&mut v, r, side);
                                if let Some(g) = *g {
                                    v.push(cand(g, side, 3));
                                }
                            }
                            v.push(cand(t, side, 0));
                        }
                    }
                }
                *slot = best(v);
            }
            resolved.push(sides);
        }
        // the table's border: half of the widest outer edge on each side
        let mut outer = [0f32; 4];
        for (c, sd) in st.cells.iter().zip(&resolved) {
            if c.row == 0 {
                outer[0] = outer[0].max(sd[0].0);
            }
            if c.col + c.cols >= ncols {
                outer[1] = outer[1].max(sd[1].0);
            }
            if c.row + c.rows >= nrows {
                outer[2] = outer[2].max(sd[2].0);
            }
            if c.col == 0 {
                outer[3] = outer[3].max(sd[3].0);
            }
        }
        for (c, sd) in st.cells.iter().zip(&resolved) {
            let paints = [true, c.col + c.cols >= ncols, c.row + c.rows >= nrows, true];
            let mut s = (*tree.boxes[c.node].style).clone();
            s.border_width = sd.map(|x| x.0 / 2.);
            s.collapsed = Some(std::sync::Arc::new(crate::style::Collapsed {
                sides: *sd,
                paints,
            }));
            tree.boxes[c.node].style = Rc::new(s);
        }
        let none = std::sync::Arc::new(crate::style::Collapsed {
            sides: [(0., Color::BLACK, LineStyle::Solid); 4],
            paints: [false; 4],
        });
        let mut s = (*tree.boxes[t].style).clone();
        s.border_width = outer.map(|w| w / 2.);
        s.collapsed = Some(none.clone());
        tree.boxes[t].style = Rc::new(s);
        // rows, groups and columns draw no borders of their own
        let parts: Vec<usize> = row_box
            .iter()
            .chain(group_box.iter())
            .chain(col_box.iter())
            .chain(colgroup_box.iter())
            .flatten()
            .copied()
            .collect();
        for b in parts {
            if tree.boxes[b].style.collapsed.is_none() {
                let mut s = (*tree.boxes[b].style).clone();
                s.border_width = [0.; 4];
                s.collapsed = Some(none.clone());
                tree.boxes[b].style = Rc::new(s);
            }
        }
    }
}

/// border-spacing as LayoutUnits (none under border-collapse: collapse).
fn spacing(s: &Computed) -> (Lu, Lu) {
    if s.border_collapse {
        (Lu(0), Lu(0))
    } else {
        (
            Lu::from_f32(s.border_spacing.0),
            Lu::from_f32(s.border_spacing.1),
        )
    }
}

/// A column's inline constraints (NGTableTypes::Column): min and max-content widths
/// (border boxes), a percentage, and whether a fixed width constrains it.
#[derive(Clone, Copy, Debug, Default)]
struct Col {
    min: Lu,
    max: Lu,
    pct: Option<f32>,
    constrained: bool,
}

impl Col {
    /// Takes in a cell's (or a column element's) constraints.
    fn encompass(&mut self, c: Col) {
        if self.constrained {
            if c.constrained {
                self.max = self.max.max(c.max);
            }
        } else if c.constrained {
            self.constrained = true;
            self.max = c.max;
        } else {
            self.max = self.max.max(c.max);
        }
        self.min = self.min.max(c.min);
        self.max = self.max.max(self.min);
        if let Some(p) = c.pct {
            self.pct = Some(self.pct.unwrap_or(0.).max(p));
        }
    }
}

/// The widths <col> and <colgroup> give each column (a group's for its columns without
/// one of their own).
fn column_elements(ctx: &Ctx, n: usize) -> Vec<Len> {
    let mut out = Vec::new();
    for c in ctx.in_flow(n).collect::<Vec<_>>() {
        let s = ctx.style(c);
        if s.display != Display::TableColumn {
            continue;
        }
        let cols: Vec<usize> = ctx
            .in_flow(c)
            .filter(|&k| ctx.style(k).display == Display::TableColumn)
            .collect();
        if cols.is_empty() {
            for _ in 0..s.colspan.max(1) {
                out.push(s.width);
            }
        } else {
            for k in cols {
                let ks = ctx.style(k);
                let w = if matches!(ks.width, Len::Auto | Len::Size(_)) {
                    s.width
                } else {
                    ks.width
                };
                for _ in 0..ks.colspan.max(1) {
                    out.push(w);
                }
            }
        }
    }
    out
}

/// A cell's constraints: its min and max-content border box widths, a fixed width that
/// constrains it (never under its min-content), or a percentage.
fn cell_constraint(ctx: &mut Ctx, c: usize) -> Col {
    let (mn, mx) = ctx.min_max(c);
    let s = ctx.style(c);
    let bpad = bp(s, Lu(0));
    let min_w = ctx
        .resolve_width(s.min_width, s, Lu(0), bpad)
        .filter(|_| !matches!(s.min_width, Len::Pct(_)));
    let mn = mn.max(min_w.unwrap_or(Lu(0)));
    // a fixed max-width caps both (Blink's ComputeCellInlineConstraints)
    let max_w = ctx
        .resolve_width(s.max_width, s, Lu(0), bpad)
        .filter(|_| matches!(s.max_width, Len::Px(_)));
    let (mn, mx) = match max_w {
        Some(m) => (mn.min(m), mx.min(m)),
        None => (mn, mx),
    };
    match s.width {
        Len::Px(w) => {
            let w = if s.box_sizing_border {
                Lu::from_f32(w).max(bpad.h())
            } else {
                Lu::from_f32(w) + bpad.h()
            };
            Col {
                min: mn,
                max: mn.max(w),
                pct: None,
                constrained: true,
            }
        }
        Len::Pct(p) => Col {
            min: mn,
            max: mx.max(mn),
            pct: Some(p.max(0.)),
            constrained: false,
        },
        _ => Col {
            min: mn,
            max: mx.max(mn),
            pct: None,
            constrained: false,
        },
    }
}

/// Each column's constraints: from column elements, then single-column cells, then
/// what spanning cells still need, spread by the columns' max-content.
fn columns(ctx: &mut Ctx, n: usize, st: &Structure, hsp: Lu) -> Vec<Col> {
    let elems = column_elements(ctx, n);
    let ncols = st.ncols.max(elems.len());
    let mut cols = vec![Col::default(); ncols];
    for (j, w) in elems.iter().enumerate() {
        match *w {
            Len::Px(v) => cols[j].encompass(Col {
                min: Lu::from_f32(v),
                max: Lu::from_f32(v),
                pct: None,
                constrained: true,
            }),
            Len::Pct(p) => cols[j].pct = Some(p.max(0.)),
            _ => {}
        }
    }
    let cell_cs: Vec<Col> = st
        .cells
        .iter()
        .map(|c| cell_constraint(ctx, c.node))
        .collect();
    for (c, cc) in st.cells.iter().zip(&cell_cs) {
        if c.cols == 1 {
            cols[c.col].encompass(*cc);
        }
    }
    for (c, cc) in st.cells.iter().zip(&cell_cs) {
        if c.cols == 1 {
            continue;
        }
        let span = c.col..c.col + c.cols;
        let inner = hsp * (c.cols as i32 - 1);
        let weights: Vec<f32> = span.clone().map(|j| cols[j].max.to_f32()).collect();
        for want_max in [false, true] {
            let target = if want_max { cc.max } else { cc.min };
            let have: Lu = cols[span.clone()]
                .iter()
                .map(|k| if want_max { k.max } else { k.min })
                .fold(Lu(0), |a, b| a + b)
                + inner;
            if target > have {
                let mut v: Vec<Lu> = cols[span.clone()]
                    .iter()
                    .map(|k| if want_max { k.max } else { k.min })
                    .collect();
                distribute(&mut v, target - have, &weights);
                for (k, j) in span.clone().enumerate() {
                    if want_max {
                        cols[j].max = v[k];
                    } else {
                        cols[j].min = v[k];
                    }
                }
            }
        }
        // a spanning cell's percentage spreads over the columns without one
        if let Some(p) = cc.pct {
            let have: f32 = cols[span.clone()].iter().filter_map(|k| k.pct).sum();
            let free: Vec<usize> = span.clone().filter(|&j| cols[j].pct.is_none()).collect();
            if p > have && !free.is_empty() {
                let total_max: f32 = free.iter().map(|&j| cols[j].max.to_f32()).sum();
                for &j in &free {
                    let share = if total_max > 0. {
                        cols[j].max.to_f32() / total_max
                    } else {
                        1. / free.len() as f32
                    };
                    cols[j].pct = Some((p - have) * share);
                }
            }
        }
    }
    for c in &mut cols {
        c.max = c.max.max(c.min);
    }
    // percentages past 100% in total are cut, from the last column back
    let mut total = 0f32;
    for c in &mut cols {
        if let Some(p) = c.pct {
            let q = p.min((100. - total).max(0.));
            total += q;
            c.pct = Some(q);
        }
    }
    cols
}

/// Adds `extra` over `cols` in proportion to `weights` (evenly when they are all zero).
fn distribute(cols: &mut [Lu], extra: Lu, weights: &[f32]) {
    let total: f32 = weights.iter().sum();
    let n = cols.len();
    let mut given = Lu(0);
    for (i, c) in cols.iter_mut().enumerate() {
        let share = if i + 1 == n {
            extra - given
        } else if total > 0. {
            Lu::from_f32(extra.to_f32() * weights[i] / total)
        } else {
            Lu::from_f32(extra.to_f32() / n as f32)
        };
        *c += share;
        given += share;
    }
}

/// The auto layout's column widths for `target`, the width the columns share
/// (CSS Tables 3 §3.9.3 and DistributeInlineSizeToComputedInlineSizeAuto): between the
/// min-content, percentage, specified and max-content guesses, then any excess to the
/// auto columns, else the fixed ones, else the percentage ones.
fn auto_widths(cols: &[Col], target: Lu) -> Vec<Lu> {
    let n = cols.len();
    let sum = |f: &dyn Fn(&Col) -> Lu| cols.iter().map(f).fold(Lu(0), |a, b| a + b);
    let pct_w = |c: &Col| {
        c.pct
            .map(|p| Lu::from_f32(target.to_f32() * p / 100.).max(c.min))
    };
    let min_guess = sum(&|c| c.min);
    if target <= min_guess || n == 0 {
        return cols.iter().map(|c| c.min).collect();
    }
    let pct_guess = sum(&|c| pct_w(c).unwrap_or(c.min));
    let fixed_guess = sum(&|c| pct_w(c).unwrap_or(if c.constrained { c.max } else { c.min }));
    let max_guess = sum(&|c| pct_w(c).unwrap_or(c.max));
    let lerp = |from: &dyn Fn(&Col) -> Lu, to: &dyn Fn(&Col) -> Lu, lo: Lu, hi: Lu| -> Vec<Lu> {
        let f = if hi > lo {
            (target - lo).to_f32() / (hi - lo).to_f32()
        } else {
            0.
        };
        let mut out: Vec<Lu> = cols
            .iter()
            .map(|c| from(c) + Lu::from_f32((to(c) - from(c)).to_f32() * f))
            .collect();
        // what rounding left over goes to the last column that grows
        let given = out.iter().copied().fold(Lu(0), |a, b| a + b);
        if let Some(k) = (0..n).rev().find(|&k| to(&cols[k]) > from(&cols[k])) {
            out[k] += target - given;
        }
        out
    };
    if target <= pct_guess {
        return lerp(
            &|c| c.min,
            &|c| pct_w(c).unwrap_or(c.min),
            min_guess,
            pct_guess,
        );
    }
    if target <= fixed_guess {
        return lerp(
            &|c| pct_w(c).unwrap_or(c.min),
            &|c| pct_w(c).unwrap_or(if c.constrained { c.max } else { c.min }),
            pct_guess,
            fixed_guess,
        );
    }
    if target <= max_guess {
        return lerp(
            &|c| pct_w(c).unwrap_or(if c.constrained { c.max } else { c.min }),
            &|c| pct_w(c).unwrap_or(c.max),
            fixed_guess,
            max_guess,
        );
    }
    let mut out: Vec<Lu> = cols.iter().map(|c| pct_w(c).unwrap_or(c.max)).collect();
    let excess = target - max_guess;
    let auto: Vec<usize> = (0..n)
        .filter(|&j| cols[j].pct.is_none() && !cols[j].constrained)
        .collect();
    let fixed: Vec<usize> = (0..n)
        .filter(|&j| cols[j].pct.is_none() && cols[j].constrained)
        .collect();
    let pcts: Vec<usize> = (0..n).filter(|&j| cols[j].pct.is_some()).collect();
    let (group, weights): (Vec<usize>, Vec<f32>) = if !auto.is_empty() {
        (
            auto.clone(),
            auto.iter().map(|&j| cols[j].max.to_f32()).collect(),
        )
    } else if !fixed.is_empty() {
        (
            fixed.clone(),
            fixed.iter().map(|&j| cols[j].max.to_f32()).collect(),
        )
    } else if !pcts.is_empty() {
        (
            pcts.clone(),
            pcts.iter().map(|&j| cols[j].pct.unwrap_or(0.)).collect(),
        )
    } else {
        ((0..n).collect(), vec![0.; n])
    };
    let mut v: Vec<Lu> = group.iter().map(|&j| out[j]).collect();
    distribute(&mut v, excess, &weights);
    for (k, &j) in group.iter().enumerate() {
        out[j] = v[k];
    }
    out
}

/// table-layout: fixed (CSS Tables 3 §3.9.2): widths from the column elements and the
/// first row's cells only; what is left goes to the auto columns, else to the others
/// in proportion. The columns may make the table wider than `target`.
fn fixed_widths(ctx: &mut Ctx, n: usize, st: &Structure, target: Lu, hsp: Lu) -> Vec<Lu> {
    let elems = column_elements(ctx, n);
    let ncols = st.ncols.max(elems.len());
    let mut spec: Vec<Option<Lu>> = vec![None; ncols];
    let resolve = |l: Len| -> Option<Lu> {
        match l {
            Len::Px(v) => Some(Lu::from_f32(v.max(0.))),
            Len::Pct(p) => Some(Lu::from_f32(target.to_f32() * p.max(0.) / 100.)),
            Len::Calc(..) => len_lu(l, Some(target)),
            Len::Auto | Len::Size(_) => None,
        }
    };
    for (j, w) in elems.iter().enumerate() {
        spec[j] = resolve(*w);
    }
    for c in st.cells.iter().filter(|c| c.row == 0) {
        if c.col >= ncols || (c.col..c.col + c.cols).any(|j| spec[j].is_some()) {
            continue;
        }
        let s = ctx.style(c.node);
        let bpad = bp(s, target);
        let w = match s.width {
            Len::Auto | Len::Size(_) => None,
            Len::Pct(_) => resolve(s.width),
            l => resolve(l).map(|w| {
                if s.box_sizing_border {
                    w.max(bpad.h())
                } else {
                    w + bpad.h()
                }
            }),
        };
        if let Some(w) = w {
            // a spanning cell's width splits evenly over its columns
            let inner = hsp * (c.cols as i32 - 1);
            let each = (w - inner).clamp_negative_to_zero() / c.cols as i32;
            for s in spec.iter_mut().skip(c.col).take(c.cols) {
                *s = Some(each);
            }
        }
    }
    let used: Lu = spec.iter().flatten().copied().fold(Lu(0), |a, b| a + b);
    let mut out: Vec<Lu> = spec.iter().map(|w| w.unwrap_or(Lu(0))).collect();
    let left = target - used;
    if left > Lu(0) && ncols > 0 {
        let auto: Vec<usize> = (0..ncols).filter(|&j| spec[j].is_none()).collect();
        let (group, weights): (Vec<usize>, Vec<f32>) = if auto.is_empty() {
            (
                (0..ncols).collect(),
                out.iter().map(|w| w.to_f32()).collect(),
            )
        } else {
            (auto.clone(), vec![0.; auto.len()])
        };
        let mut v: Vec<Lu> = group.iter().map(|&j| out[j]).collect();
        distribute(&mut v, left, &weights);
        for (k, &j) in group.iter().enumerate() {
            out[j] = v[k];
        }
    }
    out
}

/// Whether the table lays out its columns with table-layout: fixed: only with a width
/// that is not auto.
fn is_fixed(s: &Computed) -> bool {
    s.table_fixed && s.width != Len::Auto
}

/// Min-content and max-content inline sizes of a table, without its own border and
/// padding.
pub fn min_max(ctx: &mut Ctx, n: usize) -> (Lu, Lu) {
    let st = structure(ctx.tree, n);
    let s = ctx.style(n);
    let (hsp, _) = spacing(s);
    let fixed = is_fixed(s);
    let cols = columns(ctx, n, &st, hsp);
    let spaces = if !cols.is_empty() {
        hsp * (cols.len() as i32 + 1)
    } else {
        Lu(0)
    };
    let sum = |f: &dyn Fn(&Col) -> Lu| cols.iter().map(f).fold(Lu(0), |a, b| a + b);
    let (mut mn, mut mx) = if fixed {
        // only the specified widths count
        let w = fixed_widths(ctx, n, &st, Lu(0), hsp)
            .into_iter()
            .fold(Lu(0), |a, b| a + b);
        (w, w)
    } else {
        let mn = sum(&|c| c.min);
        let mut mx = sum(&|c| c.max);
        // percentage columns widen the max-content so they can be their percentage, but
        // not inside a flex or grid item (as in Chrome)
        let mut item = false;
        let mut a = ctx.tree.boxes[n].parent;
        while let Some(p) = a {
            if ctx.style(p).display.is_flex() || ctx.style(p).display.is_grid() {
                item = true;
                break;
            }
            a = ctx.tree.boxes[p].parent;
        }
        let total_pct: f32 = if item {
            0.
        } else {
            cols.iter().filter_map(|c| c.pct).sum()
        };
        for c in cols.iter().filter(|_| !item) {
            if let Some(p) = c.pct.filter(|p| *p > 0.) {
                mx = mx.max(Lu::from_f32(c.max.to_f32() * 100. / p));
            }
        }
        if total_pct > 0. {
            let rest = sum(&|c| if c.pct.is_none() { c.max } else { Lu(0) });
            mx = if total_pct < 100. {
                mx.max(Lu::from_f32(rest.to_f32() * 100. / (100. - total_pct)))
            } else if rest > Lu(0) {
                mx.max(Lu::from_f32(1e6))
            } else {
                mx
            };
        }
        (mn, mx)
    };
    mn += spaces;
    mx += spaces;
    for &c in &st.captions {
        let (cmn, cmx) = ctx.contribution(c, Lu(0));
        mn = mn.max(cmn);
        mx = mx.max(cmx);
    }
    (mn, mx.max(mn))
}

pub fn layout(ctx: &mut Ctx, n: usize, space: &Space) -> Frag {
    let st = structure(ctx.tree, n);
    let s = ctx.style(n);
    let (hsp, vsp) = spacing(s);
    let bpad = bp(s, space.avail_w);
    let fixed = is_fixed(s);
    let cols = columns(ctx, n, &st, hsp);
    let ncols = cols.len();
    let spaces = if ncols > 0 {
        hsp * (ncols as i32 + 1)
    } else {
        Lu(0)
    };
    let (tmin, tmax) = min_max(ctx, n);
    let (tmin, tmax) = (tmin + bpad.h(), tmax + bpad.h());
    // the table's width: as specified, else its max-content within the space; never under
    // its min-content (the captions' included)
    let w = if let Some(f) = space.fixed_w {
        f.max(tmin)
    } else {
        let s = ctx.style(n);
        match ctx.resolve_width(s.width, s, space.avail_w, bpad) {
            Some(v) => v.max(tmin),
            None => {
                let m = margins(s, space.avail_w);
                tmax.min(space.avail_w - m.h()).max(tmin)
            }
        }
    };
    let content = (w - bpad.h() - spaces).clamp_negative_to_zero();
    let widths = if fixed {
        fixed_widths(ctx, n, &st, content, hsp)
    } else {
        auto_widths(&cols, content)
    };
    let widths: Vec<Lu> = (0..st.ncols.max(widths.len()))
        .map(|j| widths.get(j).copied().unwrap_or(Lu(0)))
        .collect();
    // fixed columns wider than the table widen it
    let w = w.max(widths.iter().copied().fold(Lu(0), |a, b| a + b) + spaces + bpad.h());
    let col_x: Vec<Lu> = (0..st.ncols)
        .scan(Lu(0), |x, j| {
            let at = *x;
            *x = *x + widths[j] + hsp;
            Some(at)
        })
        .collect();
    let span_w = |c: &Cell| -> Lu {
        widths[c.col..c.col + c.cols]
            .iter()
            .copied()
            .fold(Lu(0), |a, b| a + b)
            + hsp * (c.cols as i32 - 1)
    };

    // the cells at their widths, then the rows' heights
    let mut laid: Vec<Frag> = Vec::new();
    for c in &st.cells {
        let cw = span_w(c);
        let sp = Space {
            avail_w: cw,
            cb_h: None,
            fixed_w: Some(cw),
            fixed_h: None,
            shrink: false,
            new_fc: true,
            fixed_h_definite: false,
            block_indefinite: false,
            share_indefinite: false,
            clamp: None,
        };
        laid.push(ctx.layout(c.node, &sp).frag);
    }
    let mut heights = vec![Lu(0); st.nrows];
    for (r, row) in st.groups.iter().flat_map(|g| g.rows.iter()).enumerate() {
        if let Some(rn) = row
            && let Some(h) = len_lu(ctx.style(*rn).height, None)
        {
            heights[r] = heights[r].max(h);
        }
    }
    for (c, f) in st.cells.iter().zip(&laid) {
        if c.rows == 1 {
            heights[c.row] = heights[c.row].max(f.h);
        }
    }
    for (c, f) in st.cells.iter().zip(&laid) {
        if c.rows > 1 {
            let have = heights[c.row..c.row + c.rows]
                .iter()
                .copied()
                .fold(Lu(0), |a, b| a + b)
                + vsp * (c.rows as i32 - 1);
            if f.h > have {
                let last = c.row + c.rows - 1;
                heights[last] += f.h - have;
            }
        }
    }
    let row_y: Vec<Lu> = (0..st.nrows)
        .scan(Lu(0), |y, r| {
            let at = *y;
            *y = *y + heights[r] + vsp;
            Some(at)
        })
        .collect();

    // top captions, the grid, then bottom captions
    let mut frag = Frag::new(n, w, Lu(0));
    let mut y = bpad.top;
    let (bottom_caps, top_caps): (Vec<usize>, Vec<usize>) = st
        .captions
        .iter()
        .partition(|&&c| ctx.style(c).caption_bottom);
    for &c in &top_caps {
        let sp = Space::block(w - bpad.h(), None);
        let l = ctx.layout(c, &sp);
        let h = l.frag.h;
        frag.place(bpad.left, y, l.frag);
        y += h;
    }
    let grid_top = y + if st.nrows > 0 { vsp } else { Lu(0) };
    let grid_left = bpad.left + if st.ncols > 0 { hsp } else { Lu(0) };
    let inner_w = (w - bpad.h() - hsp * 2).clamp_negative_to_zero();
    let mut first_baseline: Option<Lu> = None;
    // each cell sized to its rows and aligned in them
    let mut cell_frags: Vec<Option<Frag>> = laid.into_iter().map(Some).collect();
    let mut cells_by_row: Vec<Vec<usize>> = vec![Vec::new(); st.nrows];
    for (i, c) in st.cells.iter().enumerate() {
        cells_by_row[c.row].push(i);
    }
    // out-of-flow children of the table parts go up with static positions at the
    // part's start
    let oof_of = |ctx: &Ctx, b: usize| -> Vec<usize> {
        ctx.tree.boxes[b]
            .children
            .iter()
            .copied()
            .filter(|&c| ctx.tree.boxes[c].is_oof())
            .collect()
    };
    let mut r = 0;
    for g in &st.groups {
        if g.rows.is_empty() {
            if let Some(gn) = g.node {
                let y = if st.nrows > 0 && r < st.nrows {
                    row_y[r]
                } else {
                    row_y
                        .last()
                        .map_or(Lu(0), |&l| l + heights[st.nrows - 1] + vsp)
                };
                for c in oof_of(ctx, gn) {
                    frag.oof.push((c, grid_left, grid_top + y));
                }
            }
            continue;
        }
        let g_top = row_y[r];
        let g_rows = g.rows.len();
        let g_h = row_y[r + g_rows - 1] + heights[r + g_rows - 1] - g_top;
        let mut g_frag = g.node.map(|gn| Frag::new(gn, inner_w, g_h));
        if let (Some(gf), Some(gn)) = (&mut g_frag, g.node) {
            for c in oof_of(ctx, gn) {
                gf.oof.push((c, Lu(0), Lu(0)));
            }
        }
        for row in &g.rows {
            let r_top = row_y[r];
            let mut r_frag = row.map(|rn| Frag::new(rn, inner_w, heights[r]));
            if let (Some(rf), Some(rn)) = (&mut r_frag, *row) {
                for c in oof_of(ctx, rn) {
                    rf.oof.push((c, Lu(0), Lu(0)));
                }
            }
            for &i in &cells_by_row[r] {
                let c = &st.cells[i];
                let mut f = cell_frags[i].take().expect("cell");
                let h = row_y[c.row + c.rows - 1] + heights[c.row + c.rows - 1] - row_y[c.row];
                let free = (h - f.h).clamp_negative_to_zero();
                let shift = match ctx.style(c.node).cell_valign {
                    1 => free / 2,
                    2 => free,
                    _ => Lu(0),
                };
                if shift != Lu(0) {
                    for k in &mut f.kids {
                        k.y += shift;
                    }
                    for o in &mut f.oof {
                        o.2 += shift;
                    }
                    f.first_baseline = f.first_baseline.map(|b| b + shift);
                    f.last_baseline = f.last_baseline.map(|b| b + shift);
                }
                f.h = f.h.max(h);
                if first_baseline.is_none() && c.row == 0 {
                    first_baseline = f.first_baseline.map(|b| b + grid_top + r_top);
                }
                // the cell relative to its row, the row to its group, the group to the table
                let x = col_x[c.col];
                match (&mut r_frag, &mut g_frag) {
                    (Some(rf), _) => rf.place(x, Lu(0), f),
                    (None, Some(gf)) => gf.place(x, r_top - g_top, f),
                    (None, None) => frag.place(grid_left + x, grid_top + r_top, f),
                }
            }
            if let Some(rf) = r_frag {
                match &mut g_frag {
                    Some(gf) => gf.place(Lu(0), r_top - g_top, rf),
                    None => frag.place(grid_left, grid_top + r_top, rf),
                }
            }
            r += 1;
        }
        if let Some(gf) = g_frag {
            frag.place(grid_left, grid_top + g_top, gf);
        }
    }
    let grid_h = if st.nrows > 0 {
        row_y[st.nrows - 1] + heights[st.nrows - 1] + vsp * 2
    } else {
        Lu(0)
    };
    let mut y = y + grid_h;
    for &c in &bottom_caps {
        let sp = Space::block(w - bpad.h(), None);
        let l = ctx.layout(c, &sp);
        let h = l.frag.h;
        frag.place(bpad.left, y, l.frag);
        y += h;
    }
    let content_h = y - bpad.top;
    let h = content_h + bpad.v();
    let h = match ctx.definite_height(n, space, w, bpad) {
        Some(d) => d.max(h),
        None => h,
    };
    frag.h = h;
    frag.intrinsic_h = content_h + bpad.v();
    for c in oof_of(ctx, n) {
        frag.oof.push((c, bpad.left, bpad.top));
    }
    frag.first_baseline = first_baseline;
    frag.last_baseline = first_baseline;
    frag
}

#[cfg(test)]
mod tests {
    use super::super::inline::tests::rect;

    fn table(css: &str, body: &str) -> String {
        format!(
            "<style>body{{margin:0}}table{{border-spacing:0;{css}}}td{{padding:0}}</style><div style='width:600px'><table id=t>{body}</table></div>"
        )
    }

    #[test]
    fn table_parts_outside_a_table_get_an_anonymous_table() {
        // cells side by side in an anonymous row, white space between them dropped
        let p = "<style>body{margin:0}span{display:table-cell}</style><div><span id=a><i style='display:block;width:30px'></i></span> <span id=b><i style='display:block;width:40px'></i></span></div>";
        assert_eq!(rect(p, "b")[0], 30.);
        // a row's non-cell children share one anonymous cell, blocks and inlines alike
        let p = "<style>body{margin:0}</style><div style='display:table-row'><b id=x style='display:block;width:20px;height:10px'></b><i id=y style='display:inline-block;width:20px;height:10px'></i></div>";
        let y = rect(p, "y");
        assert_eq!(y[0], 0.);
        assert!(y[1] >= 10.);
        // inline-table is an atomic inline
        let p = "<style>body{margin:0}</style><div>a<span id=t style='display:inline-table'>b</span>c</div>";
        assert!(rect(p, "t")[0] > 0.);
        assert_eq!(rect(p, "t")[1], 0.);
    }

    #[test]
    fn collapsed_borders_split_between_the_cells_and_the_table() {
        // geometry as Chrome lays it out: the 4px edge wins between the cells, each takes
        // half of the edges around it, the table half of its outer ones
        let p = "<style>body{margin:0}td{padding:0}</style><table id=t style='border-collapse:collapse'><tr><td id=a style='border:2px solid'><div style='width:10px;height:10px'></div></td><td id=b style='border:4px solid'><div id=d style='width:10px;height:10px'></div></td></tr></table>";
        assert_eq!(rect(p, "t"), [0., 0., 30., 18.]);
        assert_eq!(rect(p, "a"), [1., 2., 13., 14.]);
        assert_eq!(rect(p, "b"), [14., 2., 14., 14.]);
        assert_eq!(rect(p, "d")[0..2], [16., 4.]);
    }

    #[test]
    fn caption_side_bottom_puts_the_caption_after_the_rows() {
        let p = table(
            "",
            "<caption id=c style='caption-side:bottom'>x</caption><tr><td id=a><div style='height:20px'></div></td></tr>",
        );
        assert_eq!(rect(&p, "a")[1], 0.);
        assert_eq!(rect(&p, "c")[1], 20.);
    }

    #[test]
    fn fixed_layout_takes_the_first_row_and_the_columns() {
        let p = table(
            "table-layout:fixed;width:400px",
            "<col style='width:100px'><tr><td id=a></td><td id=b style='width:50px'><div style='width:300px'></div></td><td id=c></td></tr>",
        );
        assert_eq!(rect(&p, "a")[2], 100.);
        // content doesn't widen a fixed column; the auto column takes the rest
        assert_eq!(rect(&p, "b")[2], 50.);
        assert_eq!(rect(&p, "c")[2], 250.);
    }

    #[test]
    fn auto_layout_grows_columns_between_the_guesses() {
        // a percentage column of an auto-width table widens it to fit the percentage
        let p = table(
            "",
            "<tr><td id=a style='width:50%'><div style='width:10px'></div></td><td id=b><div style='width:100px'></div></td></tr>",
        );
        assert_eq!(rect(&p, "t")[2], 200.);
        assert_eq!(rect(&p, "a")[2], 100.);
        // a wider table gives the excess to the auto column
        let p = table(
            "width:400px",
            "<tr><td id=a style='width:50px'></td><td id=b><div style='width:100px'></div></td></tr>",
        );
        assert_eq!((rect(&p, "a")[2], rect(&p, "b")[2]), (50., 350.));
    }
}
