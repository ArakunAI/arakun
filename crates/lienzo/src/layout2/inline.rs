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
use super::{
    Clamp, Ctx, Deco, DecoBox, Frag, FragKind, Placed, Space, bp, font_spec, len_lu, margins,
};
use crate::style::{Computed, Display, LineHeight, SKIP_ALL, SKIP_END, SKIP_START};
use crate::value::Len;

pub struct IfcResult {
    pub kids: Vec<Placed>,
    pub oof: Vec<(usize, Lu, Lu)>,
    pub height: Lu,
    pub first_baseline: Option<Lu>,
    pub last_baseline: Option<Lu>,
    pub has_lines: bool,
    /// line boxes made
    pub lines: u32,
    /// stopped at a line-clamp's last line with content left over
    pub clamped: bool,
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

/// text-transform of a text: `prev` is the character before it in the inline content
/// (capitalize starts a word after a character that is not part of one).
fn transform(s: &Computed, t: &str, prev: &mut char) -> String {
    use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};
    let words: Vec<&str> = s.text_transform.split_whitespace().collect();
    let has = |w: &str| words.contains(&w);
    // whole strings, so a final sigma lowercases to ς
    let mut out = if has("uppercase") {
        t.to_uppercase()
    } else if has("lowercase") {
        t.to_lowercase()
    } else {
        t.to_string()
    };
    if has("capitalize") {
        let mut cap = String::with_capacity(out.len());
        for ch in out.chars() {
            let starts_word = !(prev.is_alphanumeric() || matches!(*prev, '\'' | '\u{2019}' | '_'));
            *prev = ch;
            if starts_word && ch.general_category_group() == GeneralCategoryGroup::Letter {
                cap.extend(ch.to_uppercase());
            } else {
                cap.push(ch);
            }
        }
        out = cap;
    } else if let Some(c) = t.chars().last() {
        *prev = c;
    }
    if has("full-size-kana") {
        out = out.chars().map(full_size_kana).collect();
    }
    if has("full-width") {
        out = out.chars().map(full_width).collect();
    }
    out
}

/// text-transform: full-width: ASCII printables as their full-width forms (the space
/// becomes U+3000 once white space is collapsed, in `collect`).
fn full_width(c: char) -> char {
    match c {
        '!'..='~' => char::from_u32(c as u32 - 0x21 + 0xFF01).unwrap_or(c),
        _ => c,
    }
}

