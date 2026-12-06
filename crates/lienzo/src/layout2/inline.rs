//! Inline formatting contexts as LayoutNG builds them: inline items with white space
//! collapsed (inline_items_builder.cc), greedy line breaking where each item's inline
//! size is its shaped width ceiled to a LayoutUnit (ShapeResult::SnappedWidth) and
//! trailing collapsible spaces are removed (line_breaker.cc), the inline box tree's
//! metrics with half-leading floored (line_utils.cc CalculateLeadingSpace) and
//! vertical-align shifts (inline_box_state.cc ApplyBaselineShift), and text-align
//! offsets (length_utils.cc LineOffsetForTextAlign).

use std::sync::Arc;

use super::fonts::{FontDb, Metrics};
use super::tree::Kind;
use super::unit::Lu;
use super::{Ctx, Frag, FragKind, Placed, Space, bp, font_spec, margins};
use crate::style::{Computed, Display, LineHeight};
use crate::value::Len;

pub struct IfcResult {
    pub kids: Vec<Placed>,
    pub oof: Vec<(usize, Lu, Lu)>,
    pub height: Lu,
    pub first_baseline: Option<Lu>,
    pub last_baseline: Option<Lu>,
    pub has_lines: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Atom {
    /// a character of text item `item` at char index `i`
    Char {
        item: usize,
        i: usize,
        space: bool,
    },
    Open(usize),
    Close(usize),
    Atomic(usize),
    Br(usize),
    /// a preserved newline (white-space: pre)
    Newline(usize),
    Oof(usize),
    /// a float: placed by the line it falls on, takes no room in it
    Float(usize),
}

struct TextItem {
    node: usize,
    chars: Vec<char>,
    glyphs: Arc<Vec<super::fonts::Glyph>>,
    /// the glyphs come in character order (left-to-right text): a character range's
    /// glyphs are a contiguous slice
    sorted: bool,
    /// white-space allows soft wrapping here
    wrap: bool,
}

impl TextItem {
    /// FontDb::width_of over the glyphs of characters ci0..ci1, without walking the whole
    /// item when the glyphs are in character order (same glyphs, same order, same sum).
    fn width(&self, ci0: usize, ci1: usize) -> f32 {
        let g: &[super::fonts::Glyph] = &self.glyphs;
        if self.sorted {
            let a = g.partition_point(|x| x.ch < ci0);
            let b = g.partition_point(|x| x.ch < ci1);
            FontDb::width_of(&g[a..b], ci0..ci1)
        } else {
            FontDb::width_of(g, ci0..ci1)
        }
    }
}

pub(crate) struct Para {
    atoms: Vec<Atom>,
    items: Vec<TextItem>,
    /// a soft break is allowed before atom i
    break_before: Vec<bool>,
    /// atomic inlines inside a box that doesn't wrap (white-space: nowrap or pre)
    nowrap_atomics: std::collections::HashSet<usize>,
}

fn collapses(s: &Computed) -> bool {
    !s.white_space.starts_with("pre") || s.white_space == "pre-line"
}

fn wraps(s: &Computed) -> bool {
    !(s.white_space == "nowrap" || s.white_space == "pre")
}

fn transform(s: &Computed, t: &str) -> String {
    match s.text_transform.as_str() {
        "uppercase" => t.to_uppercase(),
        "lowercase" => t.to_lowercase(),
        _ => t.to_string(),
    }
}

fn is_atomic(ctx: &Ctx, c: usize) -> bool {
    let n = &ctx.tree.boxes[c];
    matches!(n.kind, Kind::Replaced(_))
        || matches!(
            n.style.display,
            Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable
        )
        || (!n.is_inline_level() && !matches!(n.kind, Kind::Text(_) | Kind::Br))
}

fn collect(ctx: &mut Ctx, n: usize, p: &mut Para, prev_space: &mut bool) {
    let kids = ctx.tree.boxes[n].children.clone();
    for c in kids {
        let node = &ctx.tree.boxes[c];
        if node.is_oof() {
            p.atoms.push(Atom::Oof(c));
            continue;
        }
        if node.is_float() {
            p.atoms.push(Atom::Float(c));
            continue;
        }
        match &node.kind {
            Kind::Text(t) => {
                let s = &node.style;
                let text = transform(s, t);
                let mut chars = Vec::new();
                let item = p.items.len();
                let collapse = collapses(s);
                // pre-line collapses spaces but keeps newlines as forced breaks
                let keep_newlines = s.white_space == "pre-line";
                for ch in text.chars() {
                    if collapse
                        && matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0c')
                        && !(keep_newlines && ch == '\n')
                    {
                        if *prev_space {
                            continue;
                        }
                        *prev_space = true;
                        p.atoms.push(Atom::Char {
                            item,
                            i: chars.len(),
                            space: true,
                        });
                        chars.push(' ');
                    } else if ch == '\n' {
                        p.atoms.push(Atom::Newline(item));
                        // spaces after a pre-line break collapse away
                        *prev_space = collapse;
                    } else {
                        *prev_space = false;
                        p.atoms.push(Atom::Char {
                            item,
                            i: chars.len(),
                            space: false,
                        });
                        chars.push(ch);
                    }
                }
                p.items.push(TextItem {
                    node: c,
                    chars,
                    glyphs: Arc::new(Vec::new()),
                    sorted: false,
                    wrap: wraps(s),
                });
            }
            Kind::Br => {
                p.atoms.push(Atom::Br(c));
                *prev_space = true;
            }
            _ if is_atomic(ctx, c) => {
                if !wraps(&ctx.tree.boxes[n].style) {
                    p.nowrap_atomics.insert(c);
                }
                p.atoms.push(Atom::Atomic(c));
                *prev_space = false;
            }
            _ => {
                p.atoms.push(Atom::Open(c));
                collect(ctx, c, p, prev_space);
                p.atoms.push(Atom::Close(c));
            }
        }
    }
}

/// Soft wrap opportunities (a UAX #14 subset): after a run of spaces, around em/en
/// dashes, after hyphens and slashes not followed by a digit, around atomic inlines.
fn breaks(p: &mut Para) {
    let n = p.atoms.len();
    p.break_before = vec![false; n + 1];
    // the visible "character" of each atom, tags skipped
    let ch_of = |p: &Para, a: Atom| -> Option<(char, bool)> {
        match a {
            Atom::Char { item, i, .. } => Some((p.items[item].chars[i], p.items[item].wrap)),
            Atom::Atomic(c) => Some(('\u{FFFC}', !p.nowrap_atomics.contains(&c))),
            _ => None,
        }
    };
    let mut prev: Option<(char, bool, usize)> = None;
    let mut prev2: char = '\0';
    for k in 0..n {
        let Some((c, wrap)) = ch_of(p, p.atoms[k]) else {
            continue;
        };
        if let Some((pc, pwrap, pk)) = prev {
            let ascii = ('!'..='\x7f').contains(&pc) && ('!'..='\x7f').contains(&c);
            let allowed = pwrap
                && wrap
                && if ascii {
                    if pc == '-' && c.is_ascii_digit() {
                        // 'ABCD-1234' breaks, a minus sign doesn't (ShouldBreakFast)
                        prev2.is_ascii_alphanumeric()
                    } else {
                        fast_ascii_break(pc, c)
                    }
                } else {
                    (pc == ' ' && c != ' ')
                        || (c == '\u{FFFC}' && pc != ' ')
                        || (pc == '\u{FFFC}' && c != ' ')
                        || (matches!(pc, '—' | '–') && c != ' ')
                        || (matches!(c, '—') && pc != ' ' && !matches!(pc, '—'))
                        || (matches!(pc, '-' | '/')
                            && !c.is_ascii_digit()
                            && c != ' '
                            && pc != c
                            && !matches!(c, '-' | '/'))
                };
            if allowed {
                // the break goes after the closing tags that follow the previous
                // character, before any opening tag
                let mut at = pk + 1;
                while at < k && matches!(p.atoms[at], Atom::Close(_)) {
                    at += 1;
                }
                p.break_before[at] = true;
            }
        }
        prev2 = prev.map_or('\0', |p| p.0);
        prev = Some((c, wrap, k));
    }
}

/// Blink's line breaking table for printable ASCII pairs (LineBreakData::FillAscii): no
/// break between ASCII characters except before opening brackets and after '-' and '?'.
fn fast_ascii_break(last: char, ch: char) -> bool {
    let mut v = matches!(ch, '(' | '<' | '[' | '{');
    if matches!(last, '-' | '?') {
        v = true;
    }
    if last == '-' && ch == '$' {
        v = false;
    }
    if matches!(
        ch,
        '!' | ')' | ',' | '.' | '/' | ':' | ';' | '?' | ']' | '}'
    ) {
        v = false;
    }
    if last == '?' && matches!(ch, '"' | '\'') {
        v = false;
    }
    if matches!(last, '$' | '\'' | '(' | '/' | '0'..='9' | '<' | '@' | 'A'..='Z' | '[' | '^'..='`' | 'a'..='z' | '{' | '\x7f')
    {
        v = false;
    }
    v
}

/// Sizes of the atomic inlines and inline-box edges, for one layout pass.
struct Measure {
    /// atom index → margin-box inline size of an atomic inline
    atomic: Vec<Option<(Frag, Lu, Lu, Lu, Lu)>>,
}

fn edges(s: &Computed, cb_w: Lu) -> (Lu, Lu, Lu, Lu) {
    // margin, border+padding at the start; border+padding, margin at the end
    let m = margins(s, cb_w);
    let b = bp(s, cb_w);
    (m.left, b.left, b.right, m.right)
}

fn line_width(
    ctx: &Ctx,
    p: &Para,
    me: &Measure,
    a: usize,
    b: usize,
    cb_w: Lu,
    minmax: Option<&[Lu]>,
) -> Lu {
    let end = trimmed_end(p, a, b);
    let mut w = Lu(0);
    let mut k = a;
    while k < b {
        match p.atoms[k] {
            Atom::Char { item, .. } => {
                let s = k;
                while k < b && matches!(p.atoms[k], Atom::Char { item: it, .. } if it == item) {
                    k += 1;
                }
                let e = k.min(end).max(s);
                let (ci0, ci1) = char_range(p, s, e);
                if ci1 > ci0 {
                    w += Lu::from_f32_ceil(p.items[item].width(ci0, ci1));
                }
                continue;
            }
            Atom::Open(c) => {
                let (ml, bl, _, _) = edges(ctx.style(c), cb_w);
                w += ml + bl;
            }
            Atom::Close(c) => {
                let (_, _, br, mr) = edges(ctx.style(c), cb_w);
                w += br + mr;
            }
            Atom::Atomic(_) => {
                w += match minmax {
                    Some(v) => v[k],
                    None => me.atomic[k].as_ref().map(|a| a.1).unwrap_or(Lu(0)),
                };
            }
            _ => {}
        }
        k += 1;
    }
    w
}

/// Char indices [first, last+1) of the char atoms in [s, e) (all of one item).
fn char_range(p: &Para, s: usize, e: usize) -> (usize, usize) {
    if e <= s {
        return (0, 0);
    }
    let first = match p.atoms[s] {
        Atom::Char { i, .. } => i,
        _ => 0,
    };
    let last = match p.atoms[e - 1] {
        Atom::Char { i, .. } => i,
        _ => 0,
    };
    (first, last + 1)
}

/// The end of a line once trailing collapsible spaces go (tags kept).
fn trimmed_end(p: &Para, a: usize, b: usize) -> usize {
    let mut e = b;
    let mut k = b;
    while k > a {
        match p.atoms[k - 1] {
            Atom::Char { space: true, .. } => {
                e = k - 1;
            }
            Atom::Close(_) | Atom::Open(_) | Atom::Oof(_) | Atom::Float(_) | Atom::Br(_) => {}
            _ => break,
        }
        k -= 1;
    }
    e
}

/// Greedy line breaking: each line takes break units while its width (trailing spaces
/// removed) fits; a unit that alone overflows takes a line of its own.
fn break_lines(
    ctx: &Ctx,
    p: &Para,
    me: &Measure,
    avail: Lu,
    cb_w: Lu,
    minmax: Option<&[Lu]>,
) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    let mut pos = 0;
    while pos < p.atoms.len() {
        let end = break_one(ctx, p, me, pos, avail, cb_w, minmax);
        lines.push((pos, end));
        pos = end;
    }
    lines
}

