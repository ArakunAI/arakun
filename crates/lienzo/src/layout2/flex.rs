//! Flexbox as flex_layout_algorithm.cc lays it out: flex base sizes and automatic
//! minimum sizes (ConstructAndAppendFlexItems), greedy line breaking
//! (flex_line_breaker.cc), the flexing loop with its reverse-order distribution of
//! free space (line_flexer.cc), line cross sizes and stretch, and content
//! distribution with LayoutUnitDiffuser (GiveItemsFinalPositionAndSize).

use super::tree::Kind;
use super::{Ctx, Frag, Lu, Sides, Space, bp, len_lu, margins};
use crate::style::Display;
use crate::value::{Len, Sizing};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Align {
    Start,
    End,
    Center,
    Stretch,
    Baseline,
    LastBaseline,
}

pub fn align_self(ctx: &Ctx, container: usize, item: usize) -> Align {
    let v = ctx
        .style(item)
        .align_self
        .clone()
        .filter(|v| v != "auto")
        .or_else(|| ctx.style(container).align_items.clone());
    parse_align(v.as_deref().unwrap_or("normal"))
}

pub fn parse_align(v: &str) -> Align {
    let v = v
        .trim()
        .trim_start_matches("safe ")
        .trim_start_matches("unsafe ");
    match v {
        "center" => Align::Center,
        "start" | "flex-start" | "self-start" | "left" => Align::Start,
        "end" | "flex-end" | "self-end" | "right" => Align::End,
        "baseline" | "first baseline" => Align::Baseline,
        "last baseline" => Align::LastBaseline,
        _ => Align::Stretch,
    }
}

/// LayoutUnitDiffuser: a remainder spread over buckets Bresenham-style.
pub struct Diffuser {
    base: Lu,
    dx: u64,
    dy: u64,
    x: u64,
    y: u64,
    count: u64,
}