/// text-transform: full-size-kana: small kana as their full-size forms.
fn full_size_kana(c: char) -> char {
    const SMALL: &str =
        "ぁぃぅぇぉゕゖっゃゅょゎァィゥェォヵㇰヶㇱㇲッㇳㇴㇵㇶㇷㇸㇹㇺャュョㇻㇼㇽㇾㇿヮｧｨｩｪｫｯｬｭｮ";
    const FULL: &str =
        "あいうえおかけつやゆよわアイウエオカクケシスツトヌハヒフヘホムヤユヨラリルレロワｱｲｳｴｵﾂﾔﾕﾖ";
    SMALL
        .chars()
        .position(|s| s == c)
        .and_then(|i| FULL.chars().nth(i))
        .unwrap_or(c)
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

/// The atoms of `n`'s inline content; `first_line`: with the boxes' first-line copies.
fn collect(
    ctx: &mut Ctx,
    n: usize,
    p: &mut Para,
    prev_space: &mut bool,
    prev_char: &mut char,
    first_line: bool,
) {
    let kids = ctx.tree.boxes[n].children.clone();
    for c in kids {
        let node = &ctx.tree.boxes[c];
        // the box the atoms name: its first-line copy on the first line
        let fc = if first_line {
            ctx.tree.first_line.get(&c).copied().unwrap_or(c)
        } else {
            c
        };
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
                let s = &ctx.tree.boxes[fc].style;
                let text = transform(s, t, prev_char);
                let mut chars = Vec::new();
                let item = p.items.len();
                let collapse = collapses(s);
                // pre-line collapses spaces but keeps newlines as forced breaks
                let keep_newlines = s.white_space == "pre-line";
                let wide = s
                    .text_transform
                    .split_whitespace()
                    .any(|w| w == "full-width");
                for ch in text.chars() {
                    if wide && ch == ' ' && !collapse {
                        p.atoms.push(Atom::Char {
                            item,
                            i: chars.len(),
                            space: false,
                        });
                        chars.push('\u{3000}');
                        *prev_space = false;
                    } else if collapse
                        && matches!(ch, ' ' | '\t' | '\n' | '\r' | '\x0c')
                        && !(keep_newlines && ch == '\n')
                    {
                        if *prev_space {
                            continue;
                        }
                        *prev_space = true;
                        if wide {
                            // full-width turns the collapsed space into an ideographic one
                            p.atoms.push(Atom::Char {
                                item,
                                i: chars.len(),
                                space: false,
                            });
                            chars.push('\u{3000}');
                            continue;
                        }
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
                    node: fc,
                    chars,
                    glyphs: Arc::new(Vec::new()),
                    sorted: false,
                    wrap: wraps(s),
                });
            }
            Kind::Br => {
                p.atoms.push(Atom::Br(fc));
                *prev_space = true;
                *prev_char = '\n';
            }
            _ if is_atomic(ctx, c) => {
                if !wraps(&ctx.tree.boxes[n].style) {
                    p.nowrap_atomics.insert(c);
                }
                p.atoms.push(Atom::Atomic(c));
                *prev_space = false;
                *prev_char = '\u{fffc}';
            }
            _ => {
                p.atoms.push(Atom::Open(fc));
                collect(ctx, c, p, prev_space, prev_char, first_line);
                p.atoms.push(Atom::Close(fc));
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

/// text-indent of block container `n`'s lines, a percentage of `cb_w` (None: as zero,
/// when measuring): the indent, and whether the first line is the element's first
/// formatted line. The first line of an anonymous block is only when the block comes
/// first in its parent (CSS 2 §16.1).
fn text_indent(ctx: &Ctx, n: usize, cb_w: Option<Lu>) -> (Lu, bool) {
    let s = ctx.style(n);
    let indent = len_lu(s.text_indent, cb_w).unwrap_or(Lu(0));
    let node = &ctx.tree.boxes[n];
    // an anonymous flex or grid item is not an anonymous block: it always has one
    let first = !matches!(node.kind, Kind::Anon)
        || node.parent.is_none_or(|p| {
            let parent = &ctx.tree.boxes[p];
            let d = parent.style.display;
            d.is_flex()
                || d.is_grid()
                || parent
                    .children
                    .iter()
                    .find(|&&c| !ctx.tree.boxes[c].is_oof() && !ctx.tree.boxes[c].is_float())
                    == Some(&n)
        });
    (indent, first)
}

/// Whether a line takes the indent: the first formatted line, with each-line every line
/// after a forced break too, and with hanging every other line instead.
fn indented(s: &Computed, first_formatted: bool, after_forced: bool) -> bool {
    (first_formatted || (s.text_indent_each_line && after_forced)) != s.text_indent_hanging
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
        Some(Len::Calc(p, v)) => -Lu::from_f32(line_height(s, m).to_f32() * p / 100.0 + v),
        _ => Lu(0),
    }
}

/// How far down vertical-align moves a box's baseline from its parent's
/// (InlineBoxState::ApplyBaselineShift): `own` is the box's alignment box (its
/// line-height box, or an atomic inline's margin box) about its baseline, `parent` the
/// box it sits in. None for top and bottom, which align to the line box once its
/// height is known.
fn baseline_shift(ctx: &mut Ctx, c: usize, own: FontHeight, parent: usize) -> Option<Lu> {
    use crate::style::{
        VALIGN_BOTTOM, VALIGN_CENTER, VALIGN_CENTRAL, VALIGN_MIDDLE, VALIGN_SUB, VALIGN_SUPER,
        VALIGN_TEXT_BOTTOM, VALIGN_TEXT_TOP, VALIGN_TOP,
    };
    let (kw, base) = {
        let s = ctx.style(c);
        (s.valign, s.valign_base)
    };
    if matches!(kw, VALIGN_TOP | VALIGN_BOTTOM | VALIGN_CENTER) {
        return None;
    }
    let (pspec, pfs) = {
        let ps = ctx.style(parent);
        (font_spec(ps), ps.font_size)
    };
    // the baseline the box aligns by (alignment-baseline)
    let align = if matches!(kw, VALIGN_MIDDLE | VALIGN_TEXT_TOP | VALIGN_TEXT_BOTTOM) {
        kw
    } else {
        base
    };
    let aligned = match align {
        // the box's middle at the parent's baseline plus half its x-height
        VALIGN_MIDDLE => {
            (own.ascent - own.descent) / 2
                - Lu::from_f32_round(ctx.fonts.metrics(&pspec).x_height / 2.)
        }
        // the box's top or bottom at the top or bottom of the parent's content area
        VALIGN_TEXT_TOP => own.ascent - ctx.fonts.metrics(&pspec).ascent,
        VALIGN_TEXT_BOTTOM => ctx.fonts.metrics(&pspec).descent - own.descent,
        // the box's middle halfway between the parent's ascent and descent
        VALIGN_CENTRAL => {
            let pm = ctx.fonts.metrics(&pspec);
            (own.ascent - own.descent) / 2 - (pm.ascent - pm.descent) / 2
        }
        _ => Lu(0),
    };
    // then the shift (baseline-shift)
    let shift = match kw {
        VALIGN_SUB => Lu::from_f32(pfs) / 5 + Lu::from_int(1),
        VALIGN_SUPER => -(Lu::from_f32(pfs) / 3 + Lu::from_int(1)),
        _ => {
            let spec = font_spec(ctx.style(c));
            let m = ctx.fonts.metrics(&spec);
            vertical_shift(ctx.style(c), &m)
        }
    };
    Some(aligned + shift)
}

/// A box with vertical-align: top or bottom (or baseline-shift: center), placed once
/// the line box is known: its fragments `start..end`, its height above and below its
/// baseline, its keyword and the offset from its first fragment's y to its baseline.
struct Pending {
    start: usize,
    end: usize,
    height: FontHeight,
    kw: u8,
    base_off: Lu,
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
    if let Some(p) = ctx.paras.get(&(n, false)) {
        return p.clone();
    }
    let p = std::rc::Rc::new(build_paragraph(ctx, n, false));
    ctx.paras.insert((n, false), p.clone());
    p
}

/// The content as the first formatted line lays it out under `::first-line`: the same
/// atoms with the first-line copies of the boxes, shaped with their fonts (Blink lays
/// the first line out with the first-line style). None without `::first-line`, or when
/// its text-transform changes the number of characters.
fn first_line_paragraph(ctx: &mut Ctx, n: usize, p: &Para) -> Option<std::rc::Rc<Para>> {
    if !ctx.tree.first_line.contains_key(&n) {
        return None;
    }
    let p1 = match ctx.paras.get(&(n, true)) {
        Some(p1) => p1.clone(),
        None => {
            let p1 = std::rc::Rc::new(build_paragraph(ctx, n, true));
            ctx.paras.insert((n, true), p1.clone());
            p1
        }
    };
    (p1.atoms.len() == p.atoms.len()).then_some(p1)
}

fn build_paragraph(ctx: &mut Ctx, n: usize, first_line: bool) -> Para {
    let mut p = Para {
        atoms: Vec::new(),
        items: Vec::new(),
        break_before: Vec::new(),
        nowrap_atomics: Default::default(),
    };
    let mut prev_space = true;
    collect(ctx, n, &mut p, &mut prev_space, &mut ' ', first_line);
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
            || s.valign != 0
            || s.valign_base != 0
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
            // word-spacing widens each word separator (a space or a no-break space)
            let st = ctx.style(p.items[i].node);
            let ws = ((st.word_spacing + st.word_spacing_pct / 100. * st.font_size) * 65536.)
                .round() as i64;
            let chars = &p.items[i].chars;
            let in_item: Vec<_> = glyphs
                .iter()
                .filter(|gl| gl.ch >= a && gl.ch < b)
                .copied()
                .collect();
            // the spacing goes after the separator's whole cluster, so a mark on it stays put
            let mine: Vec<_> = in_item
                .iter()
                .enumerate()
                .map(|(j, &g)| {
                    let ch = g.ch - a;
                    let last_of_cluster = in_item.get(j + 1).is_none_or(|n| n.ch != g.ch);
                    let sep =
                        ws != 0 && last_of_cluster && matches!(chars.get(ch), Some(' ' | '\u{a0}'));
                    super::fonts::Glyph {
                        ch,
                        adv: if sep { g.adv + ws } else { g.adv },
                        ..g
                    }
                })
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
    let p1 = first_line_paragraph(ctx, n, &p);
    let ctx_ro: &Ctx = ctx;
    // text-indent widens the lines it starts (a percentage counts as zero here)
    let (indent, first_formatted) = text_indent(ctx_ro, n, None);
    let block_style = ctx_ro.style(n);
    // the widest line, the first one with its ::first-line style
    let widest = |avail: Lu, v: &[Lu]| {
        let mut w = Lu(0);
        let mut pos = 0;
        let mut first = true;
        let mut after_forced = true;
        while pos < p.atoms.len() {
            let pp: &Para = if first {
                p1.as_deref().unwrap_or(&p)
            } else {
                &p
            };
            let end = break_one(ctx_ro, pp, &me, pos, avail, Lu(0), Some(v));
            let ind = if indented(block_style, first && first_formatted, after_forced) {
                indent
            } else {
                Lu(0)
            };
            w = w.max(line_width(ctx_ro, pp, &me, pos, end, Lu(0), Some(v)) + ind);
            after_forced = matches!(pp.atoms[end - 1], Atom::Br(_) | Atom::Newline(_));
            pos = end;
            first = false;
        }
        w
    };
    let mut mn = widest(Lu(0), &mins);
    let mut mx = widest(Lu::MAX, &maxs);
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
    /// out-of-flow boxes on the line: node, static x, whether content comes before it
    oofs: Vec<(usize, Lu, bool)>,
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
    first_line: bool,
    indent: Lu,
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
    let mut oofs: Vec<(usize, Lu, bool)> = Vec::new();
    // the inline box stack: (node, metrics, fragment index of the box, start x)
    struct BoxState {
        node: usize,
        metrics: FontHeight,
        frag_start: usize,
        x: Lu,
        /// the box starts on this line (else it goes on from the line before)
        has_start: bool,
    }
    let mut stack: Vec<BoxState> = vec![BoxState {
        node: n,
        metrics: strut(block_style, &block_metrics),
        frag_start: 0,
        x: Lu(0),
        has_start: true,
    }];
    let mut pending: Vec<Pending> = Vec::new();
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
    // text-indent moves the line's content (and counts in its used width)
    let mut x = indent;
    let mut empty = true;
    let open_box = |ctx: &mut Ctx,
                    stack: &mut Vec<BoxState>,
                    frags: &mut Vec<Placed>,
                    c: usize,
                    x: Lu,
                    has_start: bool| {
        let s = ctx.style(c);
        let m = ctx.fonts.metrics(&font_spec(s));
        stack.push(BoxState {
            node: c,
            metrics: strut(s, &m),
            frag_start: frags.len(),
            x,
            has_start,
        });
    };
    for &c in &open_before {
        open_box(ctx, &mut stack, &mut frags, c, x, false);
    }
    let close_box = |ctx: &mut Ctx,
                     stack: &mut Vec<BoxState>,
                     frags: &mut Vec<Placed>,
                     pending: &mut Vec<Pending>,
                     x: Lu,
                     has_end: bool|
     -> Lu {
        let st = stack.pop().unwrap();
        let c = st.node;
        let s = ctx.style(c);
        let m = ctx.fonts.metrics(&font_spec(s));
        let own = strut(s, &m);
        let (_, _, br, mr) = edges(s, content_w);
        let x_end = if has_end { x + br } else { x };
        let bv = bp(s, content_w);
        let parent = stack.last().unwrap().node;
        let shift = baseline_shift(ctx, c, own, parent);
        // the box fragment: its font's ascent/descent plus padding and borders
        let mut f = Frag::new(c, x_end - st.x, m.ascent + m.descent + bv.v());
        f.kind = FragKind::InlineBox;
        f.sliced = u8::from(!st.has_start) | (u8::from(!has_end) << 1);
        let mut metrics = st.metrics;
        let d = shift.unwrap_or(Lu(0));
        metrics.shift(d);
        // position: relative moves the box and its content, not the line
        let (rx, ry) = ctx.relative_offset(c, content_w, cb_h);
        for k in st.frag_start..frags.len() {
            frags[k].y += d + ry;
            frags[k].x += rx;
        }
        frags.insert(
            st.frag_start,
            Placed {
                x: st.x + rx,
                y: d - m.ascent - bv.top + ry,
                frag: f,
            },
        );
        // the fragments of top and bottom boxes inside move along
        for p in pending.iter_mut().filter(|p| p.start >= st.frag_start) {
            p.start += 1;
            p.end += 1;
        }
        match shift {
            Some(_) => stack.last_mut().unwrap().metrics.unite(metrics),
            None => pending.push(Pending {
                start: st.frag_start,
                end: frags.len(),
                height: metrics,
                kw: ctx.style(c).valign,
                base_off: m.ascent + bv.top - ry,
            }),
        }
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
                    f.strong_rtl = it.chars[ci0.min(it.chars.len())..ci1.min(it.chars.len())]
                        .iter()
                        .find_map(|&c| strong_char(c));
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
                    if !ts.decos.is_empty() {
                        f.deco = Some(Arc::new(space_runs(
                            &it.chars,
                            f.glyphs.as_deref().unwrap(),
                            ts.skip_spaces & SKIP_ALL != 0,
                        )));
                    }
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
                open_box(ctx, &mut stack, &mut frags, c, x, true);
                x += bl;
                let e = edges(ctx.style(c), content_w);
                if e.0 != Lu(0) || e.1 != Lu(0) || e.2 != Lu(0) || e.3 != Lu(0) {
                    empty = false;
                }
            }
            Atom::Close(_) => {
                let s = ctx.style(stack.last().unwrap().node);
                let (_, _, br, _) = edges(s, content_w);
                let adv = close_box(ctx, &mut stack, &mut frags, &mut pending, x, true);
                let _ = br;
                x += adv;
            }
            Atom::Atomic(c) => {
                let (f, w, ml, mt, mb) = me.atomic[k].clone().unwrap();
                let s = ctx.style(c);
                let _ = s;
                let base = atomic_baseline(ctx, c, &f, mt, mb);
                let mut metrics = FontHeight {
                    ascent: base,
                    descent: mt + f.h + mb - base,
                };
                let parent = stack.last().unwrap().node;
                let shift = baseline_shift(ctx, c, metrics, parent);
                let (rx, ry) = ctx.relative_offset(c, content_w, cb_h);
                let d = shift.unwrap_or(Lu(0));
                metrics.shift(d);
                frags.push(Placed {
                    x: x + ml + rx,
                    y: d - base + mt + ry,
                    frag: f,
                });
                match shift {
                    Some(_) => stack.last_mut().unwrap().metrics.unite(metrics),
                    None => pending.push(Pending {
                        start: frags.len() - 1,
                        end: frags.len(),
                        height: metrics,
                        kw: ctx.style(c).valign,
                        base_off: base - mt - ry,
                    }),
                }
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
            Atom::Oof(c) => oofs.push((c, x, x > Lu(0))),
            Atom::Float(_) => {}
        }
        k += 1;
    }
    // boxes still open continue on the next line: close them without end edges
    while stack.len() > 1 {
        close_box(ctx, &mut stack, &mut frags, &mut pending, x, false);
    }
    let used = x;
    // ::first-line's background: a box around the line's content, under it
    if first_line && !frags.is_empty() {
        let s = ctx.style(n);
        if s.background_color.a > 0. || !s.background_images.is_empty() {
            let m = ctx.fonts.metrics(&font_spec(s));
            let mut f = Frag::new(n, used, m.ascent + m.descent);
            f.kind = FragKind::InlineBox;
            frags.insert(
                0,
                Placed {
                    x: Lu(0),
                    y: -m.ascent,
                    frag: f,
                },
            );
            for p in &mut pending {
                p.start += 1;
                p.end += 1;
            }
        }
    }
    let root = stack.pop().unwrap();
    // top and bottom boxes: the line box grows to hold them, then they go to its top or
    // bottom (LineBoxFragmentBuilder / InlineLayoutStateStack::ApplyBaselineShift)
    use crate::style::{VALIGN_CENTER, VALIGN_TOP};
    let mut lm = root.metrics;
    for p in &pending {
        let h = p.height.ascent + p.height.descent;
        let extra = h - (lm.ascent + lm.descent);
        if extra > Lu(0) {
            match p.kw {
                VALIGN_TOP => lm.descent += extra,
                VALIGN_CENTER => {
                    lm.ascent += extra / 2;
                    lm.descent += extra - extra / 2;
                }
                _ => lm.ascent += extra,
            }
        }
    }
    // outer boxes first (they close after the boxes in them), so the inner ones end at
    // the line's top or bottom too
    for p in pending.iter().rev() {
        let now = frags[p.start].y + p.base_off;
        let want = match p.kw {
            VALIGN_TOP => -lm.ascent + p.height.ascent,
            // the box's middle at the line box's
            VALIGN_CENTER => {
                (lm.descent - lm.ascent) / 2 + (p.height.ascent - p.height.descent) / 2
            }
            _ => lm.descent - p.height.descent,
        };
        for f in &mut frags[p.start..p.end] {
            f.y += want - now;
        }
    }
    decorating_boxes(
        ctx,
        n,
        &mut frags,
        block_metrics.ascent,
        content_w,
        first_line,
    );
    Line {
        frags,
        oofs,
        empty,
        used,
        ascent: lm.ascent,
        height: lm.ascent + lm.descent,
        spaces,
    }
}

/// A decoration skips spaces (IsDecorationSkipSpace): ASCII whitespace and Unicode space
/// separators.
fn skip_space(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_whitespace()
    } else {
        unicode_properties::UnicodeGeneralCategory::general_category(c)
            == unicode_properties::GeneralCategory::SpaceSeparator
    }
}