/// The end of the line that starts at atom `pos` in `avail`.
fn break_one(
    ctx: &Ctx,
    p: &Para,
    me: &Measure,
    pos: usize,
    avail: Lu,
    cb_w: Lu,
    minmax: Option<&[Lu]>,
) -> usize {
    let n = p.atoms.len();
    // collapsible spaces at the start of a line are removed
    let mut start = pos;
    while start < n
        && matches!(p.atoms[start], Atom::Char { space: true, item, .. } if collapses(ctx.style(p.items[item].node)))
    {
        start += 1;
    }
    // the text up to the next forced break (or the end) fits on one line (max-content
    // measuring): take it whole instead of trying every break opportunity on the way
    if start < n && avail > Lu(0) {
        let end = p.atoms[start..]
            .iter()
            .position(|a| matches!(a, Atom::Br(_) | Atom::Newline(_)))
            .map_or(n, |i| start + i + 1);
        if line_width(ctx, p, me, start, end, cb_w, minmax) <= avail {
            return end;
        }
    }
    let mut best: Option<usize> = None;
    let mut k = start;
    loop {
        // advance to the next candidate end: a break opportunity, a forced break or the end
        k += 1;
        while k < n
            && !p.break_before[k]
            && !matches!(p.atoms[k - 1], Atom::Br(_) | Atom::Newline(_))
        {
            k += 1;
        }
        let k_end = k.min(n);
        let w = line_width(ctx, p, me, start, k_end, cb_w, minmax);
        if w <= avail || best.is_none() {
            best = Some(k_end);
        } else {
            break;
        }
        if k_end >= n || matches!(p.atoms[k_end - 1], Atom::Br(_) | Atom::Newline(_)) {
            break;
        }
        if w > avail {
            break;
        }
    }
    best.unwrap_or(n)
}

