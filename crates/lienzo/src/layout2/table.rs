//! Tables (CSS 2.1 §17 with the auto table layout browsers use): row groups, rows and
//! cells with colspan/rowspan, columns sized from the cells' min/max-content
//! contributions, border-spacing, and cells aligned by vertical-align.
//!
//! A first version for real pages: no collapsed borders (border-collapse: collapse only
//! drops the spacing), captions on top inside the table box, baseline alignment as top.

use super::*;
use crate::style::{Display, RowGroup};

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
fn structure(ctx: &Ctx, n: usize) -> Structure {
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
    let row_kids = |r: usize| -> Vec<usize> { ctx.in_flow(r).collect() };
    for c in ctx.in_flow(n).collect::<Vec<_>>() {
        match ctx.style(c).display {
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
                for r in ctx.in_flow(c).collect::<Vec<_>>() {
                    if ctx.style(r).display == Display::TableRow {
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
                let s = ctx.style(c);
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

/// Each column's min-content, max-content and percent width.
fn columns(ctx: &mut Ctx, st: &Structure, hsp: Lu) -> (Vec<Lu>, Vec<Lu>, Vec<Option<f32>>) {
    let mut mins = vec![Lu(0); st.ncols];
    let mut maxs = vec![Lu(0); st.ncols];
    let mut pcts: Vec<Option<f32>> = vec![None; st.ncols];
    let mut cell_mm = Vec::new();
    for c in &st.cells {
        let (mut mn, mut mx) = ctx.min_max(c.node);
        let s = ctx.style(c.node);
        let bpad = bp(s, Lu(0));
        match s.width {
            Len::Px(w) => {
                let w = if s.box_sizing_border {
                    Lu::from_f32(w).max(bpad.h())
                } else {
                    Lu::from_f32(w) + bpad.h()
                };
                mn = mn.max(Lu(0));
                mx = mn.max(w);
            }
            Len::Pct(p) if c.cols == 1 => pcts[c.col] = Some(pcts[c.col].unwrap_or(0.).max(p)),
            _ => {}
        }
        cell_mm.push((mn, mx));
    }
    // single-column cells first, then spanning cells spread what they still need
    for (c, &(mn, mx)) in st.cells.iter().zip(&cell_mm) {
        if c.cols == 1 {
            mins[c.col] = mins[c.col].max(mn);
            maxs[c.col] = maxs[c.col].max(mx);
        }
    }
    for (c, &(mn, mx)) in st.cells.iter().zip(&cell_mm) {
        if c.cols == 1 {
            continue;
        }
        let span = c.col..c.col + c.cols;
        let inner = hsp * (c.cols as i32 - 1);
        for (target, list) in [(mn, &mut mins), (mx, &mut maxs)] {
            let have: Lu = list[span.clone()].iter().copied().fold(Lu(0), |a, b| a + b) + inner;
            if target > have {
                let extra = target - have;
                let weights: Vec<f32> = span
                    .clone()
                    .map(|j| maxs_snapshot(j, &cell_mm, st))
                    .collect();
                distribute(&mut list[span.clone()], extra, &weights);
            }
        }
    }
    for j in 0..st.ncols {
        maxs[j] = maxs[j].max(mins[j]);
    }
    (mins, maxs, pcts)
}

/// A column's max-content from its single-column cells (the weights for spanning cells).
fn maxs_snapshot(j: usize, mm: &[(Lu, Lu)], st: &Structure) -> f32 {
    st.cells
        .iter()
        .zip(mm)
        .filter(|(c, _)| c.cols == 1 && c.col == j)
        .map(|(_, m)| m.1.to_f32())
        .fold(0., f32::max)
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

/// Min-content and max-content border-box inline sizes of a table.
pub fn min_max(ctx: &mut Ctx, n: usize) -> (Lu, Lu) {
    let st = structure(ctx, n);
    let (hsp, _) = spacing(ctx.style(n));
    let (mins, maxs, _) = columns(ctx, &st, hsp);
    let spaces = if st.ncols > 0 {
        hsp * (st.ncols as i32 + 1)
    } else {
        Lu(0)
    };
    let sum = |v: &[Lu]| v.iter().copied().fold(Lu(0), |a, b| a + b);
    let mut mn = sum(&mins) + spaces;
    let mut mx = sum(&maxs) + spaces;
    for &c in &st.captions {
        let (cmn, cmx) = ctx.contribution(c, Lu(0));
        mn = mn.max(cmn);
        mx = mx.max(cmx);
    }
    (mn, mx)
}

pub fn layout(ctx: &mut Ctx, n: usize, space: &Space) -> Frag {
    let st = structure(ctx, n);
    let s = ctx.style(n);
    let (hsp, vsp) = spacing(s);
    let bpad = bp(s, space.avail_w);
    let (mins, maxs, pcts) = columns(ctx, &st, hsp);
    let sum = |v: &[Lu]| v.iter().copied().fold(Lu(0), |a, b| a + b);
    let spaces = if st.ncols > 0 {
        hsp * (st.ncols as i32 + 1)
    } else {
        Lu(0)
    };
    let (tmin, tmax) = (
        sum(&mins) + spaces + bpad.h(),
        sum(&maxs) + spaces + bpad.h(),
    );
    // the table's width: as specified, else its max-content within the space; never under
    // its min-content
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
    // the columns: percentages of the content width first, the rest between min and max
    let content = (w - bpad.h() - spaces).clamp_negative_to_zero();
    let mut widths = vec![Lu(0); st.ncols];
    let mut left = content;
    for j in 0..st.ncols {
        if let Some(p) = pcts[j] {
            widths[j] = Lu::from_f32(content.to_f32() * p / 100.).max(mins[j]);
            left -= widths[j];
        }
    }
    let free: Vec<usize> = (0..st.ncols).filter(|j| pcts[*j].is_none()).collect();
    let fmin: Lu = free.iter().map(|&j| mins[j]).fold(Lu(0), |a, b| a + b);
    let fmax: Lu = free.iter().map(|&j| maxs[j]).fold(Lu(0), |a, b| a + b);
    if !free.is_empty() {
        if left >= fmax {
            for &j in &free {
                widths[j] = maxs[j];
            }
            let extra = left - fmax;
            let weights: Vec<f32> = free.iter().map(|&j| maxs[j].to_f32()).collect();
            let mut cols: Vec<Lu> = free.iter().map(|&j| widths[j]).collect();
            distribute(&mut cols, extra, &weights);
            for (k, &j) in free.iter().enumerate() {
                widths[j] = cols[k];
            }
        } else if left > fmin && fmax > fmin {
            let f = (left - fmin).to_f32() / (fmax - fmin).to_f32();
            let mut given = Lu(0);
            for (k, &j) in free.iter().enumerate() {
                widths[j] = if k + 1 == free.len() {
                    left - given
                } else {
                    mins[j] + Lu::from_f32((maxs[j] - mins[j]).to_f32() * f)
                };
                given += widths[j];
            }
        } else {
            for &j in &free {
                widths[j] = mins[j];
            }
        }
    }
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

    // captions on top, then the grid
    let mut frag = Frag::new(n, w, Lu(0));
    let mut y = bpad.top;
    for &c in &st.captions {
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
    let mut r = 0;
    for g in &st.groups {
        if g.rows.is_empty() {
            continue;
        }
        let g_top = row_y[r];
        let g_rows = g.rows.len();
        let g_h = row_y[r + g_rows - 1] + heights[r + g_rows - 1] - g_top;
        let mut g_frag = g.node.map(|gn| Frag::new(gn, inner_w, g_h));
        for row in &g.rows {
            let r_top = row_y[r];
            let mut r_frag = row.map(|rn| Frag::new(rn, inner_w, heights[r]));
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
    let content_h = y - bpad.top + grid_h;
    let h = content_h + bpad.v();
    let h = match ctx.definite_height(n, space, bpad) {
        Some(d) => d.max(h),
        None => h,
    };
    frag.h = h;
    frag.intrinsic_h = content_h + bpad.v();
    frag.first_baseline = first_baseline;
    frag.last_baseline = first_baseline;
    frag
}