/// A decorated fragment's leading and trailing space widths, and with `interior` its
/// space runs between other characters (ComputeSpaceSkipWidths,
/// ComputeInteriorSpaceRects).
fn space_runs(chars: &[char], glyphs: &[super::fonts::Glyph], interior: bool) -> Deco {
    // each glyph's span and whether its character is a space
    let mut spans: Vec<(f32, f32, bool)> = Vec::with_capacity(glyphs.len());
    let mut pen: i64 = 0;
    for g in glyphs {
        let x0 = pen as f32 / 65536.;
        pen += g.adv;
        spans.push((
            x0,
            pen as f32 / 65536.,
            chars.get(g.ch).is_some_and(|&c| skip_space(c)),
        ));
    }
    let total = pen as f32 / 65536.;
    let lead_n = spans.iter().take_while(|s| s.2).count();
    let blank = lead_n == spans.len();
    let trail_n = if blank {
        0
    } else {
        spans.iter().rev().take_while(|s| s.2).count()
    };
    let lead = if lead_n > 0 { spans[lead_n - 1].1 } else { 0. };
    let trail = if trail_n > 0 {
        total - spans[spans.len() - trail_n].0
    } else {
        0.
    };
    let mut gaps = Vec::new();
    if interior && !blank {
        let mut k = lead_n;
        while k < spans.len() - trail_n {
            if spans[k].2 {
                let a = spans[k].0;
                while k < spans.len() - trail_n && spans[k].2 {
                    k += 1;
                }
                gaps.push((a, spans[k - 1].1));
            } else {
                k += 1;
            }
        }
    }
    Deco {
        lead,
        trail,
        blank,
        gaps,
        ..Default::default()
    }
}