#[derive(Clone, Copy, Debug, Default)]
struct FontHeight {
    ascent: Lu,
    descent: Lu,
}

impl FontHeight {
    fn unite(&mut self, o: FontHeight) {
        self.ascent = self.ascent.max(o.ascent);
        self.descent = self.descent.max(o.descent);
    }
    fn shift(&mut self, d: Lu) {
        self.ascent -= d;
        self.descent += d;
    }
}

/// ComputedLineHeightAsFixed: numbers are percentages of the font size (as a
/// LayoutUnit, rounded); lengths round to a LayoutUnit; normal is the font's spacing.
pub fn line_height(s: &Computed, m: &Metrics) -> Lu {
    match s.line_height {
        None => m.line_spacing,
        Some(LineHeight::Factor(f)) => {
            // a number is a percentage computed in double from the decimal the author
            // wrote; recover that decimal from the f32 before scaling
            let pct = ((f as f64 * 100.0 * 1e4).round() / 1e4) as f32;
            let fs = Lu::from_f32_round(s.font_size);
            Lu::from_f32(fs.to_f32() * pct / 100.0)
        }
        Some(LineHeight::Px(px)) => Lu::from_f32_round(px),
    }
}

/// A box's text metrics with its half-leading (CalculateLeadingSpace floors the top half).
fn strut(s: &Computed, m: &Metrics) -> FontHeight {
    let lh = line_height(s, m);
    let h = m.ascent + m.descent;
    let top = Lu::from_int(((lh - h) / 2).floor());
    FontHeight {
        ascent: m.ascent + top,
        descent: m.descent + (lh - h - top),
    }
}