impl Diffuser {
    pub fn new(size: Lu, buckets: u64) -> Diffuser {
        if buckets == 0 {
            return Diffuser::none();
        }
        let base = Lu((size.0 as i64 / buckets as i64) as i32);
        let rem = (size.0 as i64 % buckets as i64) as u64;
        Diffuser {
            base,
            dx: rem * 2,
            dy: buckets * 2,
            x: 0,
            y: buckets,
            count: buckets,
        }
    }
    pub fn none() -> Diffuser {
        Diffuser {
            base: Lu(0),
            dx: 0,
            dy: 0,
            x: 0,
            y: 0,
            count: 0,
        }
    }
    pub fn next(&mut self) -> Lu {
        if self.count == 0 {
            return Lu(0);
        }
        self.count -= 1;
        self.x += self.dx;
        if self.x >= self.y {
            self.y += self.dy;
            return self.base + Lu(1);
        }
        self.base
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Dist {
    Default,
    Between,
    Around,
    Evenly,
    Stretch,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Pos {
    Start,
    Center,
    End,
}

pub fn parse_content(v: Option<&str>) -> (Dist, Pos) {
    match v
        .unwrap_or("normal")
        .trim()
        .trim_start_matches("safe ")
        .trim_start_matches("unsafe ")
    {
        "space-between" => (Dist::Between, Pos::Start),
        "space-around" => (Dist::Around, Pos::Start),
        "space-evenly" => (Dist::Evenly, Pos::Start),
        "stretch" => (Dist::Stretch, Pos::Start),
        "center" => (Dist::Default, Pos::Center),
        "end" | "flex-end" | "right" => (Dist::Default, Pos::End),
        _ => (Dist::Default, Pos::Start),
    }
}

/// InitialContentPositionOffset.
pub fn initial_offset(d: (Dist, Pos), free: Lu, n: usize, reverse: bool) -> Lu {
    let n = n as i32;
    match d.0 {
        Dist::Between | Dist::Stretch => {
            if d.0 == Dist::Between && free > Lu(0) && n > 1 {
                return Lu(0);
            }
            return if reverse { free } else { Lu(0) };
        }
        Dist::Around => {
            if free > Lu(0) && n > 0 {
                return free / (2 * n);
            }
            return (free / 2).clamp_negative_to_zero();
        }
        Dist::Evenly => {
            if free > Lu(0) && n > 0 {
                return free / (n + 1);
            }
            return (free / 2).clamp_negative_to_zero();
        }
        Dist::Default => {}
    }
    match d.1 {
        Pos::Center => free / 2,
        Pos::End => {
            if reverse {
                Lu(0)
            } else {
                free
            }
        }
        Pos::Start => {
            if reverse {
                free
            } else {
                Lu(0)
            }
        }
    }
}

/// ContentDistributionSpace.
pub fn distribution(d: (Dist, Pos), free: Lu, n: usize) -> Diffuser {
    if free <= Lu(0) || n <= 1 {
        return Diffuser::none();
    }
    match d.0 {
        Dist::Between => Diffuser::new(free, n as u64 - 1),
        Dist::Evenly => Diffuser::new(free, n as u64 + 1),
        Dist::Around => Diffuser::new(free, n as u64),
        _ => Diffuser::none(),
    }
}

struct Item {
    node: usize,
    grow: f32,
    shrink: f32,
    base: Lu,
    hypothetical: Lu,
    flexed: Lu,
    min: Lu,
    max: Lu,
    main_bp: Lu,
    m: Sides,
    align: Align,
    frozen: bool,
    fraction: f64,
    violation: i8,
}

impl Item {
    fn main_margins(&self, row: bool) -> Lu {
        if row { self.m.h() } else { self.m.v() }
    }
    fn hypo_margin_box(&self, row: bool) -> Lu {
        self.hypothetical + self.main_bp + self.main_margins(row)
    }
    fn flexed_margin_box(&self, row: bool) -> Lu {
        self.flexed + self.main_bp + self.main_margins(row)
    }
    fn base_margin_box(&self, row: bool) -> Lu {
        self.base + self.main_bp + self.main_margins(row)
    }
    fn clamp(&self, v: Lu) -> Lu {
        // MinMaxSizes::ClampSizeToMinAndMax: max first, then min wins
        v.min(self.max).max(self.min)
    }
}

/// LineFlexer::Run.
fn flex_line(items: &mut [Item], inner: Lu, sum_hypo: Lu, gap: Lu, row: bool) {
    let grow = sum_hypo < inner;
    for it in items.iter_mut() {
        it.flexed = it.hypothetical;
        it.frozen = false;
        it.violation = 0;
    }
    let freeze = |items: &mut [Item], should: &dyn Fn(&Item) -> bool| -> (Lu, f64) {
        let mut total = 0.0f64;
        let mut total_weighted = 0.0f64;
        let mut free = inner;
        for it in items.iter_mut() {
            it.frozen = it.frozen || should(it);
            if it.frozen {
                free -= it.flexed_margin_box(row) + gap;
                continue;
            }
            it.flexed = it.hypothetical;
            let f = if grow { it.grow } else { it.shrink } as f64;
            total += f;
            if grow {
                it.fraction = f / total;
            } else {
                let w = f * it.base.to_f64();
                total_weighted += w;
                it.fraction = w / total_weighted;
            }
            free -= it.base_margin_box(row) + gap;
        }
        (free + gap, total)
    };
    let (mut free, mut total) = freeze(items, &|it: &Item| {
        let f = if grow { it.grow } else { it.shrink };
        f == 0.0
            || if grow {
                it.base > it.hypothetical
            } else {
                it.base < it.hypothetical
            }
    });
    let initial_free = free;
    loop {
        if total > 0.0 && total < 1.0 {
            let fractional = Lu::from_f64(initial_free.to_f64() * total);
            if fractional.abs() < free.abs() {
                free = fractional;
            }
        }
        if grow && free <= Lu(0) || !grow && free >= Lu(0) {
            return;
        }
        let mut total_violation = Lu(0);
        for it in items.iter_mut().rev() {
            if it.frozen {
                continue;
            }
            let extra = if it.fraction == 1.0 {
                free
            } else {
                let e = free.to_f64() * it.fraction;
                if e.is_finite() {
                    Lu::from_f64_round(e)
                } else {
                    Lu(0)
                }
            };
            free -= extra;
            let size = it.base + extra;
            let adjusted = it.clamp(size).max(Lu(0));
            it.flexed = adjusted;
            let v = adjusted - size;
            if v != Lu(0) {
                it.violation = if v < Lu(0) { -1 } else { 1 };
            }
            total_violation += v;
        }
        if total_violation == Lu(0) {
            return;
        }
        let state: i8 = if total_violation < Lu(0) { -1 } else { 1 };
        let r = freeze(items, &|it: &Item| it.violation == state);
        free = r.0;
        total = r.1;
    }
}

fn gaps(ctx: &Ctx, n: usize, inner_w: Lu, inner_h: Option<Lu>) -> (Lu, Lu) {
    let s = ctx.style(n);
    // gap: (row-gap, column-gap); normal is 0 for flex
    let row_gap = len_lu(s.gap.0, inner_h.or(Some(Lu(0)))).unwrap_or(Lu(0));
    let col_gap = len_lu(s.gap.1, Some(inner_w)).unwrap_or(Lu(0));
    (row_gap, col_gap)
}

fn ordered_items(ctx: &Ctx, n: usize) -> Vec<usize> {
    let mut v: Vec<usize> = ctx.in_flow(n).collect();
    v.sort_by_key(|&c| ctx.style(c).order);
    v
}

pub fn min_max(ctx: &mut Ctx, n: usize) -> (Lu, Lu) {
    let s = ctx.style(n);
    let row = !s.flex_direction_column;
    let items = ordered_items(ctx, n);
    let (_, col_gap) = gaps(ctx, n, Lu(0), None);
    let mut mn = Lu(0);
    let mut mx = Lu(0);
    for (i, &c) in items.iter().enumerate() {
        let (a, b) = ctx.contribution(c, Lu(0));
        if row {
            let g = if i > 0 { col_gap } else { Lu(0) };
            mx += b + g;
            if s.flex_wrap {
                mn = mn.max(a);
            } else {
                mn += a + g;
            }
        } else {
            mn = mn.max(a);
            mx = mx.max(b);
        }
    }
    (mn, mx)
}

pub fn layout(ctx: &mut Ctx, n: usize, space: &Space) -> Frag {
    let s = ctx.style(n);
    let row = !s.flex_direction_column;
    let reverse = s.flex_reverse;
    let multi = s.flex_wrap;
    let w = ctx.inline_size(n, space);
    let bpad = bp(s, space.avail_w);
    let inner_w = (w - bpad.h()).clamp_negative_to_zero();
    let definite_h = ctx.definite_height(n, space, w, bpad);
    let inner_h = definite_h.map(|h| (h - bpad.v()).clamp_negative_to_zero());
    let (row_gap, col_gap) = gaps(ctx, n, inner_w, inner_h);
    let (gap_items, gap_lines) = if row {
        (col_gap, row_gap)
    } else {
        (row_gap, col_gap)
    };
    let order = ordered_items(ctx, n);

    let mut items: Vec<Item> = Vec::new();
    for &c in &order {
        let cs = ctx.style(c);
        let m = margins(cs, inner_w);
        let cbp = bp(cs, inner_w);
        let align = align_self(ctx, n, c);
        let main_bp = if row { cbp.h() } else { cbp.v() };
        let is_replaced = matches!(ctx.tree.boxes[c].kind, Kind::Replaced(_));
        // the space for measuring the item when its main size is its content
        let cross_stretch_w = if !row && align == Align::Stretch && cs.width == Len::Auto {
            Some(ctx.clamp_width(c, inner_w - m.h(), inner_w, cbp))
        } else {
            None
        };
        let measure_space = Space {
            avail_w: inner_w,
            cb_h: inner_h,
            fixed_w: cross_stretch_w,
            fixed_h: None,
            shrink: true,
            new_fc: true,
            fixed_h_definite: true,
            block_indefinite: !row,
            clamp: None,
        };
        // flex base size (border box)
        let basis = cs.flex_basis;
        let main_len = |ctx: &Ctx, l: Len| -> Option<Lu> {
            if row {
                ctx.resolve_width(l, cs, inner_w, cbp)
            } else {
                ctx.resolve_height(l, cs, inner_h, cbp)
            }
        };
        // a length, or a keyword measured from the item's contents
        let main_size = |ctx: &mut Ctx, l: Len| -> Option<Lu> {
            match l {
                Len::Size(Sizing::Stretch) if !row => main_len(ctx, l),
                Len::Size(_) if is_replaced => Some(ctx.replaced_size(c, &measure_space).0),
                Len::Size(_) if row => ctx.width_of(c, l, inner_w, cbp),
                Len::Size(_) => Some(ctx.layout(c, &measure_space).frag.intrinsic_h),
                _ => main_len(ctx, l),
            }
        };
        let content_main = |ctx: &mut Ctx| -> Lu {
            if row {
                if is_replaced {
                    return ctx.replaced_size(c, &measure_space).0;
                }
                // a definite cross size transfers through the aspect ratio: the item's
                // height, or the single line's that it stretches to
                let h = match ctx.resolve_height(cs.height, cs, inner_h, cbp) {
                    Some(h) => Some(h),
                    None => inner_h
                        .filter(|_| !multi && align == Align::Stretch && cs.height == Len::Auto)
                        .filter(|_| cs.margin[0] != Len::Auto && cs.margin[2] != Len::Auto)
                        .map(|h| h - m.v()),
                }
                .map(|h| ctx.clamp_height(c, h, inner_h, cbp));
                match h.and_then(|h| ctx.width_from_height(c, h, cbp)) {
                    Some(w) => w,
                    None => {
                        let w = ctx.min_max(c).1;
                        ctx.clamp_transferred(c, w, inner_h, cbp)
                    }
                }
            } else {
                let w = ctx.inline_size(c, &measure_space);
                match ctx.height_from_width(c, w, cbp) {
                    Some(h) if cs.height == Len::Auto => h,
                    _ => ctx.layout(c, &measure_space).frag.intrinsic_h,
                }
            }
        };
        let base_border = match main_size(ctx, basis) {
            Some(v) => v,
            None => match main_size(ctx, if row { cs.width } else { cs.height }) {
                Some(v) => v,
                None => content_main(ctx),
            },
        };
        let base = (base_border - main_bp).clamp_negative_to_zero();
        // the automatic minimum size
        let min_spec = if row { cs.min_width } else { cs.min_height };
        let max_spec = if row { cs.max_width } else { cs.max_height };
        let mut min_b = match min_spec {
            Len::Auto if !cs.overflow_hidden => {
                let specified =
                    main_len(ctx, if row { cs.width } else { cs.height }).unwrap_or(Lu::MAX);
                let content = if specified <= base_border && cs.flex_shrink == 0.0 {
                    Lu::MAX
                } else if row {
                    if is_replaced {
                        ctx.replaced_size(c, &measure_space).0
                    } else {
                        let w = ctx.min_max(c).0;
                        ctx.clamp_transferred(c, w, inner_h, cbp)
                    }
                } else {
                    let laid = ctx.layout(c, &measure_space);
                    laid.frag.intrinsic_h
                };
                let mut v = specified.min(content);
                // the content size suggestion is capped by the max size
                if let Some(mx) = main_size(ctx, max_spec) {
                    v = v.min(mx);
                }
                v
            }
            _ => main_size(ctx, min_spec).unwrap_or(Lu(0)),
        };
        let max_b = main_size(ctx, max_spec).unwrap_or(Lu::MAX);
        min_b = min_b.max(main_bp);
        let min = (min_b - main_bp).clamp_negative_to_zero();
        let max = if max_b == Lu::MAX {
            Lu::MAX
        } else {
            (max_b - main_bp).clamp_negative_to_zero().max(min)
        };
        let hypothetical = base.min(max).max(min);
        items.push(Item {
            node: c,
            grow: cs.flex_grow,
            shrink: cs.flex_shrink,
            base,
            hypothetical,
            flexed: hypothetical,
            min,
            max,
            main_bp,
            m,
            align,
            frozen: false,
            fraction: 0.0,
            violation: 0,
        });
    }

    // lines
    let line_break = if row {
        inner_w
    } else {
        inner_h.unwrap_or(Lu::MAX)
    };
    let mut lines: Vec<(usize, usize, Lu)> = Vec::new();
    let mut max_sum = Lu(0);
    let mut i = 0;
    while i < items.len() {
        let mut sum = Lu(0);
        let mut count = 0;
        let mut j = i;
        while j < items.len() {
            let hb = items[j].hypo_margin_box(row);
            if multi && count > 0 && sum + hb > line_break {
                break;
            }
            sum += hb + gap_items;
            count += 1;
            j += 1;
        }
        sum -= gap_items;
        lines.push((i, j, sum));
        max_sum = max_sum.max(sum);
        i = j;
    }
    // the main inner size (MainAxisContentExtent)
    let main_inner = if row {
        inner_w
    } else {
        match inner_h {
            Some(h) => h,
            None => {
                let h = ctx.block_size(
                    n,
                    &Space {
                        fixed_h: None,
                        ..*space
                    },
                    w,
                    max_sum,
                    bpad,
                );
                (h - bpad.v()).clamp_negative_to_zero()
            }
        }
    };
    let cross_definite = if row { inner_h } else { Some(inner_w) };
    let definite_line_cross = if !multi { cross_definite } else { None };

    // flex, then measure the cross sizes
    struct Line {
        start: usize,
        end: usize,
        free: Lu,
        cross: Lu,
        major_ascent: Lu,
        auto_margins: u32,
    }
    let mut flines: Vec<Line> = Vec::new();
    for &(a, b, sum) in &lines {
        flex_line(&mut items[a..b], main_inner, sum, gap_items, row);
        let mut free = main_inner - gap_items * ((b - a) as i32 - 1);
        let mut cross = Lu(0);
        let mut max_asc = Lu::MIN;
        let mut max_desc = Lu::MIN;
        let mut autos = 0;
        for it in &items[a..b] {
            free -= it.flexed_margin_box(row);
            let cs = ctx.style(it.node);
            autos += if row {
                (cs.margin[1] == Len::Auto) as u32 + (cs.margin[3] == Len::Auto) as u32
            } else {
                (cs.margin[0] == Len::Auto) as u32 + (cs.margin[2] == Len::Auto) as u32
            };
            let baseline = matches!(it.align, Align::Baseline | Align::LastBaseline);
            if !baseline && definite_line_cross.is_some() {
                continue;
            }
            let sp = item_space(ctx, it, row, inner_w, inner_h, None, definite_line_cross);
            let f = ctx.layout(it.node, &sp).frag;
            let size = if row { f.h } else { f.w };
            let mut outer = size + if row { it.m.v() } else { it.m.h() };
            if baseline {
                let b = if it.align == Align::LastBaseline {
                    f.last_baseline
                } else {
                    f.first_baseline
                };
                let asc = (if row { it.m.top } else { it.m.left }) + b.unwrap_or(size);
                let desc = outer - asc;
                max_asc = max_asc.max(asc);
                max_desc = max_desc.max(desc);
                outer = max_asc + max_desc;
            }
            cross = cross.max(outer);
        }
        let cross = definite_line_cross.unwrap_or(cross);
        flines.push(Line {
            start: a,
            end: b,
            free,
            cross,
            major_ascent: max_asc,
            auto_margins: autos,
        });
    }

    // the container's block size
    let intrinsic_content = if flines.is_empty() {
        Lu(0)
    } else if row {
        flines.iter().map(|l| l.cross).sum::<Lu>() + gap_lines * (flines.len() as i32 - 1)
    } else {
        max_sum
    };
    let h = ctx.block_size(n, space, w, intrinsic_content, bpad);
    let mut frag = Frag::new(n, w, h);
    frag.intrinsic_h = intrinsic_content + bpad.v();
    let cross_content = if row {
        (h - bpad.v()).clamp_negative_to_zero()
    } else {
        inner_w
    };
    let mut cross_free = cross_content
        - flines.iter().map(|l| l.cross).sum::<Lu>()
        - gap_lines * (flines.len() as i32 - 1).max(0);
    let align_content = parse_content(s.align_content.as_deref());
    let ac_stretch = align_content.0 == Dist::Stretch
        || (s.align_content.as_deref().unwrap_or("normal") == "normal");
    if !multi {
        if let Some(l) = flines.last_mut() {
            l.cross = cross_content;
        }
        cross_free = Lu(0);
    } else if cross_free >= Lu(0) && ac_stretch {
        let mut d = Diffuser::new(cross_free, flines.len() as u64);
        for l in flines.iter_mut() {
            l.cross += d.next();
        }
        cross_free = Lu(0);
    }
    let mut between_lines = distribution(align_content, cross_free, flines.len());
    let mut line_offset = (if row { bpad.top } else { bpad.left })
        + initial_offset(align_content, cross_free, flines.len(), false);
    let justify = parse_content(s.justify_content.as_deref());
    let nlines = flines.len();
    for (li, l) in flines.iter().enumerate() {
        let apply_auto = l.auto_margins > 0 && l.free > Lu(0);
        let free = if apply_auto { Lu(0) } else { l.free };
        let mut auto_m = if apply_auto {
            Diffuser::new(l.free, l.auto_margins as u64)
        } else {
            Diffuser::none()
        };
        let count = l.end - l.start;
        let mut between = distribution(justify, free, count);
        let mut main = (if row { bpad.left } else { bpad.top })
            + initial_offset(justify, free, count, reverse);
        let idx: Vec<usize> = if reverse {
            (l.start..l.end).rev().collect()
        } else {
            (l.start..l.end).collect()
        };
        for k in idx {
            let it = &items[k];
            let cs = ctx.style(it.node);
            let sp = item_space(
                ctx,
                it,
                row,
                inner_w,
                inner_h,
                Some(l.cross),
                definite_line_cross,
            );
            let mut f = ctx.layout(it.node, &sp).frag;
            let size = if row { f.h } else { f.w };
            let (mut cs_m, mut ce_m) = if row {
                (it.m.top, it.m.bottom)
            } else {
                (it.m.left, it.m.right)
            };
            let (mut ms, mut me) = if row {
                (it.m.left, it.m.right)
            } else {
                (it.m.top, it.m.bottom)
            };
            let space_c = l.cross - cs_m - size - ce_m;
            let (auto_cs, auto_ce, auto_ms, auto_me) = if row {
                (
                    cs.margin[0] == Len::Auto,
                    cs.margin[2] == Len::Auto,
                    cs.margin[3] == Len::Auto,
                    cs.margin[1] == Len::Auto,
                )
            } else {
                (
                    cs.margin[3] == Len::Auto,
                    cs.margin[1] == Len::Auto,
                    cs.margin[0] == Len::Auto,
                    cs.margin[2] == Len::Auto,
                )
            };
            let ms_space = space_c.clamp_negative_to_zero();
            if auto_cs && auto_ce {
                cs_m = ms_space / 2;
                ce_m = ms_space / 2;
            } else if auto_cs {
                cs_m = ms_space;
            } else if auto_ce {
                ce_m = ms_space;
            }
            let _ = ce_m;
            if auto_ms {
                ms = auto_m.next();
            }
            if auto_me {
                me = auto_m.next();
            }
            // auto cross margins take the place of align-self (css-flexbox §9.6 step 14)
            let off = if auto_cs || auto_ce {
                Lu(0)
            } else {
                match it.align {
                    Align::Center => space_c / 2,
                    Align::Start | Align::Stretch => Lu(0),
                    Align::End => space_c,
                    Align::Baseline | Align::LastBaseline => {
                        let b = if it.align == Align::LastBaseline {
                            f.last_baseline
                        } else {
                            f.first_baseline
                        };
                        let asc = (if row { it.m.top } else { it.m.left }) + b.unwrap_or(size);
                        l.major_ascent - asc
                    }
                }
            };
            let cross_pos = line_offset + off + cs_m;
            main += ms;
            let (x, y) = if row {
                (main, cross_pos)
            } else {
                (cross_pos, main)
            };
            let main_size = if row { f.w } else { f.h };
            main += main_size + me + between.next() + gap_items;
            if li == 0 && frag.first_baseline.is_none() {
                frag.first_baseline = Some(y + f.first_baseline.unwrap_or(f.h));
            }
            if li + 1 == nlines {
                frag.last_baseline = Some(y + f.last_baseline.unwrap_or(f.h));
            }
            let (rx, ry) = ctx.relative_offset(it.node, inner_w, inner_h);
            f.oof.retain(|_| true);
            frag.place(x + rx, y + ry, f);
        }
        line_offset += l.cross + between_lines.next() + gap_lines;
    }
    // out-of-flow children: placed as if each were the sole flex item (css-flexbox
    // §4.1), so the static position is the content box's start, center or end
    let (cw, ch) = (frag.w - bpad.h(), frag.h - bpad.v());
    for c in ctx.tree.boxes[n].children.clone() {
        if ctx.tree.boxes[c].is_oof() {
            let main = match parse_content(s.justify_content.as_deref()) {
                (Dist::Around | Dist::Evenly, _) => 1,
                (Dist::Between | Dist::Stretch, _) => 0,
                (_, Pos::Center) => 1,
                (_, Pos::End) => 2,
                _ => 0,
            };
            let main = if reverse { 2 - main } else { main };
            let cross = match align_self(ctx, n, c) {
                Align::Center => 1,
                Align::End => 2,
                _ => 0,
            };
            let (ex, ey) = if row { (main, cross) } else { (cross, main) };
            ctx.static_edges.insert(c, (ex, ey));
            frag.oof.push((
                c,
                bpad.left + cw * ex as i32 / 2,
                bpad.top + ch * ey as i32 / 2,
            ));
        }
    }
    let _ = Display::Flex;
    frag
}

/// BuildSpaceForLayout: the flexed main size fixed, the cross size stretched when the
/// line's cross size is known (or the single line's is definite).
fn item_space(
    ctx: &mut Ctx,
    it: &Item,
    row: bool,
    inner_w: Lu,
    inner_h: Option<Lu>,
    line_cross: Option<Lu>,
    definite_line: Option<Lu>,
) -> Space {
    let cs = ctx.style(it.node);
    let main = it.flexed + it.main_bp;
    let cross_known = line_cross.or(definite_line);
    let stretch = it.align == Align::Stretch
        && if row {
            cs.height == Len::Auto
        } else {
            cs.width == Len::Auto
        }
        && !(if row {
            cs.margin[0] == Len::Auto || cs.margin[2] == Len::Auto
        } else {
            cs.margin[1] == Len::Auto || cs.margin[3] == Len::Auto
        });
    let cbp = bp(cs, inner_w);
    if row {
        let fixed_h = match (stretch, cross_known) {
            (true, Some(c)) => Some(ctx.clamp_height(it.node, c - it.m.v(), inner_h, cbp)),
            _ => None,
        };
        Space {
            avail_w: inner_w,
            cb_h: inner_h,
            fixed_w: Some(main),
            fixed_h,
            shrink: false,
            new_fc: true,
            fixed_h_definite: true,
            block_indefinite: false,
            clamp: None,
        }
    } else {
        let fixed_w = match (stretch, cross_known) {
            (true, Some(c)) => Some(ctx.clamp_width(it.node, c - it.m.h(), inner_w, cbp)),
            _ => None,
        };
        Space {
            avail_w: line_cross.unwrap_or(inner_w),
            cb_h: inner_h,
            fixed_w,
            fixed_h: Some(main),
            shrink: true,
            new_fc: true,
            fixed_h_definite: true,
            block_indefinite: false,
            clamp: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{geometry_of, nth_rect};

    #[test]
    fn auto_cross_margin_overrides_align_self() {
        let geo = geometry_of(
            r#"<body style="margin:0"><div style="display:flex;height:100px;align-items:center">
            <p style="margin:auto 0 0 0;width:20px;height:20px"></p></div>"#,
            400,
            300,
        );
        assert_eq!(nth_rect(&geo, "p", 0)[1], 80.);
    }
}
