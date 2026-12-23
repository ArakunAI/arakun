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
    FlexStart,
    FlexEnd,
    /// of the writing direction
    Start,
    End,
    Left,
    Right,
    Center,
}

/// How a flex axis runs against the page: right and down unless flipped.
#[derive(Clone, Copy)]
pub struct Axis {
    /// main or cross start is the right or bottom edge
    flipped: bool,
    /// the horizontal axis of a right-to-left container
    rtl: bool,
    horizontal: bool,
}

impl Axis {
    /// Whether a position is at the right or bottom edge.
    fn at_end(self, pos: Pos) -> bool {
        match pos {
            Pos::FlexStart | Pos::Center => self.flipped,
            Pos::FlexEnd => !self.flipped,
            Pos::Start => self.rtl,
            Pos::End => !self.rtl,
            // on a vertical axis these are start
            Pos::Left => false,
            Pos::Right => self.horizontal,
        }
    }
}

/// The main and cross axes of a flex container.
fn axes(s: &crate::style::Computed) -> (Axis, Axis) {
    let row = !s.flex_direction_column;
    let axis = |inline: bool, reversed: bool| Axis {
        flipped: reversed != (inline && s.rtl),
        rtl: inline && s.rtl,
        horizontal: inline,
    };
    (
        axis(row, s.flex_reverse),
        axis(!row, s.flex_wrap_reverse && s.flex_wrap),
    )
}

pub fn parse_content(v: Option<&str>) -> (Dist, Pos) {
    match v
        .unwrap_or("normal")
        .trim()
        .trim_start_matches("safe ")
        .trim_start_matches("unsafe ")
    {
        "space-between" => (Dist::Between, Pos::FlexStart),
        "space-around" => (Dist::Around, Pos::FlexStart),
        "space-evenly" => (Dist::Evenly, Pos::FlexStart),
        "stretch" => (Dist::Stretch, Pos::FlexStart),
        "center" => (Dist::Default, Pos::Center),
        "flex-end" => (Dist::Default, Pos::FlexEnd),
        "start" => (Dist::Default, Pos::Start),
        "end" => (Dist::Default, Pos::End),
        "left" => (Dist::Default, Pos::Left),
        "right" => (Dist::Default, Pos::Right),
        _ => (Dist::Default, Pos::FlexStart),
    }
}

/// InitialContentPositionOffset, from the left or top edge.
fn initial_offset((dist, pos): (Dist, Pos), free: Lu, n: usize, axis: Axis) -> Lu {
    let n = n as i32;
    let packed = if axis.at_end(pos) { free } else { Lu(0) };
    match dist {
        Dist::Between if free > Lu(0) && n > 1 => Lu(0),
        Dist::Around if free > Lu(0) && n > 0 => free / (2 * n),
        Dist::Evenly if free > Lu(0) && n > 0 => free / (n + 1),
        Dist::Around | Dist::Evenly => (free / 2).clamp_negative_to_zero(),
        Dist::Between | Dist::Stretch => packed,
        Dist::Default if pos == Pos::Center => free / 2,
        Dist::Default => packed,
    }
}