fn vertical_shift(s: &Computed, m: &Metrics) -> Lu {
    match s.vertical_align {
        Some(Len::Px(v)) => -Lu::from_f32(v),
        Some(Len::Pct(p)) => -Lu::from_f32(line_height(s, m).to_f32() * p / 100.0),
        _ => Lu(0),
    }
}

fn atomic_baseline(ctx: &Ctx, c: usize, f: &Frag, mt: Lu, mb: Lu) -> Lu {
    let s = ctx.style(c);
    let margin_box = mt + f.h + mb;
    if matches!(ctx.tree.boxes[c].kind, Kind::Replaced(_)) {
        return margin_box;
    }
    let b = match s.display {
        Display::InlineBlock => f.last_baseline,
        _ => f.first_baseline,
    };
    match b {
        // a box that clips takes its margin edge as its baseline, except a form control
        Some(b) if !s.overflow_hidden || s.control != 0 => mt + b,
        _ => margin_box,
    }
}

/// The inline formatting context's content, shaped: the same at every width, so measuring
/// and laying out share one per node.
fn paragraph(ctx: &mut Ctx, n: usize) -> std::rc::Rc<Para> {
    if let Some(p) = ctx.paras.get(&n) {
        return p.clone();
    }
    let p = std::rc::Rc::new(build_paragraph(ctx, n));
    ctx.paras.insert(n, p.clone());
    p
}

fn build_paragraph(ctx: &mut Ctx, n: usize) -> Para {
    let mut p = Para {
        atoms: Vec::new(),
        items: Vec::new(),
        break_before: Vec::new(),
        nowrap_atomics: Default::default(),
    };
    let mut prev_space = true;
    collect(ctx, n, &mut p, &mut prev_space);
    shape(ctx, &mut p);
    breaks(&mut p);
    p
}

/// Shapes runs of text items that share a font as one text, across inline box edges
/// that have no padding, border, margin or vertical-align (InlineNode::ShapeText,
/// ShouldBreakShapingBefore{Text,Box}), then splits the glyphs back per item.
fn shape(ctx: &mut Ctx, p: &mut Para) {
    let breaks_shaping = |ctx: &Ctx, c: usize| {
        let s = ctx.style(c);
        let (ml, bl, br, mr) = edges(s, Lu(0));
        ml != Lu(0)
            || bl != Lu(0)
            || br != Lu(0)
            || mr != Lu(0)
            || s.vertical_align.is_some()
            || matches!(s.padding[1], Len::Pct(_))
            || matches!(s.padding[3], Len::Pct(_))
    };
    // groups of consecutive items
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    let mut last_item: Option<usize> = None;
    for a in &p.atoms {
        match *a {
            Atom::Char { item, .. } => {
                if last_item != Some(item) {
                    let same_font = cur.last().is_some_and(|&l| {
                        font_spec(ctx.style(p.items[l].node))
                            == font_spec(ctx.style(p.items[item].node))
                    });
                    if !same_font && !cur.is_empty() {
                        groups.push(std::mem::take(&mut cur));
                    }
                    cur.push(item);
                    last_item = Some(item);
                }
            }
            Atom::Open(c) | Atom::Close(c) => {
                if breaks_shaping(ctx, c) && !cur.is_empty() {
                    groups.push(std::mem::take(&mut cur));
                }
            }
            _ => {
                if !cur.is_empty() {
                    groups.push(std::mem::take(&mut cur));
                }
            }
        }
    }
    if !cur.is_empty() {
        groups.push(cur);
    }
    // items without characters still need (empty) glyph lists; they have none
    for g in groups {
        let spec = font_spec(ctx.style(p.items[g[0]].node));
        let mut text = String::new();
        let mut starts = Vec::new();
        for &i in &g {
            starts.push(text.chars().count());
            text.extend(p.items[i].chars.iter());
        }
        let glyphs = ctx.fonts.shape(&text, &spec);
        for (k, &i) in g.iter().enumerate() {
            let a = starts[k];
            let b = a + p.items[i].chars.len();
            let mine: Vec<_> = glyphs
                .iter()
                .filter(|gl| gl.ch >= a && gl.ch < b)
                .map(|&g| super::fonts::Glyph { ch: g.ch - a, ..g })
                .collect();
            p.items[i].sorted = mine.windows(2).all(|w| w[0].ch <= w[1].ch);
            p.items[i].glyphs = Arc::new(mine);
        }
    }
}