/// Each decorated text fragment's decorating boxes (InlinePaintContext::SyncDecoratingBox),
/// once the line's boxes have their vertical positions: for each decoration, the
/// outermost ancestor that holds it. An inline box on the line is measured from its
/// fragment; a block's decorations from the anonymous box around the line, whose top is
/// the baseline less the block's ascent (y here is relative to the baseline).
fn decorating_boxes(
    ctx: &Ctx,
    n: usize,
    frags: &mut [Placed],
    block_ascent: Lu,
    content_w: Lu,
    first_line: bool,
) {
    for j in 0..frags.len() {
        let f = &frags[j];
        if f.frag.kind != FragKind::Text
            || f.frag.node == usize::MAX
            || ctx.style(f.frag.node).decos.is_empty()
        {
            continue;
        }
        let t = f.frag.node;
        let decos = &ctx.style(t).decos;
        let skip = ctx.style(t).skip_spaces;
        // text-decoration-skip-spaces: spaces at the line's start and end (other text
        // fragments before or after this one are all spaces; atomic inlines count as content)
        let blank_side = |r: &[Placed]| {
            r.iter().all(|k| match k.frag.kind {
                FragKind::Text => k.frag.deco.as_ref().map_or_else(
                    || k.frag.glyphs.as_ref().is_none_or(|g| g.is_empty()),
                    |d| d.blank,
                ),
                FragKind::InlineBox => true,
                FragKind::Box => false,
            })
        };
        let first = blank_side(&frags[..j]);
        let last = blank_side(&frags[j + 1..]);
        let mut deco = f.frag.deco.as_deref().cloned().unwrap_or_default();
        let all = skip & SKIP_ALL != 0;
        deco.start = if first && (all || skip & SKIP_START != 0) {
            deco.lead
        } else {
            0.
        };
        deco.end = if last && (all || skip & SKIP_END != 0) {
            deco.trail
        } else {
            0.
        };
        if deco.blank && (first || last) && skip != 0 {
            deco.start = 0.;
            deco.end = f.frag.w.to_f32();
        }
        if all && last && !deco.blank {
            deco.end += ctx.style(t).letter_spacing.max(0.);
        }
        let mut out = Vec::with_capacity(decos.len());
        for (i, d) in decos.iter().enumerate() {
            let mut e = t;
            while let Some(p) = ctx.tree.boxes[e].parent {
                let p = if first_line {
                    ctx.tree.first_line.get(&p).copied().unwrap_or(p)
                } else {
                    p
                };
                if ctx.style(p).decos.get(i).map(|q| q.id) != Some(d.id) {
                    break;
                }
                e = p;
            }
            let inline = frags[..j]
                .iter()
                .rev()
                .find(|k| k.frag.kind == FragKind::InlineBox && k.frag.node == e && e != n);
            let mut b = match inline {
                Some(k) => DecoBox {
                    node: e,
                    dy: k.y + bp(ctx.style(e), content_w).top - f.y,
                    prev: false,
                    next: false,
                    before: 0.,
                    after: 0.,
                },
                None => DecoBox {
                    node: n,
                    dy: -block_ascent - f.y,
                    prev: false,
                    next: false,
                    before: 0.,
                    after: 0.,
                },
            };
            if d.has_inset() {
                // the neighbouring leaves on the line (inline boxes are not leaves)
                let same = |k: Option<&Placed>| {
                    k.is_some_and(|k| {
                        k.frag.kind == FragKind::Text
                            && k.frag.w > Lu(0)
                            && ctx
                                .style(k.frag.node)
                                .decos
                                .get(i)
                                .is_some_and(|q| q.same(d))
                    })
                };
                b.prev = same(
                    frags[..j]
                        .iter()
                        .rev()
                        .find(|k| k.frag.kind != FragKind::InlineBox),
                );
                b.next = same(
                    frags[j + 1..]
                        .iter()
                        .find(|k| k.frag.kind != FragKind::InlineBox),
                );
            }
            out.push(b);
        }
        deco.boxes = out;
        frags[j].frag.deco = Some(Arc::new(deco));
    }
}