/// An item's align-self against the page: Start is the top or left edge.
fn align_item(ctx: &Ctx, container: usize, item: usize, cross: Axis) -> Align {
    let own = ctx.style(item).align_self.as_deref();
    let v = own
        .filter(|v| *v != "auto")
        .or(ctx.style(container).align_items.as_deref())
        .unwrap_or("normal");
    let edge = |pos: Pos| {
        if cross.at_end(pos) {
            Align::End
        } else {
            Align::Start
        }
    };
    let word = v.rsplit(' ').next().unwrap_or(v);
    match word {
        "flex-start" => edge(Pos::FlexStart),
        "flex-end" => edge(Pos::FlexEnd),
        "start" | "self-start" => edge(Pos::Start),
        "end" | "self-end" => edge(Pos::End),
        _ => parse_align(v),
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
    // a row of its own definite height gives its items' widths through their ratios
    let bpad = bp(s, Lu(0));
    let inner_h = ctx
        .resolve_height(s.height, s, None, bpad)
        .filter(|_| row)
        .map(|h| (ctx.clamp_height(n, h, None, bpad) - bpad.v()).clamp_negative_to_zero());
    let mut mn = Lu(0);
    let mut mx = Lu(0);
    for (i, &c) in items.iter().enumerate() {
        let cs = ctx.style(c);
        let stretched = inner_h.filter(|_| {
            !s.flex_wrap
                && cs.height == Len::Auto
                && align_self(ctx, n, c) == Align::Stretch
                && cs.margin[0] != Len::Auto
                && cs.margin[2] != Len::Auto
        });
        let stretched = stretched.map(|h| {
            let h = h - margins(cs, Lu(0)).v();
            ctx.clamp_height(c, h, inner_h, bp(cs, Lu(0)))
        });
        let (a, b) = ctx.contribution_at(c, Lu(0), inner_h, stretched);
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
    let (main_axis, cross_axis) = axes(s);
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
        let align = align_item(ctx, n, c, cross_axis);
        let main_bp = if row { cbp.h() } else { cbp.v() };
        let is_replaced = matches!(ctx.tree.boxes[c].kind, Kind::Replaced(_));
        // the space for measuring the item when its main size is its content
        let auto_margin =
            |a: usize, b: usize| cs.margin[a] == Len::Auto || cs.margin[b] == Len::Auto;
        let stretches = align == Align::Stretch && !auto_margin(1, 3) && cs.width == Len::Auto;
        let cross_stretch_w = if !row && stretches {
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
            share_indefinite: false,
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
                Len::Size(_) if is_replaced => Some(ctx.replaced_content(c, &measure_space, row)),
                Len::Size(_) if row => ctx.width_of(c, l, inner_w, cbp),
                Len::Size(_) => Some(ctx.layout(c, &measure_space).frag.intrinsic_h),
                _ => main_len(ctx, l),
            }
        };
        // a definite cross size transfers through the aspect ratio: the item's height, or
        // the single line's that it stretches to
        let stretched_h = inner_h
            .filter(|_| row && !multi && align == Align::Stretch && cs.height == Len::Auto)
            .filter(|_| !auto_margin(0, 2))
            .map(|h| ctx.clamp_height(c, h - m.v(), inner_h, cbp));
        let replaced_main = |ctx: &Ctx| {
            let space = Space {
                fixed_h: stretched_h,
                ..measure_space
            };
            ctx.replaced_content(c, &space, row)
        };
        let content_main = |ctx: &mut Ctx| -> Lu {
            if is_replaced {
                return replaced_main(ctx);
            }
            if row {
                let h = ctx
                    .resolve_height(cs.height, cs, inner_h, cbp)
                    .map(|h| ctx.clamp_height(c, h, inner_h, cbp))
                    .or(stretched_h);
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
        // a percentage of a main size nobody knows yet is the content's, not the item's
        // own size
        let basis = match basis {
            Len::Auto if row => cs.width,
            Len::Auto => cs.height,
            basis => basis,
        };
        let base_border = match main_size(ctx, basis) {
            Some(v) => v,
            None => content_main(ctx),
        };
        let base = (base_border - main_bp).clamp_negative_to_zero();
        // the automatic minimum size
        let min_spec = if row { cs.min_width } else { cs.min_height };
        let max_spec = if row { cs.max_width } else { cs.max_height };
        let mut min_b = match min_spec {
            Len::Auto if !cs.scrolls() => {
                let specified =
                    main_len(ctx, if row { cs.width } else { cs.height }).unwrap_or(Lu::MAX);
                let content = if specified <= base_border && cs.flex_shrink == 0.0 {
                    Lu::MAX
                } else if row {
                    if is_replaced {
                        replaced_main(ctx)
                    } else {
                        let w = ctx.min_max(c).0;
                        ctx.clamp_transferred(c, w, inner_h, cbp)
                    }
                } else if is_replaced {
                    replaced_main(ctx)
                } else {
                    // what is inside, even past the height an aspect ratio gives
                    ctx.layout(c, &measure_space).frag.intrinsic_h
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
        /// from the top of the baseline-aligned items to their bottom
        baseline_group: Lu,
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
                let asc = cross_ascent(it, &f, row);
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
            baseline_group: if max_asc == Lu::MIN {
                Lu(0)
            } else {
                max_asc + max_desc
            },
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
        + initial_offset(align_content, cross_free, flines.len(), cross_axis);
    let justify = parse_content(s.justify_content.as_deref());
    // the lines from the top or left: a reversed cross axis stacks them the other way
    if cross_axis.flipped {
        flines.reverse();
    }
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
            + initial_offset(justify, free, count, main_axis);
        let idx: Vec<usize> = if main_axis.flipped {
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
                    // what does not stretch stays at the cross start
                    Align::Stretch if cross_axis.flipped => space_c,
                    Align::Start | Align::Stretch => Lu(0),
                    Align::End => space_c,
                    Align::Baseline | Align::LastBaseline => {
                        let asc = cross_ascent(it, &f, row);
                        // first baselines sit at the cross start, last ones at the end
                        let start = if cross_axis.flipped == (it.align == Align::Baseline) {
                            l.cross - l.baseline_group
                        } else {
                            Lu(0)
                        };
                        start + l.major_ascent - asc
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
                (Dist::Around | Dist::Evenly, _) | (Dist::Default, Pos::Center) => 1,
                (_, pos) => 2 * main_axis.at_end(pos) as u8,
            };
            let cross = match align_item(ctx, n, c, cross_axis) {
                Align::Center => 1,
                Align::End => 2,
                Align::Stretch | Align::Baseline if cross_axis.flipped => 2,
                Align::LastBaseline if !cross_axis.flipped => 2,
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

/// From an item's cross margin edge (top or left) to the baseline it is aligned by. A
/// column's is its items' left edge.
fn cross_ascent(it: &Item, f: &Frag, row: bool) -> Lu {
    if !row {
        return it.m.left;
    }
    let b = if it.align == Align::LastBaseline {
        f.last_baseline
    } else {
        f.first_baseline
    };
    it.m.top + b.unwrap_or(f.h)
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
            share_indefinite: false,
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
            share_indefinite: false,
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

    fn boxes(css: &str, items: &str) -> Vec<[f64; 4]> {
        let html = format!("<body style='margin:0'><div style='display:flex;{css}'>{items}</div>");
        let geo = geometry_of(&html, 400, 300);
        geo.iter()
            .filter(|(t, _)| t == "p")
            .map(|(_, r)| *r)
            .collect()
    }

    #[test]
    fn wrap_reverse_stacks_lines_from_the_cross_end() {
        let p = "<p style='margin:0;width:60px;height:20px'></p>";
        let found = boxes(
            "flex-wrap:wrap-reverse;align-content:flex-start;width:100px;height:100px",
            &p.repeat(2),
        );
        assert_eq!([found[0][1], found[1][1]], [80., 60.]);
    }

    #[test]
    fn a_right_to_left_row_starts_on_the_right() {
        let p = "<p style='margin:0;width:20px;height:20px'></p>";
        let found = boxes("direction:rtl;width:200px", &p.repeat(2));
        assert_eq!([found[0][0], found[1][0]], [180., 160.]);
    }

    #[test]
    fn start_and_left_ignore_that_the_row_is_reversed() {
        let p = "<p style='margin:0;width:20px;height:20px'></p>";
        for (justify, want) in [
            ("flex-start", [180., 160.]),
            ("start", [20., 0.]),
            ("left", [20., 0.]),
        ] {
            let css = format!("flex-direction:row-reverse;width:200px;justify-content:{justify}");
            let found = boxes(&css, &p.repeat(2));
            assert_eq!([found[0][0], found[1][0]], want, "{justify}");
        }
    }

    #[test]
    fn content_taller_than_the_aspect_ratio_is_the_automatic_minimum() {
        let item = |min: &str| {
            let items = format!(
                "<p style='margin:0;aspect-ratio:2;{min}'><span style='display:block;height:80px'></span></p>"
            );
            boxes("flex-direction:column;width:100px;height:300px", &items)[0]
        };
        assert_eq!(item("")[3], 80.);
        assert_eq!(item("min-height:0")[3], 50.);
    }

    #[test]
    fn a_form_field_with_a_percentage_width_lets_its_container_shrink() {
        for (tag, field) in [
            ("input", "<input size=40 STYLE>"),
            ("textarea", "<textarea cols=40 STYLE></textarea>"),
            (
                "select",
                "<select STYLE><option>a very long option that needs a lot of room</select>",
            ),
        ] {
            // the wrapper's automatic minimum is its min-content size
            let widths = |css: &str| {
                let field = field.replace("STYLE", &format!("style='{css}'"));
                let html = format!(
                    "<body style='margin:0'><div style='display:flex;width:100px'><div>{field}</div><p style='margin:0;width:50px;flex:none'></p></div>"
                );
                let geo = geometry_of(&html, 400, 300);
                (nth_rect(&geo, "div", 1)[2], nth_rect(&geo, tag, 0)[2])
            };
            assert!(widths("").0 > 100., "{tag}");
            assert_eq!(
                widths("box-sizing:border-box;width:100%"),
                (50., 50.),
                "{tag}"
            );
        }
    }

    #[test]
    fn an_image_with_a_percentage_width_lets_its_container_shrink() {
        // a 200×10 green image beside a 50px black box in 100px
        let px = |css: &str| {
            let html = format!(
                "<body style='margin:0;background:white'><div style='display:flex;width:100px'><div><img style='display:block;height:10px;{css}' src=\"data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='200' height='10'><rect width='200' height='10' fill='green'/></svg>\"></div><p style='margin:0;width:50px;height:10px;flex:none;background:black'></p></div>"
            );
            let r = crate::embed::render_html(&html, 300, 20, &Default::default());
            [45, 55, 205].map(|x| r.pixels[(5 * r.width + x) as usize] & 0xFF_FFFF)
        };
        assert_eq!(px(""), [0x00_8000, 0x00_8000, 0]);
        assert_eq!(px("width:100%"), [0x00_8000, 0, 0xFF_FFFF]);
    }
}