pub fn min_max(ctx: &mut Ctx, n: usize) -> (Lu, Lu) {
    let p = paragraph(ctx, n);
    let me = Measure {
        atomic: vec![None; p.atoms.len()],
    };
    let mut mins = vec![Lu(0); p.atoms.len()];
    let mut maxs = vec![Lu(0); p.atoms.len()];
    for (k, a) in p.atoms.iter().enumerate() {
        if let Atom::Atomic(c) = *a {
            let (mn, mx) = ctx.contribution(c, Lu(0));
            mins[k] = mn;
            maxs[k] = mx;
        }
    }
    let ctx_ro: &Ctx = ctx;
    let widest = |lines: &[(usize, usize)], v: &[Lu]| {
        lines
            .iter()
            .map(|&(a, b)| line_width(ctx_ro, &p, &me, a, b, Lu(0), Some(v)))
            .max()
            .unwrap_or(Lu(0))
    };
    let mut mn = widest(
        &break_lines(ctx_ro, &p, &me, Lu(0), Lu(0), Some(&mins)),
        &mins,
    );
    let mut mx = widest(
        &break_lines(ctx_ro, &p, &me, Lu::MAX, Lu(0), Some(&maxs)),
        &maxs,
    );
    // floats sit beside the lines: each one's min-content alone, their max-content side
    // by side with the widest line
    let mut floats_mx = Lu(0);
    for a in &p.atoms {
        if let Atom::Float(c) = *a {
            let (fmn, fmx) = ctx.contribution(c, Lu(0));
            mn = mn.max(fmn);
            floats_mx += fmx;
        }
    }
    mx += floats_mx;
    (mn, mx)
}

/// One line's content before it is placed: fragments with x from the line start and y
/// from the baseline.
struct Line {
    frags: Vec<Placed>,
    oofs: Vec<(usize, Lu)>,
    empty: bool,
    used: Lu,
    ascent: Lu,
    height: Lu,
    /// justification opportunities on the line (its spaces, without the trailing ones)
    spaces: u32,
}