/// How the line ending at atom `end` aligns: text-align, or text-align-last on the last
/// line and on a line a forced break ends (auto: text-align, with justify as start).
fn line_align<'s>(s: &'s Computed, p: &Para, end: usize, ctx: &Ctx) -> &'s str {
    let last = end >= p.atoms.len()
        || matches!(p.atoms[end - 1], Atom::Br(_) | Atom::Newline(_))
        || !has_content_from(ctx, p, end);
    let align = match (last, s.text_align_last.as_str()) {
        (false, _) => s.text_align.as_str(),
        (true, "auto") if s.text_align == "justify" => "start",
        (true, "auto") => s.text_align.as_str(),
        (true, l) => l,
    };
    // text-justify: none turns justification off
    if align == "justify" && s.text_justify_none {
        "start"
    } else {
        align
    }
}

/// A character's strong direction: Some(true) right to left, Some(false) left to right
/// (digits too), None for neutrals.
fn strong_char(c: char) -> Option<bool> {
    if super::tree::is_rtl(c) {
        Some(true)
    } else if c.is_alphanumeric() {
        Some(false)
    } else {
        None
    }
}

/// The first strong direction in the text under a line piece: Some(true) for right to
/// left, Some(false) for left to right (digits count as left to right), None for none.
fn strong_dir(ctx: &Ctx, f: &Frag) -> Option<bool> {
    if f.node == usize::MAX {
        return None;
    }
    match (&ctx.tree.boxes[f.node].kind, f.kind) {
        (Kind::Text(_), FragKind::Text) => f.strong_rtl,
        (_, FragKind::InlineBox) => f.kids.iter().find_map(|k| strong_dir(ctx, &k.frag)),
        _ => None,
    }
}

/// UAX #9's reordering (rule L2) of a line's pieces: each piece takes the level of its
/// first strong character (neutral pieces between two of the same direction take it,
/// else the paragraph's), and runs at each level from the highest down to the lowest
/// odd one reverse. Pieces keep their widths and the space after them. Inside a piece
/// nothing moves (the shaper ran each right-to-left run already).
fn bidi_reorder(ctx: &Ctx, frags: &mut [Placed], rtl: bool) {
    if frags.len() < 2 {
        return;
    }
    let dirs: Vec<Option<bool>> = frags.iter().map(|f| strong_dir(ctx, &f.frag)).collect();
    if !rtl && !dirs.contains(&Some(true)) {
        return;
    }
    let para = rtl as u8;
    let level = |d: bool| -> u8 {
        match (para, d) {
            (0, false) => 0,
            (0, true) => 1,
            (_, true) => 1,
            (_, false) => 2,
        }
    };
    let n = frags.len();
    let mut levels = vec![para; n];
    for i in 0..n {
        levels[i] = match dirs[i] {
            Some(d) => level(d),
            None => {
                let prev = dirs[..i].iter().rev().find_map(|d| *d);
                let next = dirs[i + 1..].iter().find_map(|d| *d);
                match (prev, next) {
                    (Some(a), Some(b)) if a == b => level(a),
                    _ => para,
                }
            }
        };
    }
    // each piece's advance: its width and the space before the next one
    let mut order: Vec<usize> = (0..n).collect();
    let start = frags.iter().map(|f| f.x).min().unwrap_or(Lu(0));
    let mut adv = Vec::with_capacity(n);
    for i in 0..n {
        let next = if i + 1 < n {
            frags[i + 1].x
        } else {
            frags[i].x + frags[i].frag.w
        };
        adv.push((next - frags[i].x).max(frags[i].frag.w));
    }
    let max = *levels.iter().max().unwrap();
    let mut lv = max;
    while lv >= 1 {
        let mut i = 0;
        while i < n {
            if levels[order[i]] >= lv {
                let j = (i..n).find(|&k| levels[order[k]] < lv).unwrap_or(n);
                order[i..j].reverse();
                i = j;
            } else {
                i += 1;
            }
        }
        lv -= 1;
    }
    if order.iter().enumerate().all(|(i, &k)| i == k) {
        return;
    }
    let mut x = start;
    let mut xs = vec![Lu(0); n];
    for &k in &order {
        xs[k] = x;
        x += adv[k];
    }
    for (f, x) in frags.iter_mut().zip(xs) {
        f.x = x;
    }
}

/// Whether atoms from `k` on put anything on a line (text other than collapsible
/// spaces, an atomic inline, a forced break).
fn has_content_from(ctx: &Ctx, p: &Para, k: usize) -> bool {
    p.atoms[k.min(p.atoms.len())..].iter().any(|a| match *a {
        Atom::Char { space, item, .. } => !(space && collapses(ctx.style(p.items[item].node))),
        Atom::Atomic(_) | Atom::Br(_) | Atom::Newline(_) => true,
        _ => false,
    })
}