#[allow(clippy::too_many_arguments)]
fn build_line(
    ctx: &mut Ctx,
    p: &Para,
    me: &Measure,
    n: usize,
    a: usize,
    b: usize,
    content_w: Lu,
    cb_h: Option<Lu>,
    expand: f32,
) -> Line {
    let mut spaces = 0u32;
    let block_style = ctx.style(n);
    let block_metrics = ctx.fonts.metrics(&font_spec(block_style));
    let mut start = a;
    while start < b
        && matches!(p.atoms[start], Atom::Char { space: true, item, .. } if collapses(ctx.style(p.items[item].node)))
    {
        start += 1;
    }
    let end = trimmed_end(p, start, b);
    // fragments with x relative to the line start and y relative to the baseline
    let mut frags: Vec<Placed> = Vec::new();
    let mut oofs: Vec<(usize, Lu)> = Vec::new();
    // the inline box stack: (node, metrics, fragment index of the box, start x)
    struct BoxState {
        node: usize,
        metrics: FontHeight,
        frag_start: usize,
        x: Lu,
    }
    let mut stack: Vec<BoxState> = vec![BoxState {
        node: n,
        metrics: strut(block_style, &block_metrics),
        frag_start: 0,
        x: Lu(0),
    }];
    // boxes left open from previous lines start this line without their start edge
    let mut open_before: Vec<usize> = Vec::new();
    for k in 0..a {
        match p.atoms[k] {
            Atom::Open(c) => open_before.push(c),
            Atom::Close(c) => {
                if let Some(i) = open_before.iter().rposition(|&o| o == c) {
                    open_before.remove(i);
                }
            }
            _ => {}
        }
    }
    let mut x = Lu(0);
    let mut empty = true;
    let open_box =
        |ctx: &mut Ctx, stack: &mut Vec<BoxState>, frags: &mut Vec<Placed>, c: usize, x: Lu| {
            let s = ctx.style(c);
            let m = ctx.fonts.metrics(&font_spec(s));
            stack.push(BoxState {
                node: c,
                metrics: strut(s, &m),
                frag_start: frags.len(),
                x,
            });
        };
    for &c in &open_before {
        open_box(ctx, &mut stack, &mut frags, c, x);
    }
    let close_box = |ctx: &mut Ctx,
                     stack: &mut Vec<BoxState>,
                     frags: &mut Vec<Placed>,
                     x: Lu,
                     has_end: bool|
     -> Lu {
        let st = stack.pop().unwrap();
        let c = st.node;
        let s = ctx.style(c);
        let m = ctx.fonts.metrics(&font_spec(s));
        let (_, bl, br, mr) = edges(s, content_w);
        let x_end = if has_end { x + br } else { x };
        let bv = bp(s, content_w);
        let shift = vertical_shift(s, &m);
        // the box fragment: its font's ascent/descent plus padding and borders
        let mut f = Frag::new(c, x_end - st.x, m.ascent + m.descent + bv.v());
        f.kind = FragKind::InlineBox;
        let _ = bl;
        let mut metrics = st.metrics;
        metrics.shift(shift);
        for k in st.frag_start..frags.len() {
            frags[k].y += shift;
        }
        frags.insert(
            st.frag_start,
            Placed {
                x: st.x,
                y: shift - m.ascent - bv.top,
                frag: f,
            },
        );
        stack.last_mut().unwrap().metrics.unite(metrics);
        if has_end { mr + br } else { Lu(0) }
    };
    let mut k = start;
    while k < b {
        match p.atoms[k] {
            Atom::Char { item, .. } => {
                let s = k;
                while k < b && matches!(p.atoms[k], Atom::Char { item: it, .. } if it == item) {
                    k += 1;
                }
                let e = k.min(end).max(s);
                let (ci0, ci1) = char_range(p, s, e);
                if ci1 > ci0 {
                    let it = &p.items[item];
                    // text-align: justify widens each space by `expand` (ShapeResult spacing)
                    let n_sp = it.chars[ci0..ci1].iter().filter(|c| **c == ' ').count() as u32;
                    spaces += n_sp;
                    let w = Lu::from_f32_ceil(it.width(ci0, ci1) + n_sp as f32 * expand);
                    let ts = ctx.style(it.node);
                    let m = ctx.fonts.metrics(&font_spec(ts));
                    // line-height: normal makes every font used on the line count
                    // (InlineBoxState::AccumulateUsedFonts)
                    if ts.line_height.is_none() {
                        let mut used: Vec<super::fonts::FaceKey> = Vec::new();
                        for g in it.glyphs.iter() {
                            if (ci0..ci1).contains(&g.ch) && !used.contains(&g.face) {
                                used.push(g.face);
                            }
                        }
                        for k in used {
                            let um = ctx.fonts.face_metrics(k);
                            let lead = um.line_spacing - (um.ascent + um.descent);
                            let top = Lu::from_int((lead / 2).floor());
                            let fh = FontHeight {
                                ascent: um.ascent + top,
                                descent: um.descent + (lead - top),
                            };
                            stack.last_mut().unwrap().metrics.unite(fh);
                        }
                    }
                    let mut f = Frag::new(it.node, w, m.ascent + m.descent);
                    f.kind = FragKind::Text;
                    let extra = (expand * 65536.).round() as i64;
                    f.glyphs = Some(Arc::new(
                        it.glyphs
                            .iter()
                            .filter(|g| (ci0..ci1).contains(&g.ch))
                            .map(|g| {
                                if extra != 0 && it.chars.get(g.ch) == Some(&' ') {
                                    super::fonts::Glyph {
                                        adv: g.adv + extra,
                                        ..*g
                                    }
                                } else {
                                    *g
                                }
                            })
                            .collect(),
                    ));
                    frags.push(Placed {
                        x,
                        y: -m.ascent,
                        frag: f,
                    });
                    x += w;
                    empty = false;
                }
                continue;
            }
            Atom::Open(c) => {
                let (ml, bl, _, _) = edges(ctx.style(c), content_w);
                x += ml;
                open_box(ctx, &mut stack, &mut frags, c, x);
                x += bl;
                let e = edges(ctx.style(c), content_w);
                if e.0 != Lu(0) || e.1 != Lu(0) || e.2 != Lu(0) || e.3 != Lu(0) {
                    empty = false;
                }
            }
            Atom::Close(_) => {
                let s = ctx.style(stack.last().unwrap().node);
                let (_, _, br, _) = edges(s, content_w);
                let adv = close_box(ctx, &mut stack, &mut frags, x, true);
                let _ = br;
                x += adv;
            }
            Atom::Atomic(c) => {
                let (f, w, ml, mt, mb) = me.atomic[k].clone().unwrap();
                let s = ctx.style(c);
                let base = atomic_baseline(ctx, c, &f, mt, mb);
                let mut metrics = FontHeight {
                    ascent: base,
                    descent: mt + f.h + mb - base,
                };
                let m = ctx.fonts.metrics(&font_spec(s));
                let shift = vertical_shift(s, &m);
                metrics.shift(shift);
                let (rx, ry) = ctx.relative_offset(c, content_w, cb_h);
                frags.push(Placed {
                    x: x + ml + rx,
                    y: shift - base + mt + ry,
                    frag: f,
                });
                stack.last_mut().unwrap().metrics.unite(metrics);
                x += w;
                empty = false;
            }
            Atom::Br(c) => {
                // a <br> is a zero-width text fragment with its font's height
                let m = ctx.fonts.metrics(&font_spec(ctx.style(c)));
                let mut f = Frag::new(c, Lu(0), m.ascent + m.descent);
                f.kind = FragKind::InlineBox;
                frags.push(Placed {
                    x,
                    y: -m.ascent,
                    frag: f,
                });
                empty = false;
            }
            Atom::Newline(item) => {
                // a preserved newline is a zero-width text fragment ending the line
                let node = p.items[item].node;
                let m = ctx.fonts.metrics(&font_spec(ctx.style(node)));
                let mut f = Frag::new(node, Lu(0), m.ascent + m.descent);
                f.kind = FragKind::Text;
                frags.push(Placed {
                    x,
                    y: -m.ascent,
                    frag: f,
                });
                empty = false;
            }
            Atom::Oof(c) => oofs.push((c, x)),
            Atom::Float(_) => {}
        }
        k += 1;
    }
    // boxes still open continue on the next line: close them without end edges
    while stack.len() > 1 {
        close_box(ctx, &mut stack, &mut frags, x, false);
    }
    let used = x;
    let root = stack.pop().unwrap();
    Line {
        frags,
        oofs,
        empty,
        used,
        ascent: root.metrics.ascent,
        height: root.metrics.ascent + root.metrics.descent,
        spaces,
    }
}

/// A float's margin-box inline size, as it will be laid out.
fn float_width(ctx: &mut Ctx, c: usize, content_w: Lu, cb_h: Option<Lu>) -> Lu {
    let space = Space {
        shrink: true,
        new_fc: true,
        ..Space::block(content_w, cb_h)
    };
    let f = ctx.layout(c, &space).frag;
    let m = margins(ctx.style(c), content_w);
    (m.left + f.w + m.right).clamp_negative_to_zero()
}

/// Lays out the lines of block container `n` whose content box starts at `co` in its
/// BFC. Each line takes the band beside the floats at its offset (moving below them when
/// its content doesn't fit), and floats among the inline content are placed on the line
/// they fall on if they fit there, else below it (line_breaker.cc HandleFloat).
pub fn layout(ctx: &mut Ctx, n: usize, content_w: Lu, cb_h: Option<Lu>, co: (Lu, Lu)) -> IfcResult {
    let p = paragraph(ctx, n);
    // atomic inlines are laid out once, before breaking
    let mut me = Measure {
        atomic: vec![None; p.atoms.len()],
    };
    for (k, a) in p.atoms.iter().enumerate() {
        if let Atom::Atomic(c) = *a {
            let space = Space {
                shrink: true,
                new_fc: true,
                ..Space::block(content_w, cb_h)
            };
            let laid = ctx.layout(c, &space);
            let m = margins(ctx.style(c), content_w);
            let f = laid.frag;
            let w = m.left + f.w + m.right;
            me.atomic[k] = Some((f, w, m.left, m.top, m.bottom));
        }
    }
    let block_style = ctx.style(n);
    let block_metrics = ctx.fonts.metrics(&font_spec(block_style));
    let line_guess = {
        let st = strut(block_style, &block_metrics);
        st.ascent + st.descent
    };
    let mut out = IfcResult {
        kids: Vec::new(),
        oof: Vec::new(),
        height: Lu(0),
        first_baseline: None,
        last_baseline: None,
        has_lines: false,
    };
    let atoms = p.atoms.len();
    let has_floats = p.atoms.iter().any(|a| matches!(a, Atom::Float(_)));
    let mut done = vec![false; atoms];
    let (cl, cr) = (co.0, co.0 + content_w);
    let place = |ctx: &mut Ctx, out: &mut IfcResult, c: usize, origin: Lu| {
        let (f, fx, fy) = ctx.float_box(c, content_w, cb_h, origin, cl, cr);
        let mut f = f;
        let (x, y) = (fx - co.0, fy - co.1);
        for (o, sx, sy) in std::mem::take(&mut f.oof) {
            out.oof.push((o, sx + x, sy + y));
        }
        out.kids.push(Placed { x, y, frag: f });
    };
    let mut y = Lu(0);
    let mut pos = 0;
    while pos < atoms {
        let mut deferred: Vec<usize> = Vec::new();
        let mut ly = y;
        let mut lh = line_guess;
        let mut tries = 0;
        let (end, line, l, r) = loop {
            if has_floats {
                // floats at the start of the line go at its top
                let mut k = pos;
                while k < atoms {
                    match p.atoms[k] {
                        Atom::Float(c) => {
                            if !done[k] {
                                done[k] = true;
                                place(ctx, &mut out, c, co.1 + ly);
                            }
                        }
                        Atom::Char {
                            space: true, item, ..
                        } if collapses(ctx.style(p.items[item].node)) => {}
                        Atom::Open(_) | Atom::Close(_) | Atom::Oof(_) => {}
                        _ => break,
                    }
                    k += 1;
                }
            }
            let near = ctx.excl.any_below(co.1 + ly);
            let (l, r, _) = if near {
                ctx.excl.band(co.1 + ly, lh, cl, cr)
            } else {
                (cl, cr, false)
            };
            let avail = r - l;
            let end = break_one(ctx, &p, &me, pos, avail, content_w, None);
            if has_floats {
                // a float inside the line goes on it if it fits beside what precedes it;
                // then the line is broken again in the narrower band
                let mut again = false;
                for k in pos..end {
                    let Atom::Float(c) = p.atoms[k] else { continue };
                    if done[k] {
                        continue;
                    }
                    done[k] = true;
                    if deferred.is_empty()
                        && line_width(ctx, &p, &me, pos, k, content_w, None)
                            + float_width(ctx, c, content_w, cb_h)
                            <= avail
                    {
                        place(ctx, &mut out, c, co.1 + ly);
                        again = true;
                        break;
                    }
                    deferred.push(c);
                }
                if again {
                    continue;
                }
            }
            let mut line = build_line(ctx, &p, &me, n, pos, end, content_w, cb_h, 0.);
            // text-align: justify spreads the free space over the spaces of every line but
            // the last one and those a forced break ends
            if ctx.style(n).text_align == "justify"
                && end < p.atoms.len()
                && !matches!(p.atoms[end - 1], Atom::Br(_) | Atom::Newline(_))
                && line.spaces > 0
                && (r - l) > line.used
            {
                let expand = ((r - l) - line.used).to_f32() / line.spaces as f32;
                line = build_line(ctx, &p, &me, n, pos, end, content_w, cb_h, expand);
            }
            if near && !line.empty && tries < 4 {
                tries += 1;
                // the band of the line's real height
                let (l2, r2, hit) = ctx.excl.band(co.1 + ly, line.height, cl, cr);
                if (l2, r2) != (l, r) {
                    lh = line.height;
                    continue;
                }
                // content that doesn't fit beside the floats moves below them
                if hit
                    && line.used > r2 - l2
                    && let Some(b) = ctx.excl.next_bottom(co.1 + ly, line.height, cl, cr)
                {
                    ly = b - co.1;
                    continue;
                }
            }
            break (end, line, l, r);
        };
        pos = end;
        let Line {
            frags,
            oofs,
            empty,
            used,
            ascent: baseline,
            height,
            ..
        } = line;
        let align = ctx.style(n).text_align.as_str();
        let space_left = (r - l) - used;
        let offset = (l - co.0)
            + match align {
                "center" | "-webkit-center" | "-internal-center" => {
                    (space_left / 2).clamp_negative_to_zero()
                }
                "right" | "end" | "-webkit-right" => {
                    if space_left > Lu(0) {
                        space_left
                    } else {
                        Lu(0)
                    }
                }
                _ => Lu(0),
            };
        if empty {
            for (c, ox) in oofs {
                out.oof.push((c, ox + offset, y));
            }
        } else {
            y = ly;
            out.has_lines = true;
            for f in frags {
                let mut f = f;
                f.x += offset;
                f.y += y + baseline;
                let Placed { x, y, frag } = f;
                let mut frag = frag;
                let oof = std::mem::take(&mut frag.oof);
                for (o, sx, sy) in oof {
                    out.oof.push((o, sx + x, sy + y));
                }
                out.kids.push(Placed { x, y, frag });
            }
            for (c, ox) in oofs {
                out.oof.push((c, ox + offset, y));
            }
            if out.first_baseline.is_none() {
                out.first_baseline = Some(y + baseline);
            }
            out.last_baseline = Some(y + baseline);
            y += height;
        }
        // floats that didn't fit on the line go below it
        for c in deferred {
            place(ctx, &mut out, c, co.1 + y);
        }
    }
    out.height = y;
    out
}