/// The "…" a clamped block's last line ends with, shaped in the block's style, and its
/// font's ascent.
fn ellipsis(ctx: &mut Ctx, n: usize) -> (Frag, Lu) {
    let spec = font_spec(ctx.style(n));
    let glyphs = ctx.fonts.shape("\u{2026}", &spec);
    let m = ctx.fonts.metrics(&spec);
    let mut f = Frag::new(
        n,
        Lu::from_f32_ceil(FontDb::width_of(&glyphs, 0..1)),
        m.ascent + m.descent,
    );
    f.kind = FragKind::Text;
    f.glyphs = Some(glyphs);
    (f, m.ascent)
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
/// `clamp`: inside a line-clamp, the lines that may still be shown and whether content
/// follows this paragraph in the clamping container.
pub fn layout(
    ctx: &mut Ctx,
    n: usize,
    content_w: Lu,
    cb_h: Option<Lu>,
    co: (Lu, Lu),
    clamp: Option<Clamp>,
) -> IfcResult {
    let p = paragraph(ctx, n);
    let p1 = first_line_paragraph(ctx, n, &p);
    let n1 = ctx.tree.first_line.get(&n).copied().unwrap_or(n);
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
        lines: 0,
        clamped: false,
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
    // the last placed line's end x (after alignment) and baseline
    let mut prev_end: Option<(Lu, Lu)> = None;
    let (indent, first_formatted) = text_indent(ctx, n, Some(content_w));
    // the line about to be made follows a forced break (or starts the block)
    let mut after_forced = true;
    while pos < atoms {
        if out.clamped || clamp.is_some_and(|c| out.lines >= c.lines) {
            // out-of-flow boxes past the clamp point still show
            for a in &p.atoms[pos..] {
                if let Atom::Oof(c) = *a {
                    out.oof.push((c, Lu(0), y));
                }
            }
            break;
        }
        let mut deferred: Vec<usize> = Vec::new();
        let mut ly = y;
        let mut lh = line_guess;
        let mut tries = 0;
        // the first formatted line lays out with ::first-line's styles
        let (pl, nl): (&Para, usize) = match &p1 {
            Some(p1) if !out.has_lines => (p1, n1),
            _ => (&p, n),
        };
        let ind = if indented(
            ctx.style(n),
            !out.has_lines && first_formatted,
            after_forced,
        ) {
            indent
        } else {
            Lu(0)
        };
        let (end, line, l, r) = loop {
            if has_floats {
                // floats at the start of the line go at its top
                let mut k = pos;
                while k < atoms {
                    match pl.atoms[k] {
                        Atom::Float(c) => {
                            if !done[k] {
                                done[k] = true;
                                place(ctx, &mut out, c, co.1 + ly);
                            }
                        }
                        Atom::Char {
                            space: true, item, ..
                        } if collapses(ctx.style(pl.items[item].node)) => {}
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
            let end = break_one(ctx, pl, &me, pos, avail - ind, content_w, None);
            if has_floats {
                // a float inside the line goes on it if it fits beside what precedes it;
                // then the line is broken again in the narrower band
                let mut again = false;
                for k in pos..end {
                    let Atom::Float(c) = pl.atoms[k] else {
                        continue;
                    };
                    if done[k] {
                        continue;
                    }
                    done[k] = true;
                    if deferred.is_empty()
                        && ind
                            + line_width(ctx, pl, &me, pos, k, content_w, None)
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
            let mut line = build_line(
                ctx,
                pl,
                &me,
                nl,
                pos,
                end,
                content_w,
                cb_h,
                0.,
                nl != n,
                ind,
            );
            // text-align: justify spreads the free space over the spaces of the line
            if line_align(ctx.style(n), pl, end, ctx) == "justify"
                && line.spaces > 0
                && (r - l) > line.used
            {
                let expand = ((r - l) - line.used).to_f32() / line.spaces as f32;
                line = build_line(
                    ctx,
                    pl,
                    &me,
                    nl,
                    pos,
                    end,
                    content_w,
                    cb_h,
                    expand,
                    nl != n,
                    ind,
                );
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
        // line-clamp: auto: a line that would end below the box's max-height is where
        // the clamp happens; the line before it takes the ellipsis
        if !line.empty
            && let Some(bottom) = clamp.and_then(|c| c.bottom)
            && co.1 + ly + line.height > bottom
        {
            if let Some((x, base)) = prev_end {
                let (f, ascent) = ellipsis(ctx, n);
                out.kids.push(Placed {
                    x,
                    y: base - ascent,
                    frag: f,
                });
            }
            out.clamped = true;
            continue;
        }
        pos = end;
        if !line.empty {
            after_forced = matches!(pl.atoms[end - 1], Atom::Br(_) | Atom::Newline(_));
        }
        let Line {
            mut frags,
            oofs,
            empty,
            mut used,
            ascent: baseline,
            height,
            ..
        } = line;
        // the clamp's last line, with content after it, ends with an ellipsis
        // (block-ellipsis: auto, in the block container's style)
        let last = !empty
            && clamp.is_some_and(|c| {
                out.lines + 1 == c.lines && (c.more || has_content_from(ctx, &p, end))
            });
        if last {
            let (f, ascent) = ellipsis(ctx, n);
            let w = f.w;
            frags.push(Placed {
                x: used,
                y: -ascent,
                frag: f,
            });
            used += w;
            out.clamped = true;
        }
        let align = line_align(ctx.style(n), pl, end, ctx);
        // unicode-bidi: plaintext takes each line's direction from its first strong
        // character (lines here stand for the paragraphs between forced breaks)
        let rtl = if ctx.style(n).bidi_plaintext {
            frags
                .iter()
                .find_map(|f| strong_dir(ctx, &f.frag))
                .unwrap_or(ctx.style(n).rtl)
        } else {
            ctx.style(n).rtl
        };
        bidi_reorder(ctx, &mut frags, rtl);
        let space_left = (r - l) - used;
        let to_end = if space_left > Lu(0) {
            space_left
        } else {
            Lu(0)
        };
        let offset = (l - co.0)
            + match (align, rtl) {
                ("center" | "-webkit-center" | "-internal-center", _) => {
                    (space_left / 2).clamp_negative_to_zero()
                }
                ("right" | "-webkit-right", _) | ("end", false) | ("start" | "justify", true) => {
                    to_end
                }
                _ => Lu(0),
            };
        // a block-level out-of-flow box's static position is at the line's start, below
        // the line when content precedes it (InlineLayoutAlgorithm::PlaceOutOfFlowObjects)
        let block_level = |ctx: &Ctx, c: usize| {
            !ctx.style(c).display.is_inline_level() && !ctx.style(c).inline_origin
        };
        if empty {
            for (c, ox, _) in oofs {
                let ox = if block_level(ctx, c) && rtl {
                    ctx.oof_rtl.insert(c);
                    r - co.0
                } else if block_level(ctx, c) {
                    l - co.0
                } else if rtl {
                    // its place in the right-to-left line, which runs from the right
                    ctx.oof_rtl.insert(c);
                    offset + (used - ox)
                } else {
                    ox + offset
                };
                out.oof.push((c, ox, y));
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
            for (c, ox, after) in oofs {
                if block_level(ctx, c) {
                    let sx = if rtl {
                        ctx.oof_rtl.insert(c);
                        r - co.0
                    } else {
                        l - co.0
                    };
                    out.oof.push((c, sx, if after { y + height } else { y }));
                } else if rtl {
                    ctx.oof_rtl.insert(c);
                    out.oof.push((c, offset + (used - ox), y));
                } else {
                    out.oof.push((c, ox + offset, y));
                }
            }
            if out.first_baseline.is_none() {
                out.first_baseline = Some(y + baseline);
            }
            out.last_baseline = Some(y + baseline);
            prev_end = Some((offset + used, y + baseline));
            y += height;
            out.lines += 1;
        }
        // floats that didn't fit on the line go below it
        for c in deferred {
            place(ctx, &mut out, c, co.1 + y);
        }
    }
    out.height = y;
    decorated_runs(ctx, &mut out.kids);
    out
}

/// For decorations with text-decoration-inset, each text fragment's share of its
/// decorated run (TextDecorationInfo::ComputeDecoratedRunMetrics): the widths of the
/// leaves before and after it, over all lines, that carry an equal decoration.
fn decorated_runs(ctx: &Ctx, kids: &mut [Placed]) {
    if !kids.iter().any(|k| {
        k.frag.kind == FragKind::Text && ctx.style(k.frag.node).decos.iter().any(|d| d.has_inset())
    }) {
        return;
    }
    // the leaves in order: text fragments and atomic inlines (floats are not on lines)
    let leaves: Vec<usize> = (0..kids.len())
        .filter(|&k| {
            kids[k].frag.kind == FragKind::Text
                || (kids[k].frag.kind == FragKind::Box && ctx.style(kids[k].frag.node).float == 0)
        })
        .collect();
    let carries = |k: usize, i: usize, d: &crate::style::AppliedDeco| {
        kids[k].frag.kind == FragKind::Text
            && ctx
                .style(kids[k].frag.node)
                .decos
                .get(i)
                .is_some_and(|q| q.same(d))
    };
    let mut sizes: Vec<(usize, usize, f32, f32)> = Vec::new();
    for (li, &k) in leaves.iter().enumerate() {
        if kids[k].frag.kind != FragKind::Text || kids[k].frag.deco.is_none() {
            continue;
        }
        for (i, d) in ctx.style(kids[k].frag.node).decos.iter().enumerate() {
            if !d.has_inset() {
                continue;
            }
            let before: f32 = leaves[..li]
                .iter()
                .rev()
                .take_while(|&&m| carries(m, i, d))
                .map(|&m| kids[m].frag.w.to_f32())
                .sum();
            let after: f32 = leaves[li + 1..]
                .iter()
                .take_while(|&&m| carries(m, i, d))
                .map(|&m| kids[m].frag.w.to_f32())
                .sum();
            sizes.push((k, i, before, after));
        }
    }
    for (k, i, before, after) in sizes {
        if let Some(deco) = kids[k].frag.deco.as_mut() {
            let b = &mut Arc::make_mut(deco).boxes[i];
            (b.before, b.after) = (before, after);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::layout2::fonts::FontDb;
    use crate::layout2::tests::{geometry_of, nth_rect};
    use crate::layout2::tree::Builder;
    use crate::style::Stylesheet;

    struct NoRes;
    impl crate::Resources for NoRes {
        fn fetch(&self, _: &str) -> Option<Vec<u8>> {
            None
        }
    }

    /// The border boxes of the elements with an id, laid out at 800×600: (id, [x, y, w, h]).
    pub(crate) fn boxes(html: &str) -> Vec<(String, [f64; 4])> {
        let doc = scraper::Html::parse_document(html);
        let css: Vec<String> = doc
            .select(&scraper::Selector::parse("style").unwrap())
            .map(|s| s.text().collect())
            .collect();
        let sheet = Stylesheet::parse(&css);
        let tree = Builder::build(&doc, &sheet, &NoRes);
        let mut fonts =
            FontDb::new(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts"));
        let (_, geo) = crate::layout2::layout_document(&tree, &mut fonts, 800, 600);
        let ids: Vec<Option<String>> = {
            fn walk(e: scraper::ElementRef, out: &mut Vec<Option<String>>) {
                out.push(e.value().attr("id").map(String::from));
                if e.value().name() == "svg" {
                    return;
                }
                for c in e.children().filter_map(scraper::ElementRef::wrap) {
                    walk(c, out);
                }
            }
            let mut v = Vec::new();
            walk(doc.root_element(), &mut v);
            v
        };
        geo.elements
            .iter()
            .zip(ids)
            .filter_map(|((_, r), id)| id.map(|id| (id, *r)))
            .collect()
    }

    pub(crate) fn rect(html: &str, id: &str) -> [f64; 4] {
        boxes(html)
            .into_iter()
            .find(|(i, _)| i == id)
            .unwrap_or_else(|| panic!("no #{id}"))
            .1
    }

    const IB: &str = "display:inline-block;width:10px;height:10px";

    #[test]
    fn text_indent_moves_the_first_line() {
        let html = |indent: &str, align: &str| {
            format!(
                "<body style='margin:0'><div style='width:100px;text-indent:{indent};text-align:{align}'><i id=a style='{IB}'></i> <i id=b style='{IB};width:90px'></i></div>"
            )
        };
        // the first line starts 20px in; the second does not
        assert_eq!(rect(&html("20px", "left"), "a")[0], 20.);
        assert_eq!(rect(&html("20px", "left"), "b")[0], 0.);
        // a percentage of the block's width, and hanging indents the other lines
        assert_eq!(rect(&html("10%", "left"), "a")[0], 10.);
        assert_eq!(rect(&html("10px hanging", "left"), "a")[0], 0.);
        assert_eq!(rect(&html("10px hanging", "left"), "b")[0], 10.);
        // centered in the space the indent leaves
        assert_eq!(rect(&html("20px", "center"), "a")[0], 55.);
    }

    #[test]
    fn word_spacing_widens_each_space() {
        let html = |ws: &str| {
            format!(
                "<body style='margin:0'><div style='word-spacing:{ws};font-size:20px'><i style='{IB}'></i> <i id=b style='{IB}'></i></div>"
            )
        };
        let base = rect(&html("normal"), "b")[0];
        assert_eq!(rect(&html("7px"), "b")[0], base + 7.);
        // a percentage of the font size
        assert_eq!(rect(&html("50%"), "b")[0], base + 10.);
    }

    #[test]
    fn text_align_last_aligns_the_last_line() {
        let html = |align: &str| {
            format!(
                "<body style='margin:0'><div style='width:100px;{align}'><i id=a style='{IB};width:95px'></i> <i id=b style='{IB}'></i></div>"
            )
        };
        assert_eq!(rect(&html("text-align-last:right"), "b")[0], 90.);
        assert_eq!(rect(&html("text-align-last:right"), "a")[0], 0.);
        assert_eq!(
            rect(&html("text-align:justify;text-align-last:center"), "b")[0],
            45.
        );
        // justify-all justifies the last line too
        let html = format!(
            "<body style='margin:0'><div style='width:100px;text-align:justify-all'><i style='{IB}'></i> <i id=b style='{IB}'></i></div>"
        );
        assert_eq!(rect(&html, "b")[0], 90.);
        let html = format!(
            "<body style='margin:0'><div style='width:100px;text-align:justify-all;text-justify:none'><i style='{IB}'></i> <i id=b style='{IB}'></i></div>"
        );
        assert!(rect(&html, "b")[0] < 20.);
    }

    #[test]
    fn a_block_in_an_inline_splits_it() {
        // the block takes the full width on its own, between the inline's parts, and the
        // inline's border is not around it
        let html = format!(
            "<body style='margin:0'><div style='width:200px'><span id=s style='border:5px solid;padding:0 3px'><i id=a style='{IB}'></i><div id=d style='height:10px'></div><i id=b style='{IB}'></i></span></div>"
        );
        let d = rect(&html, "d");
        assert_eq!((d[0], d[2]), (0., 200.));
        let (a, b) = (rect(&html, "a"), rect(&html, "b"));
        // the start edge before the first part, none before the last
        assert_eq!(a[0], 8.);
        assert_eq!(b[0], 0.);
        assert!(a[1] < d[1] && d[1] + d[3] <= b[1], "{a:?} {d:?} {b:?}");
        // a relatively positioned inline moves the block it split too
        let html = "<body style='margin:0'><div style='width:200px'><span style='position:relative;left:7px;top:3px'><div id=d style='height:10px'></div></span></div>";
        assert_eq!(&rect(html, "d")[..2], &[7., 3.]);
        // nested inlines split at every level
        let html = format!(
            "<body style='margin:0'><div style='width:200px'><span><em><i id=a style='{IB}'></i><p id=d style='margin:0;height:10px'></p></em></span></div>"
        );
        assert_eq!(rect(&html, "d")[2], 200.);
    }

    #[test]
    fn vertical_align_keywords_place_boxes_in_the_line() {
        // no strut: a 50px box sets the baseline at 50, a 10px box aligns against it
        let y = |va: &str| {
            let html = format!(
                "<body style='margin:0'><div style='font-size:0;line-height:0'><i style='{IB};height:50px'></i><i id=a style='{IB};vertical-align:{va}'></i></div>"
            );
            rect(&html, "a")[1]
        };
        assert_eq!(y("baseline"), 40.);
        assert_eq!(y("top"), 0.);
        assert_eq!(y("bottom"), 40.);
        assert_eq!(y("middle"), 45.);
        assert_eq!(y("sub"), 41.);
        assert_eq!(y("super"), 39.);
        assert_eq!(y("10px"), 30.);
        // a top box taller than the line makes the line taller below
        let html = format!(
            "<body style='margin:0'><div id=d style='font-size:0;line-height:0'><i style='{IB};height:20px'></i><i id=a style='{IB};height:60px;vertical-align:top'></i></div>"
        );
        assert_eq!(rect(&html, "a")[1], 0.);
        assert_eq!(rect(&html, "d")[3], 60.);
    }

    #[test]
    fn text_transform_capitalizes_words_and_widens_ascii() {
        let mut st = crate::style::Computed::root();
        let t = |st: &crate::style::Computed, s: &str, prev: char| {
            let mut p = prev;
            super::transform(st, s, &mut p)
        };
        st.text_transform = "capitalize".into();
        assert_eq!(
            t(&st, "filler text, don't 3rd x-ray", ' '),
            "Filler Text, Don't 3rd X-Ray"
        );
        // a word that goes on from the text before stays as it is
        assert_eq!(t(&st, "ller", 'i'), "ller");
        // only letters: a circled letter is a symbol
        assert_eq!(t(&st, "\u{24d0}\u{24d1}", ' '), "\u{24d0}\u{24d1}");
        st.text_transform = "lowercase".into();
        assert_eq!(t(&st, "ΟΔΥΣΣΕΥΣ", ' '), "οδυσσευς");
        st.text_transform = "full-width".into();
        assert_eq!(t(&st, "a1!", ' '), "\u{ff41}\u{ff11}\u{ff01}");
        st.text_transform = "full-size-kana".into();
        assert_eq!(t(&st, "ァっ", ' '), "アつ");
    }

    #[test]
    fn baseline_shift_and_alignment_baseline_are_vertical_align_longhands() {
        let y = |st: &str| {
            let html = format!(
                "<body style='margin:0'><div style='font-size:0;line-height:0'><i style='{IB};height:50px'></i><i id=a style='{IB};{st}'></i></div>"
            );
            rect(&html, "a")[1]
        };
        // positive lengths raise
        assert_eq!(y("baseline-shift:10px"), 30.);
        assert_eq!(y("baseline-shift:top"), 0.);
        // center: the box's middle at the line box's (50px line, 10px box)
        assert_eq!(y("baseline-shift:center"), 20.);
        assert_eq!(y("alignment-baseline:middle"), 45.);
        // both: aligned by its middle, then raised
        assert_eq!(y("alignment-baseline:middle;baseline-shift:5px"), 40.);
        assert_eq!(y("vertical-align:middle;baseline-shift:5px"), 40.);
    }

    #[test]
    fn text_indent_skips_an_anonymous_block_after_a_block() {
        let html = format!(
            "<body style='margin:0'><div style='text-indent:30px'><p style='margin:0'><i id=a style='{IB}'></i></p><i id=b style='{IB}'></i></div>"
        );
        assert_eq!(rect(&html, "a")[0], 30.);
        assert_eq!(rect(&html, "b")[0], 0.);
        // each-line indents after a forced break too
        let html = format!(
            "<body style='margin:0'><div style='text-indent:30px each-line'><i id=a style='{IB}'></i><br><i id=b style='{IB}'></i></div>"
        );
        assert_eq!(rect(&html, "b")[0], 30.);
    }

    #[test]
    fn pre_line_keeps_newlines() {
        let geo = geometry_of(
            "<body style=margin:0><p style='white-space:pre-line;margin:0;line-height:20px'>a\n  b</p><p style='margin:0;line-height:20px'>a\nb</p>",
            400,
            300,
        );
        assert_eq!(nth_rect(&geo, "p", 0)[3], 40.);
        assert_eq!(nth_rect(&geo, "p", 1)[3], 20.);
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
        assert_eq!(nth_rect(&geo, "i", 0)[1], nth_rect(&geo, "i", 1)[1]);
    }

    #[test]
    fn inline_table_shares_the_line() {
        let geo = geometry_of(
            r#"<body style="margin:0"><div>a<table style="display:inline-table"><tr><td>x</td></tr></table>b</div>"#,
            400,
            300,
        );
        let (div, table) = (nth_rect(&geo, "div", 0), nth_rect(&geo, "table", 0));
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
            nth_rect(&geo, "span", 0),
            nth_rect(&geo, "sub", 0),
            nth_rect(&geo, "sup", 0),
        );
        // Both are smaller than the span, so on the baseline their tops would sit lower.
        assert!(sub[1] > span[1] + 4., "{sub:?} {span:?}");
        assert!(sup[1] < span[1], "{sup:?} {span:?}");
    }
}