#[cfg(test)]
mod tests {
    use super::super::tests::{geometry_of, rect};

    #[test]
    fn pre_line_keeps_newlines() {
        let geo = geometry_of(
            "<body style=margin:0><p style='white-space:pre-line;margin:0;line-height:20px'>a\n  b</p><p style='margin:0;line-height:20px'>a\nb</p>",
            400,
            300,
        );
        assert_eq!(rect(&geo, "p", 0)[3], 40.);
        assert_eq!(rect(&geo, "p", 1)[3], 20.);
    }

    #[test]
    fn nowrap_keeps_atomic_inlines_on_one_line() {
        let geo = geometry_of(
            r#"<body style="margin:0"><div style="white-space:nowrap;width:50px">
            <i style="display:inline-block;width:40px;height:10px"></i><i
            style="display:inline-block;width:40px;height:10px"></i></div>"#,
            400,
            300,
        );
        assert_eq!(rect(&geo, "i", 0)[1], rect(&geo, "i", 1)[1]);
    }

    #[test]
    #[cfg_attr(windows, ignore = "no fc-match for system fonts on Windows, #2583")]
    fn inline_table_shares_the_line() {
        let geo = geometry_of(
            r#"<body style="margin:0"><div>a<table style="display:inline-table"><tr><td>x</td></tr></table>b</div>"#,
            400,
            300,
        );
        let (div, table) = (rect(&geo, "div", 0), rect(&geo, "table", 0));
        assert!(table[0] > 0., "{table:?}");
        assert!(table[3] >= div[3] - 1., "{table:?} {div:?}");
    }

    #[test]
    fn sub_and_sup_leave_the_baseline() {
        let geo = geometry_of(
            "<body style=margin:0><p style='margin:0;font-size:20px'>a<span>b</span><sub>c</sub><sup>d</sup></p>",
            400,
            200,
        );
        let (span, sub, sup) = (
            rect(&geo, "span", 0),
            rect(&geo, "sub", 0),
            rect(&geo, "sup", 0),
        );
        // Both are smaller than the span, so on the baseline their tops would sit lower.
        assert!(sub[1] > span[1] + 4., "{sub:?} {span:?}");
        assert!(sup[1] < span[1], "{sup:?} {span:?}");
    }
}
