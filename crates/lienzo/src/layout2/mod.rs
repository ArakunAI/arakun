//! Layout as Blink's LayoutNG does it, in LayoutUnits: block flow with margin
//! collapsing, inline formatting contexts (lines), flex and grid, out-of-flow
//! positioning. The result is a fragment tree of border-box rects and text fragments.
//!
//! Each algorithm follows its Blink counterpart (third_party/blink/renderer/core/
//! layout/…); the file and function are named where an exact rule is replicated.

pub mod fonts;
pub mod tree;
pub mod unit;

mod block;
pub mod excl;
mod flex;
mod grid;
pub mod inline;
mod marker;
pub mod table;

use std::collections::HashMap;

use crate::style::{Computed, Display, Position};
use crate::value::{Len, Sizing};
use fonts::{FontDb, FontSpec};
use std::sync::Arc;
use tree::{Kind, Tree};
pub use unit::{LayoutUnit, Lu};

/// A fragment: a box's border box (or an inline box's piece on a line, or a run of text
/// on a line) with its children placed relative to its top-left corner.
#[derive(Debug, Clone)]
pub struct Frag {
    pub node: usize,
    pub kind: FragKind,
    pub w: Lu,
    pub h: Lu,
    pub kids: Vec<Placed>,
    /// baselines from the border-box top
    pub first_baseline: Option<Lu>,
    pub last_baseline: Option<Lu>,
    /// the content-based border-box block size, before height/min/max apply
    pub intrinsic_h: Lu,
    /// out-of-flow descendants waiting for their containing block: node, static
    /// position relative to this fragment
    pub oof: Vec<(usize, Lu, Lu)>,
    /// a text fragment's glyphs, character indices relative to its text item
    pub glyphs: Option<Arc<Vec<fonts::Glyph>>>,
    /// a decorated text fragment's decorating boxes and skipped spaces
    pub deco: Option<Arc<Deco>>,
    /// an inline box piece without its left edge (1) or right edge (2): the box goes on
    /// from the line before or onto the next (box-decoration-break: slice)
    pub sliced: u8,
    /// a text fragment's first strong direction: Some(true) right to left (bidi)
    pub strong_rtl: Option<bool>,
}

/// How a decorated text fragment's decorations run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Deco {
    /// the decorating box of each applied decoration
    pub boxes: Vec<DecoBox>,
    /// px left out at the start and the end (text-decoration-skip-spaces)
    pub start: f32,
    pub end: f32,
    /// interior space runs left out (skip-spaces: all), x relative to the fragment
    pub gaps: Vec<(f32, f32)>,
    /// the widths of the leading and trailing spaces, and whether there is nothing else
    pub lead: f32,
    pub trail: f32,
    pub blank: bool,
}

/// The decorating box of one of a text fragment's decorations on its line
/// (InlinePaintContext's DecoratingBox): the inline box that applied it, or for a
/// decoration of a block, the anonymous inline box around the line's content.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecoBox {
    /// the box whose style and font place the lines
    pub node: usize,
    /// its content box top relative to the fragment's top
    pub dy: Lu,
    /// text-decoration-inset: whether the leaves next to the fragment on its line carry
    /// the decoration too (box-decoration-break: clone), and the decorated run's width
    /// before and after the fragment (slice)
    pub prev: bool,
    pub next: bool,
    pub before: f32,
    pub after: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FragKind {
    Box,
    /// a piece of an inline box (span) on one line
    InlineBox,
    Text,
}

#[derive(Debug, Clone)]
pub struct Placed {
    pub x: Lu,
    pub y: Lu,
    pub frag: Frag,
}

impl Frag {
    pub fn new(node: usize, w: Lu, h: Lu) -> Frag {
        Frag {
            node,
            kind: FragKind::Box,
            w,
            h,
            kids: Vec::new(),
            first_baseline: None,
            last_baseline: None,
            intrinsic_h: h,
            oof: Vec::new(),
            glyphs: None,
            deco: None,
            sliced: 0,
            strong_rtl: None,
        }
    }
    /// Adds a child at (x, y), taking over its pending out-of-flow descendants.
    pub fn place(&mut self, x: Lu, y: Lu, mut f: Frag) {
        for (n, sx, sy) in std::mem::take(&mut f.oof) {
            self.oof.push((n, sx + x, sy + y));
        }
        self.kids.push(Placed { x, y, frag: f });
    }
}

/// A collapsed-margin accumulator (MarginStrut).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Strut {
    pub pos: Lu,
    pub neg: Lu,
}

impl Strut {
    pub fn of(m: Lu) -> Strut {
        let mut s = Strut::default();
        s.append(m);
        s
    }
    pub fn append(&mut self, m: Lu) {
        if m.0 < 0 {
            self.neg = self.neg.min(m);
        } else {
            self.pos = self.pos.max(m);
        }
    }
    pub fn union(&mut self, o: Strut) {
        self.pos = self.pos.max(o.pos);
        self.neg = self.neg.min(o.neg);
    }
    pub fn sum(&self) -> Lu {
        self.pos + self.neg
    }
}

/// What the parent offers a child (ConstraintSpace).
#[derive(Debug, Clone, Copy)]
pub struct Space {
    /// the containing block's inline size: stretch target and % basis
    pub avail_w: Lu,
    /// definite containing-block block size for % heights
    pub cb_h: Option<Lu>,
    /// border-box sizes imposed by the parent (flex/grid, stretch)
    pub fixed_w: Option<Lu>,
    pub fixed_h: Option<Lu>,
    /// auto inline size shrinks to fit instead of stretching
    pub shrink: bool,
    /// the box establishes a formatting context whatever its style says
    pub new_fc: bool,
    /// a fixed block size that counts as definite for the children's percentages
    pub fixed_h_definite: bool,
    /// measuring a column flex item: its own block size counts as indefinite, so its
    /// content decides (ConstraintSpace::IsInitialBlockSizeIndefinite)
    pub block_indefinite: bool,
    /// inside a line-clamp container: what this box may still show
    pub clamp: Option<Clamp>,
}

/// The rest of a line-clamp for a box inside the clamping container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Clamp {
    /// line boxes still shown (u32::MAX: no count, line-clamp: auto)
    pub lines: u32,
    /// line-clamp: auto: lines must end above this block offset (BFC coordinates)
    pub bottom: Option<Lu>,
    /// content follows this box in the container (the last shown line then ends with an
    /// ellipsis)
    pub more: bool,
}

impl Space {
    pub fn block(avail_w: Lu, cb_h: Option<Lu>) -> Space {
        Space {
            avail_w,
            cb_h,
            fixed_w: None,
            fixed_h: None,
            shrink: false,
            new_fc: false,
            fixed_h_definite: true,
            block_indefinite: false,
            clamp: None,
        }
    }
}

/// A box's result with the margins it lets through (for margin collapsing).
#[derive(Clone)]
pub struct Laid {
    pub frag: Frag,
    /// the box's top margin collapsed with its first children's
    pub top: Strut,
    pub bottom: Strut,
    /// empty block whose top and bottom margins collapse through it
    pub through: bool,
    /// line boxes in the box's own block formatting context (line-clamp counts them)
    pub lines: u32,
    /// line-clamp stopped here: what follows in the container is not shown
    pub clamped: bool,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Sides {
    pub top: Lu,
    pub right: Lu,
    pub bottom: Lu,
    pub left: Lu,
}

impl Sides {
    pub fn h(&self) -> Lu {
        self.left + self.right
    }
    pub fn v(&self) -> Lu {
        self.top + self.bottom
    }
}

/// MinimumValueForLength: px truncated to a LayoutUnit, % of `base` in float.
pub fn len_lu(l: Len, base: Option<Lu>) -> Option<Lu> {
    match l {
        Len::Px(v) => Some(Lu::from_f32(v)),
        Len::Pct(p) => base.map(|b| Lu::from_f32(b.to_f32() * p / 100.0)),
        // a keyword's size comes from the box's contents (Ctx::width_of)
        Len::Auto | Len::Size(_) => None,
        Len::Calc(p, px) => base.map(|b| Lu::from_f32(b.to_f32() * p / 100.0 + px)),
    }
}

/// Border widths as computed: under 1px rounds up to 1, the rest floors
/// (StyleBuilderConverter::ClampLineWidth).
pub fn border_width(w: f32) -> Lu {
    if w > 0. && w < 1. {
        Lu::from_int(1)
    } else {
        Lu::from_int(w.floor() as i32)
    }
}

pub fn borders(s: &Computed) -> Sides {
    // collapsed borders are halves, kept exact
    let b = if s.collapsed.is_some() {
        s.border_width.map(Lu::from_f32)
    } else {
        s.border_width.map(border_width)
    };
    Sides {
        top: b[0],
        right: b[1],
        bottom: b[2],
        left: b[3],
    }
}

pub fn paddings(s: &Computed, cb_w: Lu) -> Sides {
    let p = s.padding.map(|l| {
        len_lu(l, Some(cb_w))
            .unwrap_or(Lu(0))
            .clamp_negative_to_zero()
    });
    Sides {
        top: p[0],
        right: p[1],
        bottom: p[2],
        left: p[3],
    }
}

/// Margins against the containing block's inline size; auto is zero here.
pub fn margins(s: &Computed, cb_w: Lu) -> Sides {
    let m = s.margin.map(|l| len_lu(l, Some(cb_w)).unwrap_or(Lu(0)));
    Sides {
        top: m[0],
        right: m[1],
        bottom: m[2],
        left: m[3],
    }
}

pub fn bp(s: &Computed, cb_w: Lu) -> Sides {
    let b = borders(s);
    let p = paddings(s, cb_w);
    Sides {
        top: b.top + p.top,
        right: b.right + p.right,
        bottom: b.bottom + p.bottom,
        left: b.left + p.left,
    }
}

pub fn font_spec(s: &Computed) -> FontSpec {
    FontSpec {
        families: s.font_family.clone(),
        weight: s.font_weight as f32,
        italic: s.italic,
        stretch: s.font_stretch,
        size: s.font_size,
        letter_spacing: s.letter_spacing,
        features: s.font_features.clone(),
    }
}

/// Geometry per DOM element and text node, in CSS px, ready to compare with
/// getBoundingClientRect and Range.getClientRects.
pub struct Geometry {
    pub elements: Vec<(String, [f64; 4])>,
    /// (parent element index, ordinal, rects)
    pub texts: Vec<(usize, usize, String, Vec<[f64; 4]>)>,
}

pub struct Ctx<'a> {
    pub tree: &'a Tree,
    pub fonts: &'a mut FontDb,
    pub viewport: (Lu, Lu),
    minmax: HashMap<usize, (Lu, Lu)>,
    /// LayoutResult cache: a box laid out again in the same space (flex and grid measure
    /// their items several times) reuses the result instead of nesting the work
    results: HashMap<(usize, SpaceKey), Laid>,
    /// each inline formatting context's shaped content (inline::paragraph)
    paras: HashMap<(usize, bool), std::rc::Rc<inline::Para>>,
    /// which edge of an out-of-flow box its static position is (0 start, 1 center,
    /// 2 end, per axis): a flex container aligns its absolute children
    pub static_edges: HashMap<usize, (u8, u8)>,
    /// results that depend on floats, keyed by what the box sees of the exclusion
    /// space, with the floats it placed itself
    float_results: HashMap<(usize, SpaceKey, u64), (Laid, Vec<excl::Float>, Lu)>,
    /// the floats of the block formatting context being laid out
    pub excl: excl::Exclusions,
    /// where the parent puts the next box's border box, in its BFC's coordinates (the
    /// parent's guess; it lays the box out again if the guess was wrong and floats
    /// were involved)
    pub bfc_pos: (Lu, Lu),
    /// an out-of-flow box whose containing block is a grid area: the area (x, y, w, h)
    /// from its grid container's padding box
    pub oof_area: HashMap<usize, (Lu, Lu, Lu, Lu)>,
    /// an out-of-flow child of a grid: the size of the rectangle at its static position
    /// that justify-self and align-self align it in when its insets are auto
    pub oof_static: HashMap<usize, (Lu, Lu)>,
    /// a subgrid's tracks, from its parent grid
    pub(crate) subgrid: HashMap<usize, grid::Sub>,
    /// a subgrid's items' block size contributions to its rows, for its parent grid
    pub(crate) sub_contribs: HashMap<usize, Vec<grid::LineContrib>>,
    /// out-of-flow boxes whose static position is the right edge of a right-to-left
    /// block's content box
    pub oof_rtl: std::collections::HashSet<usize>,
}

type SpaceKey = (
    i32,
    Option<i32>,
    Option<i32>,
    Option<i32>,
    u8,
    Option<Clamp>,
);

fn space_key(s: &Space) -> SpaceKey {
    let flags = s.shrink as u8
        | (s.new_fc as u8) << 1
        | (s.fixed_h_definite as u8) << 2
        | (s.block_indefinite as u8) << 3;
    (
        s.avail_w.0,
        s.cb_h.map(|v| v.0),
        s.fixed_w.map(|v| v.0),
        s.fixed_h.map(|v| v.0),
        flags,
        s.clamp,
    )
}

impl<'a> Ctx<'a> {
    pub fn new(tree: &'a Tree, fonts: &'a mut FontDb, vw: i32, vh: i32) -> Ctx<'a> {
        Ctx {
            tree,
            fonts,
            viewport: (Lu::from_int(vw), Lu::from_int(vh)),
            minmax: HashMap::new(),
            results: HashMap::new(),
            paras: HashMap::new(),
            static_edges: HashMap::new(),
            float_results: HashMap::new(),
            excl: excl::Exclusions::default(),
            bfc_pos: (Lu(0), Lu(0)),
            oof_area: HashMap::new(),
            oof_static: HashMap::new(),
            subgrid: HashMap::new(),
            sub_contribs: HashMap::new(),
            oof_rtl: Default::default(),
        }
    }

    pub fn style(&self, n: usize) -> &'a Computed {
        &self.tree.boxes[n].style
    }

    pub fn is_new_fc(&self, n: usize, space: &Space) -> bool {
        let s = self.style(n);
        space.new_fc
            || Some(n) == Some(self.tree.root)
            || s.overflow_hidden
            || s.flow_root
            || s.float != 0
            || matches!(
                s.display,
                Display::InlineBlock
                    | Display::Flex
                    | Display::InlineFlex
                    | Display::Grid
                    | Display::InlineGrid
                    | Display::Table
                    | Display::InlineTable
                    | Display::TableCell
                    | Display::TableCaption
            )
            || matches!(s.position, Position::Absolute | Position::Fixed)
            || matches!(self.tree.boxes[n].kind, Kind::Replaced(_))
    }

    /// Whether the box gets an exclusion space of its own (a formatting context root of
    /// any kind).
    pub fn own_bfc(&self, n: usize, space: &Space) -> bool {
        let node = &self.tree.boxes[n];
        let d = node.style.display;
        matches!(node.kind, Kind::Replaced(_))
            || d.is_flex()
            || d.is_grid()
            || d.is_table()
            || self.is_new_fc(n, space)
    }

    /// Lays out float `c` and places it in the exclusion space at or below `origin_y`,
    /// inside the inline range [cl, cr] of its containing block (all in BFC
    /// coordinates). Returns the fragment and its border-box top-left (with any
    /// relative offset) in BFC coordinates.
    pub fn float_box(
        &mut self,
        c: usize,
        cb_w: Lu,
        cb_h: Option<Lu>,
        origin_y: Lu,
        cl: Lu,
        cr: Lu,
    ) -> (Frag, Lu, Lu) {
        let space = Space {
            shrink: true,
            new_fc: true,
            ..Space::block(cb_w, cb_h)
        };
        let f = self.layout(c, &space).frag;
        let s = self.style(c);
        let m = margins(s, cb_w);
        let w = (m.left + f.w + m.right).clamp_negative_to_zero();
        let h = (m.top + f.h + m.bottom).clamp_negative_to_zero();
        let (x, y) = self
            .excl
            .place(s.float == 1, w, h, origin_y, cl, cr, s.clear);
        if std::env::var_os("LZ_GEO").is_some() {
            let tag = self.tree.boxes[c]
                .dom
                .and_then(|d| self.tree.elements.get(d))
                .map_or("?", |e| e.0.as_str());
            eprintln!(
                "float {c} {tag} margin box {:.2},{:.2} {:.2}x{:.2} (BFC)",
                x.to_f32(),
                y.to_f32(),
                w.to_f32(),
                h.to_f32()
            );
        }
        let (rx, ry) = self.relative_offset(c, cb_w, cb_h);
        (f, x + m.left + rx, y + m.top + ry)
    }

    /// Children that take part in flow (not out-of-flow).
    pub fn in_flow(&self, n: usize) -> impl Iterator<Item = usize> + 'a {
        let t = self.tree;
        t.boxes[n]
            .children
            .iter()
            .copied()
            .filter(move |&c| !t.boxes[c].is_oof() && !t.boxes[c].is_float())
    }

    /// Whether a block container's children are inline-level (it holds lines).
    pub fn children_inline(&self, n: usize) -> bool {
        let t = self.tree;
        t.boxes[n]
            .children
            .iter()
            .all(|&c| t.boxes[c].is_inline_level() || t.boxes[c].is_oof() || t.boxes[c].is_float())
            && t.boxes[n]
                .children
                .iter()
                .any(|&c| t.boxes[c].is_inline_level())
    }

    /// The box's border-box inline size (ComputeInlineSizeForFragment).
    pub fn inline_size(&mut self, n: usize, space: &Space) -> Lu {
        if let Some(w) = space.fixed_w {
            return w;
        }
        let node = &self.tree.boxes[n];
        // an anonymous block fills its container; anonymous flex/grid items size like
        // any other item
        let in_fc = node.parent.is_some_and(|p| {
            let d = self.style(p).display;
            d.is_flex() || d.is_grid()
        });
        if matches!(node.kind, Kind::Anon) && !in_fc {
            return space.avail_w;
        }
        let s = self.style(n);
        let bpad = bp(s, space.avail_w);
        let size = match self.width_of(n, s.width, space.avail_w, bpad) {
            Some(w) => w,
            None => {
                let h = self.definite_height_alone(n, space, bpad);
                if let Some(w) = self.width_from_ratio(n, h, bpad) {
                    w
                } else {
                    let m = margins(s, space.avail_w);
                    let stretch = space.avail_w - m.h();
                    let w = if space.shrink {
                        let (mn, mx) = self.min_max(n);
                        mx.min(mn.max(stretch))
                    } else {
                        stretch
                    };
                    self.clamp_transferred(n, w, space.cb_h, bpad)
                }
            }
        };
        self.clamp_width(n, size, space.avail_w, bpad)
    }

    /// The preferred aspect ratio of a box that is not replaced, as LayoutUnits, and
    /// whether it is the border box's (else the content box's).
    fn ratio(&self, n: usize) -> Option<((Lu, Lu), bool)> {
        let node = &self.tree.boxes[n];
        if matches!(node.kind, Kind::Replaced(_)) {
            return None;
        }
        let r = node.style.aspect_ratio?;
        let lu = unit::layout_ratio_from_sizef(r.w, r.h);
        // a ratio too small for a LayoutUnit can't transfer a size
        (lu.0.0 > 0 && lu.1.0 > 0).then_some((lu, node.style.box_sizing_border && !r.auto))
    }

    pub fn has_ratio(&self, n: usize) -> bool {
        self.ratio(n).is_some()
    }

    /// The border-box height the aspect ratio gives for border-box width `w`
    /// (BlockSizeFromAspectRatio).
    pub fn height_from_width(&self, n: usize, w: Lu, bpad: Sides) -> Option<Lu> {
        let ((rw, rh), border) = self.ratio(n)?;
        Some(if border {
            w.mul_div(rh, rw).max(bpad.v())
        } else {
            (w - bpad.h()).clamp_negative_to_zero().mul_div(rh, rw) + bpad.v()
        })
    }

    /// The border-box width the aspect ratio gives for border-box height `h`.
    pub fn width_from_height(&self, n: usize, h: Lu, bpad: Sides) -> Option<Lu> {
        let ((rw, rh), border) = self.ratio(n)?;
        Some(if border {
            h.mul_div(rw, rh).max(bpad.h())
        } else {
            (h - bpad.v()).clamp_negative_to_zero().mul_div(rw, rh) + bpad.h()
        })
    }

    /// The width a definite height gives through the aspect ratio, never under the
    /// min-content width unless the box clips or has a min-width (css-sizing-4 §5.2.1).
    pub fn width_from_ratio(&mut self, n: usize, h: Option<Lu>, bpad: Sides) -> Option<Lu> {
        let w = self.width_from_height(n, h?, bpad)?;
        let s = self.style(n);
        Some(if s.min_width == Len::Auto && !s.overflow_hidden {
            w.max(self.min_max(n).0)
        } else {
            w
        })
    }

    /// An automatic width inside the limits that a definite min-height and max-height
    /// transfer through the aspect ratio.
    fn clamp_transferred(&self, n: usize, w: Lu, cb_h: Option<Lu>, bpad: Sides) -> Lu {
        if !self.has_ratio(n) {
            return w;
        }
        let s = self.style(n);
        let limit = |l: Len| {
            self.resolve_height(l, s, cb_h, bpad)
                .and_then(|h| self.width_from_height(n, h, bpad))
        };
        let w = limit(s.max_height).map_or(w, |mx| w.min(mx));
        limit(s.min_height).map_or(w, |mn| w.max(mn))
    }

    /// A width as a border-box size: a length, or a keyword measured from the box's
    /// contents and the room in its containing block.
    pub fn width_of(&mut self, n: usize, l: Len, cb_w: Lu, bpad: Sides) -> Option<Lu> {
        let s = self.style(n);
        let Len::Size(k) = l else {
            return self.resolve_width(l, s, cb_w, bpad);
        };
        let room = cb_w - margins(s, cb_w).h();
        Some(self.keyword_width(n, k, room, bpad))
    }

    /// A sizing keyword as a border-box width, with `room` for the border box.
    fn keyword_width(&mut self, n: usize, k: Sizing, room: Lu, bpad: Sides) -> Lu {
        if k == Sizing::Stretch {
            return room.max(bpad.h());
        }
        // percentage paddings are zero in the content's own sizes
        let extra = bpad.h() - bp(self.style(n), Lu(0)).h();
        let (mn, mx) = self.min_max(n);
        let (mn, mx) = (mn + extra, mx + extra);
        match k {
            Sizing::MinContent => mn,
            Sizing::MaxContent => mx,
            _ => mx.min(mn.max(room)),
        }
    }

    /// width/min-width/max-width to a border-box size, if it is not auto.
    pub fn resolve_width(&self, l: Len, s: &Computed, cb_w: Lu, bpad: Sides) -> Option<Lu> {
        let v = len_lu(l, Some(cb_w))?;
        Some(if s.box_sizing_border {
            v.max(bpad.h())
        } else {
            v + bpad.h()
        })
    }

    pub fn clamp_width(&mut self, n: usize, size: Lu, cb_w: Lu, bpad: Sides) -> Lu {
        let s = self.style(n);
        // a replaced box's keywords ask for the size being computed here
        let replaced = matches!(self.tree.boxes[n].kind, Kind::Replaced(_));
        let mut limit = |l: Len| match l {
            Len::Size(_) if replaced => None,
            l => self.width_of(n, l, cb_w, bpad),
        };
        let mut w = size;
        if let Some(mx) = limit(s.max_width) {
            w = w.min(mx);
        }
        if let Some(mn) = limit(s.min_width) {
            w = w.max(mn);
        }
        w.max(bpad.h())
    }

    pub fn resolve_height(
        &self,
        l: Len,
        s: &Computed,
        cb_h: Option<Lu>,
        bpad: Sides,
    ) -> Option<Lu> {
        if l == Len::Size(Sizing::Stretch) {
            return cb_h.map(|h| (h - margins(s, Lu(0)).v()).max(bpad.v()));
        }
        let v = len_lu(l, cb_h)?;
        Some(if s.box_sizing_border {
            v.max(bpad.v())
        } else {
            v + bpad.v()
        })
    }

    /// The border-box block size of a box `w` wide, from its content's
    /// (ComputeBlockSizeForFragment).
    pub fn block_size(&self, n: usize, space: &Space, w: Lu, content_h: Lu, bpad: Sides) -> Lu {
        if let Some(h) = space.fixed_h {
            return h;
        }
        let s = self.style(n);
        let content = content_h + bpad.v();
        let h = match self.resolve_height(s.height, s, space.cb_h, bpad) {
            Some(h) => h,
            None if matches!(s.height, Len::Size(k) if k != Sizing::Stretch) => content,
            None => match self.height_from_width(n, w, bpad) {
                // the content is the automatic minimum of a box that doesn't clip
                Some(h) if s.min_height == Len::Auto && !s.overflow_hidden => h.max(content),
                Some(h) => h,
                None => content,
            },
        };
        let limit = |l: Len| matches!(l, Len::Size(k) if k != Sizing::Stretch).then_some(content);
        let h = limit(s.max_height).map_or(h, |mx| h.min(mx));
        let h = self.clamp_height(n, h, space.cb_h, bpad);
        limit(s.min_height).map_or(h, |mn| h.max(mn))
    }

    pub fn clamp_height(&self, n: usize, h: Lu, cb_h: Option<Lu>, bpad: Sides) -> Lu {
        let s = self.style(n);
        let mut h = h;
        if let Some(mx) = self.resolve_height(s.max_height, s, cb_h, bpad) {
            h = h.min(mx);
        }
        if let Some(mn) = self.resolve_height(s.min_height, s, cb_h, bpad) {
            h = h.max(mn);
        }
        h.max(bpad.v())
    }

    /// The block size of a box `w` wide when it is definite before layout (for %
    /// children): its height, or its width through the aspect ratio.
    pub fn definite_height(&self, n: usize, space: &Space, w: Lu, bpad: Sides) -> Option<Lu> {
        self.definite_height_alone(n, space, bpad).or_else(|| {
            let auto = !matches!(self.style(n).height, Len::Size(_));
            let h = self
                .height_from_width(n, w, bpad)
                .filter(|_| auto && space.fixed_h.is_none())?;
            Some(self.clamp_height(n, h, space.cb_h, bpad))
        })
    }

    fn definite_height_alone(&self, n: usize, space: &Space, bpad: Sides) -> Option<Lu> {
        if let Some(h) = space.fixed_h {
            return space.fixed_h_definite.then_some(h);
        }
        if space.block_indefinite {
            return None;
        }
        let s = self.style(n);
        let h = self.resolve_height(s.height, s, space.cb_h, bpad)?;
        Some(self.clamp_height(n, h, space.cb_h, bpad))
    }

    /// Lays out any box: the formatting context its display asks for.
    pub fn layout(&mut self, n: usize, space: &Space) -> Laid {
        // only containers that lay their children out more than once (flex, grid, table
        // measuring) use the cache; block flow lays each child out once, and copying every
        // result would cost more than it saves
        let remeasured = self.tree.boxes[n].parent.is_some_and(|p| {
            let d = self.style(p).display;
            d.is_flex()
                || d.is_grid()
                || d.is_table()
                || matches!(d, Display::TableRow | Display::TableRowGroup(_))
        });
        let key = (n, space_key(space));
        // a box that starts a formatting context gets an exclusion space of its own: the
        // outer floats don't reach in and its floats don't leak out
        if self.own_bfc(n, space) {
            if remeasured && let Some(l) = self.results.get(&key) {
                return l.clone();
            }
            let saved = (std::mem::take(&mut self.excl), self.bfc_pos);
            self.bfc_pos = (Lu(0), Lu(0));
            let laid = self.layout_uncached(n, space);
            (self.excl, self.bfc_pos) = saved;
            if remeasured {
                self.results.insert(key, laid.clone());
            }
            return laid;
        }
        if !remeasured {
            return self.layout_uncached(n, space);
        }
        // a box in its parent's formatting context depends on the floats around it and
        // may add its own: only a result laid out with no floats on either side is reused
        // floats that end above the box can't reach it
        let clean = !self.excl.any_below(self.bfc_pos.1);
        if clean && let Some(l) = self.results.get(&key) {
            return l.clone();
        }
        let fkey = (n, key.1, self.excl.fingerprint(self.bfc_pos));
        if let Some((l, added, last_top)) = self.float_results.get(&fkey) {
            self.excl.replay(added, *last_top);
            return l.clone();
        }
        let snap = self.excl.snap();
        let laid = self.layout_uncached(n, space);
        if clean && !self.excl.added_since(snap) {
            self.results.insert(key, laid.clone());
        } else {
            let (added, last_top) = self.excl.since(snap);
            self.float_results
                .insert(fkey, (laid.clone(), added, last_top));
        }
        laid
    }

    fn layout_uncached(&mut self, n: usize, space: &Space) -> Laid {
        let node = &self.tree.boxes[n];
        if let Kind::Replaced(_) = node.kind {
            let f = self.layout_replaced(n, space);
            let m = margins(self.style(n), space.avail_w);
            return Laid {
                frag: f,
                top: Strut::of(m.top),
                bottom: Strut::of(m.bottom),
                through: false,
                lines: 0,
                clamped: false,
            };
        }
        if let Kind::Symbol(symbol) = node.kind {
            let (w, h) = marker::symbol_size(self, n, symbol);
            return Laid {
                frag: Frag::new(n, w, h),
                top: Strut::default(),
                bottom: Strut::default(),
                through: false,
                lines: 0,
                clamped: false,
            };
        }
        let d = node.style.display;
        let mut laid = if d.is_flex() {
            let f = flex::layout(self, n, space);
            let m = margins(self.style(n), space.avail_w);
            Laid {
                frag: f,
                top: Strut::of(m.top),
                bottom: Strut::of(m.bottom),
                through: false,
                lines: 0,
                clamped: false,
            }
        } else if d.is_grid() {
            let f = grid::layout(self, n, space);
            let m = margins(self.style(n), space.avail_w);
            Laid {
                frag: f,
                top: Strut::of(m.top),
                bottom: Strut::of(m.bottom),
                through: false,
                lines: 0,
                clamped: false,
            }
        } else if d.is_table() {
            let f = table::layout(self, n, space);
            let m = margins(self.style(n), space.avail_w);
            Laid {
                frag: f,
                top: Strut::of(m.top),
                bottom: Strut::of(m.bottom),
                through: false,
                lines: 0,
                clamped: false,
            }
        } else {
            block::layout(self, n, space)
        };
        // out-of-flow descendants whose containing block this is
        if self.style(n).position != Position::Static || n == self.tree.root {
            self.place_oof(n, &mut laid.frag);
        }
        laid
    }

    /// The replaced box's border-box size (ComputeReplacedSize, CSS 2.1 §10.3.2/§10.6.2).
    pub fn replaced_size(&mut self, n: usize, space: &Space) -> (Lu, Lu) {
        let s = self.style(n);
        let Kind::Replaced(intr) = &self.tree.boxes[n].kind else {
            unreachable!()
        };
        let bpad = bp(s, space.avail_w);
        let content = |v: Option<Lu>, b: Lu| {
            v.map(|v| {
                if s.box_sizing_border {
                    (v - b).clamp_negative_to_zero()
                } else {
                    v
                }
            })
        };
        let mut w = space
            .fixed_w
            .map(|v| v - bpad.h())
            .or(content(len_lu(s.width, Some(space.avail_w)), bpad.h()));
        let mut h = space
            .fixed_h
            .map(|v| v - bpad.v())
            .or(content(len_lu(s.height, space.cb_h), bpad.v()));
        // GetReplacedAspectRatio as LayoutUnits (LayoutRatioFromSizeF); sizes transfer
        // through it with MulDiv, truncating
        let own = s.aspect_ratio.map(|r| (r.w, r.h));
        let ratio = match s.aspect_ratio {
            // with `auto`, the natural ratio goes first
            Some(r) if r.auto => intr.ratio.or(own),
            _ => own.or(intr.ratio),
        }
        .map(|(rw, rh)| unit::layout_ratio_from_sizef(rw, rh))
        // a ratio too small for a LayoutUnit can't transfer a size
        .filter(|(rw, rh)| rw.0 > 0 && rh.0 > 0);
        // aspect-ratio is the border box's under box-sizing: border-box, unless it is auto
        let (eh, ev) = match s.aspect_ratio {
            Some(r) if !r.auto && s.box_sizing_border => (bpad.h(), bpad.v()),
            _ => (Lu(0), Lu(0)),
        };
        let block_from = |a: Lu, (rw, rh): (Lu, Lu)| ((a + eh).mul_div(rh, rw) - ev).max(Lu(0));
        let inline_from = |b: Lu, (rw, rh): (Lu, Lu)| ((b + ev).mul_div(rw, rh) - eh).max(Lu(0));
        // natural sizes: PhysicalSize::FromSizeFRound
        let iw = intr.w.map(Lu::from_f32_round);
        let ih = intr.h.map(Lu::from_f32_round);
        match (w, h) {
            (None, None) => match (iw, ih, ratio) {
                // ComputeNormalizedNaturalSize reflects a natural size through the ratio
                // (the block size always follows the inline size); the block size then
                // resolves first and the inline size transfers back from it
                (Some(a), _, Some(r)) => {
                    h = Some(block_from(a, r));
                    w = Some(inline_from(h.unwrap(), r));
                }
                (None, Some(b), Some(r)) => {
                    h = Some(block_from(inline_from(b, r), r));
                    w = Some(inline_from(h.unwrap(), r));
                }
                (None, None, Some(r)) => {
                    // no natural size: stretch to the available width
                    let a = (space.avail_w - margins(s, space.avail_w).h() - bpad.h())
                        .clamp_negative_to_zero();
                    w = Some(a);
                    h = Some(block_from(a, r));
                }
                _ => {
                    w = Some(iw.unwrap_or(Lu::from_int(300)));
                    h = Some(ih.unwrap_or(Lu::from_int(150)));
                }
            },
            (Some(a), None) => {
                h = Some(match ratio {
                    Some(r) => block_from(a, r),
                    None => ih.unwrap_or(Lu::from_int(150)),
                });
            }
            (None, Some(b)) => {
                w = Some(match ratio {
                    Some(r) => inline_from(b, r),
                    None => iw.unwrap_or(Lu::from_int(300)),
                });
            }
            _ => {}
        }
        let w = w.unwrap() + bpad.h();
        let h = h.unwrap() + bpad.v();
        let w = if space.fixed_w.is_some() {
            w
        } else {
            self.clamp_width(n, w, space.avail_w, bpad)
        };
        let h = if space.fixed_h.is_some() {
            h
        } else {
            self.clamp_height(n, h, space.cb_h, bpad)
        };
        (w, h)
    }

    fn layout_replaced(&mut self, n: usize, space: &Space) -> Frag {
        let (w, h) = self.replaced_size(n, space);
        Frag::new(n, w, h)
    }

    /// Min-content and max-content border-box inline sizes of a box's contents.
    pub fn min_max(&mut self, n: usize) -> (Lu, Lu) {
        if let Some(v) = self.minmax.get(&n) {
            return *v;
        }
        let node = &self.tree.boxes[n];
        let s = self.style(n);
        let bpad = bp(s, Lu(0));
        let v = match &node.kind {
            Kind::Replaced(_) => {
                let sp = Space {
                    shrink: true,
                    ..Space::block(Lu(0), None)
                };
                let (w, _) = self.replaced_size(n, &sp);
                (w, w)
            }
            Kind::Symbol(symbol) => {
                let (w, _) = marker::symbol_size(self, n, *symbol);
                (w, w)
            }
            _ => {
                let d = s.display;
                let control = control_width(self, n);
                let (a, b) = if let Some(w) = control {
                    (w, w)
                } else if d.is_flex() {
                    flex::min_max(self, n)
                } else if d.is_grid() {
                    grid::min_max(self, n)
                } else if d.is_table() {
                    table::min_max(self, n)
                } else if self.children_inline(n) {
                    inline::min_max(self, n)
                } else {
                    let mut mn = Lu(0);
                    let mut mx = Lu(0);
                    // floats in a row sit side by side; a block after them starts below
                    // (or, as a new formatting context, beside them)
                    let (mut fl, mut fr) = (Lu(0), Lu(0));
                    let kids: Vec<usize> = self.tree.boxes[n]
                        .children
                        .iter()
                        .copied()
                        .filter(|&c| !self.tree.boxes[c].is_oof())
                        .collect();
                    for c in kids {
                        let (cmn, cmx) = self.contribution(c, Lu(0));
                        mn = mn.max(cmn);
                        let cs = self.style(c);
                        if cs.clear != 0 {
                            mx = mx.max(fl + fr);
                            if cs.clear & 1 != 0 {
                                fl = Lu(0);
                            }
                            if cs.clear & 2 != 0 {
                                fr = Lu(0);
                            }
                        }
                        if cs.float == 1 {
                            fl += cmx;
                        } else if cs.float == 2 {
                            fr += cmx;
                        } else {
                            let fc = self.own_bfc(c, &Space::block(Lu(0), None));
                            mx = mx.max(if fc { cmx + fl + fr } else { cmx.max(fl + fr) });
                            fl = Lu(0);
                            fr = Lu(0);
                        }
                    }
                    (mn, mx.max(fl + fr))
                };
                (a + bpad.h(), b + bpad.h())
            }
        };
        self.minmax.insert(n, v);
        v
    }

    /// A child's min/max-content contribution: its size property or its content,
    /// clamped, plus its fixed margins (ComputeMinAndMaxContentContribution).
    pub fn contribution(&mut self, c: usize, cb_w: Lu) -> (Lu, Lu) {
        self.contribution_at(c, cb_w, None, None)
    }

    /// `contribution` in a containing block of known height `cb_h`, where the box may
    /// stretch to a border-box height: an aspect ratio turns either into a width.
    pub fn contribution_at(
        &mut self,
        c: usize,
        cb_w: Lu,
        cb_h: Option<Lu>,
        stretch_h: Option<Lu>,
    ) -> (Lu, Lu) {
        let s = self.style(c);
        let bpad = bp(s, Lu(0));
        let m = margins(s, Lu(0));
        let (mut mn, mut mx) = match (&self.tree.boxes[c].kind, len_lu(s.width, None)) {
            (Kind::Anon, _) => self.min_max(c),
            (_, Some(_)) => {
                let w = self.resolve_width(s.width, s, cb_w, bpad).unwrap();
                (w, w)
            }
            _ => match s.width {
                Len::Size(Sizing::MinContent) => (self.min_max(c).0, self.min_max(c).0),
                Len::Size(Sizing::MaxContent) => (self.min_max(c).1, self.min_max(c).1),
                Len::Size(_) => self.min_max(c),
                _ if cb_h.is_some() && matches!(self.tree.boxes[c].kind, Kind::Replaced(_)) => {
                    let sp = Space {
                        shrink: true,
                        fixed_h: stretch_h,
                        ..Space::block(Lu(0), cb_h)
                    };
                    let (w, _) = self.replaced_size(c, &sp);
                    (w, w)
                }
                _ => {
                    let h = stretch_h
                        .or(self.resolve_height(s.height, s, cb_h, bpad))
                        .map(|h| self.clamp_height(c, h, cb_h, bpad));
                    match self.width_from_ratio(c, h, bpad) {
                        Some(w) => (w, w),
                        None => {
                            let (mn, mx) = self.min_max(c);
                            (
                                self.clamp_transferred(c, mn, cb_h, bpad),
                                self.clamp_transferred(c, mx, cb_h, bpad),
                            )
                        }
                    }
                }
            },
        };
        if !matches!(self.tree.boxes[c].kind, Kind::Anon) {
            mn = self.clamp_contribution(c, mn, bpad);
            mx = self.clamp_contribution(c, mx, bpad);
        }
        // a replaced element sized by a percentage is compressible: it adds nothing to
        // the min-content size but its borders and padding (LayoutReplaced, CSS Sizing 5.2.2)
        if matches!(self.tree.boxes[c].kind, Kind::Replaced(_))
            && (matches!(s.width, Len::Pct(_)) || matches!(s.max_width, Len::Pct(_)))
        {
            mn = bpad.h();
        }
        (mn + m.h(), mx + m.h())
    }

    fn clamp_contribution(&mut self, c: usize, v: Lu, bpad: Sides) -> Lu {
        let s = self.style(c);
        let replaced = matches!(self.tree.boxes[c].kind, Kind::Replaced(_));
        let mut limit = |l: Len| match l {
            Len::Size(Sizing::MinContent) if !replaced => Some(self.min_max(c).0),
            Len::Size(Sizing::MaxContent) if !replaced => Some(self.min_max(c).1),
            l => len_lu(l, None).map(|x| {
                if s.box_sizing_border {
                    x.max(bpad.h())
                } else {
                    x + bpad.h()
                }
            }),
        };
        let mut v = v;
        if let Some(mx) = limit(s.max_width) {
            v = v.min(mx);
        }
        if let Some(mn) = limit(s.min_width) {
            v = v.max(mn);
        }
        v.max(bpad.h())
    }

    /// Relative offset (position: relative) against the containing block.
    pub fn relative_offset(&self, n: usize, cb_w: Lu, cb_h: Option<Lu>) -> (Lu, Lu) {
        // a block that split relatively positioned inline boxes moves with them
        let (mut ix, mut iy) = (Lu(0), Lu(0));
        for &i in self
            .tree
            .relpos_inlines
            .get(&n)
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            let (x, y) = self.own_relative_offset(i, cb_w, cb_h);
            ix += x;
            iy += y;
        }
        let (x, y) = self.own_relative_offset(n, cb_w, cb_h);
        (x + ix, y + iy)
    }

    fn own_relative_offset(&self, n: usize, cb_w: Lu, cb_h: Option<Lu>) -> (Lu, Lu) {
        let s = self.style(n);
        if s.position != Position::Relative {
            return (Lu(0), Lu(0));
        }
        let [t, r, b, l] = s.inset;
        let dx = match (len_lu(l, Some(cb_w)), len_lu(r, Some(cb_w))) {
            (Some(l), _) => l,
            (None, Some(r)) => -r,
            _ => Lu(0),
        };
        let dy = match (len_lu(t, cb_h), len_lu(b, cb_h)) {
            (Some(t), _) => t,
            (None, Some(b)) => -b,
            _ => Lu(0),
        };
        (dx, dy)
    }

    /// How far justify-self (`inline`) or align-self moves an out-of-flow grid child of
    /// margin box size `size` from the start of its static position rectangle.
    fn static_align(&self, c: usize, inline: bool, size: Lu) -> Lu {
        let Some(&(w, h)) = self.oof_static.get(&c) else {
            return Lu(0);
        };
        let s = self.style(c);
        let parent = self.tree.boxes[c].parent.map(|p| self.style(p));
        let own = if inline {
            s.justify_self.as_deref()
        } else {
            s.align_self.as_deref()
        };
        let inherited = parent.and_then(|p| {
            if inline {
                p.justify_items.as_deref()
            } else {
                p.align_items.as_deref()
            }
        });
        let v = own
            .filter(|v| *v != "auto")
            .or(inherited)
            .unwrap_or("normal")
            .trim();
        let v = v.strip_prefix("legacy ").unwrap_or(v);
        let safe = v.starts_with("safe ");
        let free = if inline { w } else { h } - size;
        let off = match flex::parse_align(v) {
            flex::Align::Center => free / 2,
            flex::Align::End | flex::Align::LastBaseline if v != "normal" && v != "stretch" => free,
            _ => Lu(0),
        };
        if safe && free < Lu(0) { Lu(0) } else { off }
    }

    /// Lays out the out-of-flow boxes that reached their containing block `n`
    /// (OutOfFlowLayoutPart; absolute_utils.cc ComputeOutOfFlow{Inline,Block}Dimensions).
    fn place_oof(&mut self, n: usize, frag: &mut Frag) {
        let is_root = n == self.tree.root;
        let ns = self.style(n);
        // fixed boxes belong to the viewport unless a transform or filter contains them
        let holds_fixed = is_root || ns.transform.is_some() || ns.filter.is_some();
        let mut kept = Vec::new();
        let mut pending = std::mem::take(&mut frag.oof);
        while !pending.is_empty() {
            for (c, sx, sy) in pending {
                if !holds_fixed && self.style(c).position == Position::Fixed {
                    kept.push((c, sx, sy));
                } else {
                    self.place_one_oof(n, frag, c, sx, sy);
                }
            }
            // the root also places the fixed boxes its absolute children passed up
            pending = if is_root {
                std::mem::take(&mut frag.oof)
            } else {
                Vec::new()
            };
        }
        frag.oof.extend(kept);
    }

    fn place_one_oof(&mut self, n: usize, frag: &mut Frag, c: usize, sx: Lu, sy: Lu) {
        let b = borders(self.style(n));
        // the padding box
        let (cb_x, cb_y) = (b.left, b.top);
        let root_icb = n == self.tree.root
            && (self.style(n).position == Position::Static
                || self.style(c).position == Position::Fixed);
        let (pad_w, pad_h) = if root_icb {
            (self.viewport.0, self.viewport.1)
        } else {
            (frag.w - b.h(), frag.h - b.v())
        };
        {
            let s = self.style(c);
            // a grid container's child: its grid area is the containing block
            let (ax, ay, cb_w, cb_h) = match self.oof_area.get(&c) {
                Some(&r) if !root_icb && self.tree.boxes[c].parent == Some(n) => r,
                _ => (Lu(0), Lu(0), pad_w, pad_h),
            };
            // static position relative to the containing block's padding box
            let (sx, sy) = if root_icb {
                (sx, sy)
            } else {
                (sx - cb_x - ax, sy - cb_y - ay)
            };
            let m = margins(s, cb_w);
            let bpad = bp(s, cb_w);
            let [it, ir, ib, il] = s.inset;
            let left = len_lu(il, Some(cb_w));
            let right = len_lu(ir, Some(cb_w));
            let top = len_lu(it, Some(cb_h));
            let bottom = len_lu(ib, Some(cb_h));
            let is_replaced = matches!(self.tree.boxes[c].kind, Kind::Replaced(_));
            let (ex, ey) = self.static_edges.get(&c).copied().unwrap_or((0, 0));
            // inline axis
            let w_spec = self.resolve_width(s.width, s, cb_w, bpad);
            let avail = cb_w - left.unwrap_or(Lu(0)) - right.unwrap_or(Lu(0)) - m.h();
            let has_ratio = self.has_ratio(c);
            // the height the insets stretch it to; with an aspect ratio only one axis
            // stretches, the inline one first
            let stretch_h = match (top, bottom) {
                (Some(t), Some(b))
                    if !is_replaced
                        && s.height == Len::Auto
                        && !(has_ratio
                            && (s.width != Len::Auto || left.is_some() && right.is_some())) =>
                {
                    Some(self.clamp_height(c, cb_h - t - b - m.v(), Some(cb_h), bpad))
                }
                _ => None,
            };
            let h_spec = self
                .resolve_height(s.height, s, Some(cb_h), bpad)
                .map(|h| self.clamp_height(c, h, Some(cb_h), bpad))
                .or(stretch_h);
            // a replaced box takes both dimensions from ComputeReplacedSize at once (the
            // block size isn't transferred again from the rounded inline size)
            let replaced = is_replaced.then(|| {
                let sp = Space {
                    shrink: true,
                    ..Space::block(cb_w, Some(cb_h))
                };
                self.replaced_size(c, &sp)
            });
            let w = if let Some((w, _)) = replaced {
                w
            } else {
                match w_spec {
                    Some(w) => self.clamp_width(c, w, cb_w, bpad),
                    None => {
                        // a table fits its content even between two insets
                        let table = s.display.is_table();
                        let from_ratio = match s.width {
                            Len::Auto => self.width_from_ratio(c, h_spec, bpad),
                            _ => None,
                        };
                        let target = if let Some(w) = from_ratio {
                            w
                        } else if left.is_some()
                            && right.is_some()
                            && !table
                            && s.width == Len::Auto
                        {
                            self.clamp_transferred(c, avail, Some(cb_h), bpad)
                        } else {
                            let a = if left.is_none() && right.is_none() {
                                // the room on the static position's side(s)
                                let room = match ex {
                                    0 => cb_w - sx,
                                    1 => (cb_w - sx).min(sx) * 2,
                                    _ => sx,
                                };
                                room - m.h()
                            } else {
                                avail
                            };
                            match s.width {
                                Len::Size(k) => self.keyword_width(c, k, a, bpad),
                                _ => {
                                    let w = self.keyword_width(c, Sizing::FitContent, a, bpad);
                                    self.clamp_transferred(c, w, Some(cb_h), bpad)
                                }
                            }
                        };
                        self.clamp_width(c, target, cb_w, bpad)
                    }
                }
            };
            let auto_l = s.margin[3] == Len::Auto;
            let auto_r = s.margin[1] == Len::Auto;
            let mut ml = m.left;
            let x = match (left, right) {
                (Some(l), Some(r)) => {
                    let free = cb_w - l - r - w - m.h();
                    if auto_l && auto_r {
                        ml = (free / 2).max(Lu(0));
                    } else if auto_l {
                        ml = free;
                    }
                    l + ml
                }
                (Some(l), None) => l + ml,
                (None, Some(r)) => cb_w - r - m.right - w,
                (None, None) if self.oof_rtl.contains(&c) => sx - m.right - w,
                (None, None) => {
                    sx + ml - (w + m.h()) * ex as i32 / 2 + self.static_align(c, true, w + m.h())
                }
            };
            // block axis: lay out at the resolved width, then place
            let fixed_h = h_spec.filter(|_| !is_replaced).or(replaced.map(|(_, h)| h));
            let space = Space {
                avail_w: cb_w,
                cb_h: Some(cb_h),
                fixed_w: Some(w),
                fixed_h,
                shrink: false,
                new_fc: true,
                fixed_h_definite: true,
                block_indefinite: false,
                clamp: None,
            };
            let laid = self.layout(c, &space);
            let f = laid.frag;
            let h = f.h;
            let y = match (top, bottom) {
                (Some(t), _) => {
                    let mut mt = m.top;
                    if let Some(bm) = bottom
                        && s.margin[0] == Len::Auto
                    {
                        let free = cb_h - t - bm - h - m.v();
                        mt = if s.margin[2] == Len::Auto {
                            (free / 2).max(Lu(0))
                        } else {
                            free
                        };
                    }
                    t + mt
                }
                (None, Some(bm)) => cb_h - bm - m.bottom - h,
                (None, None) => {
                    sy + m.top - (h + m.v()) * ey as i32 / 2
                        + self.static_align(c, false, h + m.v())
                }
            };
            let (ox, oy) = if root_icb {
                (Lu(0), Lu(0))
            } else {
                (cb_x + ax, cb_y + ay)
            };
            frag.place(ox + x, oy + y, f);
        }
    }
}

/// Lays out a document and returns its fragment tree's geometry.
/// The width of the classic scrollbar Chrome reserves on Linux.
const SCROLLBAR: i32 = 15;

pub fn layout_document(tree: &Tree, fonts: &mut FontDb, vw: i32, vh: i32) -> (Frag, Geometry) {
    layout_document_ex(tree, fonts, vw, vh, false)
}

/// `layout_document` with the viewport's scrollbar: when the document is taller than the
/// viewport and neither the root nor the body clips it (and the page doesn't hide the
/// scrollbar), it is laid out again 15px narrower, as Chrome reserves the scrollbar's
/// room even when screenshots hide it.
pub fn layout_document_ex(
    tree: &Tree,
    fonts: &mut FontDb,
    vw: i32,
    vh: i32,
    scrollbar: bool,
) -> (Frag, Geometry) {
    fonts.set_locale(&tree.lang);
    if tree.boxes[tree.root].style.display == Display::None {
        // a hidden root element renders nothing: the canvas stays empty
        let root_frag = Frag::new(usize::MAX, Lu::from_int(vw), Lu::from_int(vh));
        let geo = geometry(tree, &root_frag);
        return (root_frag, geo);
    }
    let (laid, lw) = {
        let mut ctx = Ctx::new(tree, fonts, vw, vh);
        let root = tree.root;
        let space = Space {
            new_fc: true,
            ..Space::block(ctx.viewport.0, Some(ctx.viewport.1))
        };
        let laid = ctx.layout(root, &space);
        let m = margins(ctx.style(root), ctx.viewport.0);
        let clipped = ctx.style(root).overflow_y_clips
            || tree.viewport_clips
            || tree.boxes[root]
                .children
                .iter()
                .any(|&c| ctx.style(c).overflow_y_clips && ctx.style(c).display != Display::None);
        let overflows = m.top + laid.frag.h + m.bottom > Lu::from_int(vh);
        if scrollbar && overflows && !clipped && vw > SCROLLBAR {
            (None, vw - SCROLLBAR)
        } else {
            (Some(laid), vw)
        }
    };
    let mut ctx = Ctx::new(tree, fonts, lw, vh);
    let root = tree.root;
    let s = ctx.style(root);
    let laid = match laid {
        Some(l) => l,
        None => {
            let space = Space {
                new_fc: true,
                ..Space::block(ctx.viewport.0, Some(ctx.viewport.1))
            };
            ctx.layout(root, &space)
        }
    };
    let m = margins(s, ctx.viewport.0);
    let mut root_frag = Frag::new(usize::MAX, Lu::from_int(vw), ctx.viewport.1);
    root_frag.kids.push(Placed {
        x: m.left,
        y: m.top,
        frag: laid.frag,
    });
    let viewport = [Lu(0), Lu(0), Lu::from_int(lw), ctx.viewport.1];
    if tree
        .boxes
        .iter()
        .any(|b| b.style.position == Position::Sticky)
    {
        stick(tree, &mut root_frag, Lu(0), Lu(0), viewport, viewport);
    }
    let geo = geometry(tree, &root_frag);
    (root_frag, geo)
}

/// Shifts the `position: sticky` boxes under `f` (at `x`, `y` on the page) as the page
/// shows them unscrolled (StickyPositionScrollingConstraints): each moves by the least
/// that keeps its insets inside `port`, the padding box of its nearest scroll container
/// (or the viewport), without leaving its containing block, the parent's content box.
fn stick(tree: &Tree, f: &mut Frag, x: Lu, y: Lu, port: [Lu; 4], cb: [Lu; 4]) {
    let own = (f.node != usize::MAX && f.kind == FragKind::Box).then(|| &tree.boxes[f.node].style);
    // the content box of a box, the containing block of its in-flow children (a line
    // passes its block's on)
    let cb = match own {
        Some(s) => {
            let b = bp(s, cb[2] - cb[0]);
            [x + b.left, y + b.top, x + f.w - b.right, y + f.h - b.bottom]
        }
        None if f.node == usize::MAX => [x, y, x + f.w, y + f.h],
        None => cb,
    };
    // a scroll container is the scrollport of what it holds
    let port = match own {
        Some(s) if s.overflow_y_clips || s.overflow_hidden => {
            let b = borders(s);
            [x + b.left, y + b.top, x + f.w - b.right, y + f.h - b.bottom]
        }
        _ => port,
    };
    for k in f.kids.iter_mut() {
        if k.frag.kind == FragKind::Box && k.frag.node != usize::MAX {
            let s = &tree.boxes[k.frag.node].style;
            if s.position == Position::Sticky {
                let m = margins(s, cb[2] - cb[0]);
                let pw = port[2] - port[0];
                let ph = port[3] - port[1];
                let [t, r, b, l] = s.inset;
                let (kx, ky) = (x + k.x, y + k.y);
                let axis = |pos: Lu,
                            size: Lu,
                            lo: Option<Lu>,
                            hi: Option<Lu>,
                            p0: Lu,
                            p1: Lu,
                            c0: Lu,
                            c1: Lu,
                            m0: Lu,
                            m1: Lu|
                 -> Lu {
                    let mut d = Lu(0);
                    if let Some(hi) = hi
                        && pos + size > p1 - hi
                    {
                        // stays at or below its containing block's start
                        d = ((p1 - hi) - (pos + size)).max((c0 + m0 - pos).min(Lu(0)));
                    }
                    if let Some(lo) = lo
                        && pos + d < p0 + lo
                    {
                        // stays at or above its containing block's end
                        d = ((p0 + lo) - pos).min((c1 - m1 - size - pos).max(Lu(0)));
                    }
                    d
                };
                let dy = axis(
                    ky,
                    k.frag.h,
                    len_lu(t, Some(ph)),
                    len_lu(b, Some(ph)),
                    port[1],
                    port[3],
                    cb[1],
                    cb[3],
                    m.top,
                    m.bottom,
                );
                let dx = axis(
                    kx,
                    k.frag.w,
                    len_lu(l, Some(pw)),
                    len_lu(r, Some(pw)),
                    port[0],
                    port[2],
                    cb[0],
                    cb[2],
                    m.left,
                    m.right,
                );
                k.x += dx;
                k.y += dy;
            }
        }
        let (kx, ky) = (x + k.x, y + k.y);
        stick(tree, &mut k.frag, kx, ky, port, cb);
    }
}

/// Translations from `transform: translate…()` (the only transforms the dialect uses).
fn translation(s: &Computed, w: Lu, h: Lu) -> (f64, f64) {
    let Some(t) = s.transform.as_deref() else {
        return (0., 0.);
    };
    let mut dx = 0.;
    let mut dy = 0.;
    let val = |v: &str, basis: Lu| -> f64 {
        let v = v.trim();
        if let Some(p) = v.strip_suffix('%') {
            p.parse::<f64>().unwrap_or(0.) * basis.to_f64() / 100.
        } else {
            crate::value::parse_px(v, s.font_size).unwrap_or(0.) as f64
        }
    };
    let mut rest = t;
    while let Some(i) = rest.find('(') {
        let name = rest[..i].trim();
        let Some(j) = rest[i..].find(')') else { break };
        let args: Vec<&str> = rest[i + 1..i + j].split(',').collect();
        match name {
            "translate" => {
                dx += val(args[0], w);
                if let Some(a) = args.get(1) {
                    dy += val(a, h);
                }
            }
            "translateX" => dx += val(args[0], w),
            "translateY" => dy += val(args[0], h),
            _ => {}
        }
        rest = &rest[i + j + 1..];
    }
    (dx, dy)
}

fn geometry(tree: &Tree, root: &Frag) -> Geometry {
    let mut els: Vec<(String, Option<[f64; 4]>)> = tree
        .elements
        .iter()
        .map(|(t, _)| (t.clone(), None))
        .collect();
    let mut dom_of: HashMap<usize, usize> = HashMap::new();
    for (i, (_, b)) in tree.elements.iter().enumerate() {
        if let Some(b) = b {
            dom_of.insert(*b, i);
        }
    }
    let mut texts: HashMap<usize, Vec<[f64; 4]>> = HashMap::new();
    fn walk(
        tree: &Tree,
        f: &Frag,
        x: f64,
        y: f64,
        dom_of: &HashMap<usize, usize>,
        els: &mut Vec<(String, Option<[f64; 4]>)>,
        texts: &mut HashMap<usize, Vec<[f64; 4]>>,
    ) {
        let (mut x, mut y) = (x, y);
        if f.node != usize::MAX && f.kind == FragKind::Box {
            let (dx, dy) = translation(&tree.boxes[f.node].style, f.w, f.h);
            x += dx;
            y += dy;
        }
        let r = [x, y, f.w.to_f64(), f.h.to_f64()];
        match f.kind {
            FragKind::Text => texts.entry(f.node).or_default().push(r),
            _ => {
                if let Some(&i) = dom_of.get(&f.node) {
                    els[i].1 = Some(match els[i].1 {
                        None => r,
                        // an inline box over several lines: the union
                        Some(o) => {
                            let x0 = o[0].min(r[0]);
                            let y0 = o[1].min(r[1]);
                            let x1 = (o[0] + o[2]).max(r[0] + r[2]);
                            let y1 = (o[1] + o[3]).max(r[1] + r[3]);
                            [x0, y0, x1 - x0, y1 - y0]
                        }
                    });
                }
            }
        }
        for k in &f.kids {
            walk(
                tree,
                &k.frag,
                x + k.x.to_f64(),
                y + k.y.to_f64(),
                dom_of,
                els,
                texts,
            );
        }
    }
    walk(tree, root, 0., 0., &dom_of, &mut els, &mut texts);
    let mut out_texts = Vec::new();
    for &tb in &tree.texts {
        if let (Some(rs), Some((p, k))) = (texts.get(&tb), tree.boxes[tb].text_slot) {
            let t = match &tree.boxes[tb].kind {
                Kind::Text(t) => t.chars().take(40).collect(),
                _ => String::new(),
            };
            out_texts.push((p, k, t, rs.clone()));
        }
    }
    Geometry {
        elements: els
            .into_iter()
            .map(|(t, r)| (t, r.unwrap_or([0.; 4])))
            .collect(),
        texts: out_texts,
    }
}

/// A form control's default content width when its width is auto (Blink's
/// LayoutTextControlSingleLine / MultiLine and LayoutMenuList): a text field fits `size`
/// average characters plus the widest glyph's overhang, a textarea `cols` characters and
/// its scrollbar, a select its widest option and its arrow.
fn control_width(ctx: &mut Ctx, n: usize) -> Option<Lu> {
    let s = ctx.style(n);
    if !matches!(s.control, 1 | 5 | 6) {
        return None;
    }
    let spec = font_spec(s);
    match s.control {
        1 => {
            let (avg, max) = ctx.fonts.char_widths(&spec);
            let a = avg.round();
            Some(Lu::from_int(
                (s.control_size as f32 * a + max - a).round() as i32
            ))
        }
        6 => {
            let (avg, _) = ctx.fonts.char_widths(&spec);
            Some(Lu::from_int(
                (s.control_size as f32 * avg.ceil()) as i32 + 15,
            ))
        }
        _ => {
            // measured word by word, with no kerning against the spaces
            let text = s.select_widest.clone().unwrap_or_default();
            let mut w = 0.;
            for word in text.split_inclusive(' ') {
                for part in [
                    word.trim_end_matches(' '),
                    &word[word.trim_end_matches(' ').len()..],
                ] {
                    let g = ctx.fonts.shape(part, &spec);
                    w += fonts::FontDb::width_of(&g, 0..usize::MAX);
                }
            }
            let around = if s.appearance_none {
                0
            } else {
                tree::MENU_START + tree::MENU_END
            };
            Some(Lu::from_int(w.ceil() as i32 + around))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::inline::tests::rect;
    use super::*;

    struct NoResources;
    impl crate::Resources for NoResources {
        fn fetch(&self, _: &str) -> Option<Vec<u8>> {
            None
        }
    }

    /// Lays out `html` in a `w`×`h` viewport and returns each element's (tag, rect).
    pub(super) fn geometry_of(html: &str, w: i32, h: i32) -> Vec<(String, [f64; 4])> {
        let doc = scraper::Html::parse_document(html);
        let css: Vec<String> = doc
            .select(&scraper::Selector::parse("style").unwrap())
            .map(|s| s.text().collect())
            .collect();
        let mut sheet = crate::style::Stylesheet::parse(&css);
        sheet.viewport = (w as f32, h as f32);
        let tree = tree::Builder::build(&doc, &sheet, &NoResources);
        let fonts_dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/fonts"));
        let mut fonts = FontDb::new(fonts_dir);
        layout_document(&tree, &mut fonts, w, h).1.elements
    }

    /// The rect of the `nth` element with tag `tag`.
    pub(super) fn nth_rect(geo: &[(String, [f64; 4])], tag: &str, nth: usize) -> [f64; 4] {
        geo.iter()
            .filter(|(t, _)| t == tag)
            .nth(nth)
            .map(|(_, r)| *r)
            .unwrap_or_else(|| panic!("no <{tag}> #{nth}"))
    }

    #[test]
    fn a_marker_sits_beside_its_item_without_taking_room() {
        let ul = |li: &str| {
            let html = format!(
                "<style>body{{margin:0}}ul{{margin:0;font:16px/20px sans-serif}}</style><ul>{li}</ul>"
            );
            let geo = geometry_of(&html, 400, 300);
            (nth_rect(&geo, "li", 0), nth_rect(&geo, "ul", 0))
        };
        assert_eq!(ul("<li>a").0, [40., 0., 360., 20.]);
        // an item with nothing in it is as tall as its marker
        assert_eq!(ul("<li>").0[3], 20.);
        assert_eq!(ul("<li style='list-style:none'>").0[3], 0.);
        // a marker taller than the first line pushes the item's content down
        let tall = "<style>li::marker{font-size:40px;line-height:60px}</style><li>a";
        assert!(ul(tall).0[3] > 30., "{:?}", ul(tall));
        // and it adds nothing to the width the item asks for
        let html = "<ol style='float:left;padding:0;font:16px sans-serif'><li><div style='width:50px'>a</div></ol>";
        assert_eq!(nth_rect(&geometry_of(html, 400, 300), "ol", 0)[2], 50.);
    }

    #[test]
    fn a_select_fits_its_widest_option_and_its_arrow() {
        let width = |css: &str| {
            let html = format!(
                "<select style='font:16px sans-serif;{css}'><option>ab<option>abcdef</select><span style='font:16px sans-serif'>abcdef</span>"
            );
            let geo = geometry_of(&html, 400, 300);
            (nth_rect(&geo, "select", 0)[2], nth_rect(&geo, "span", 0)[2])
        };
        let (select, text) = width("");
        assert_eq!(select, text.ceil() + 2. + 4. + 16.);
        let (plain, text) = width("appearance:none;padding:0 5px");
        assert_eq!(plain, text.ceil() + 2. + 10.);
    }

    #[test]
    fn degenerate_aspect_ratio_is_ignored() {
        for ratio in ["0", "0 / 1", "-2"] {
            let geo = geometry_of(
                &format!(r#"<img style="aspect-ratio:{ratio};width:100px">"#),
                400,
                300,
            );
            // no natural size: the default object height
            assert_eq!(nth_rect(&geo, "img", 0)[2], 100., "aspect-ratio:{ratio}");
        }
    }

    #[test]
    fn hidden_root_lays_out_nothing() {
        let geo = geometry_of(
            "<style>html{display:none}</style><body><div style=height:50px>x</div>",
            400,
            300,
        );
        assert!(geo.iter().all(|(_, r)| *r == [0.; 4]));
    }

    #[test]
    fn fixed_box_skips_positioned_ancestors() {
        let geo = geometry_of(
            r#"<body style="margin:0"><div style="position:relative;margin:40px;height:100px">
            <section style="position:absolute;top:10px;left:10px;width:50px;height:50px">
            <p style="position:fixed;bottom:0;right:0;width:20px;height:20px;margin:0"></p>
            </section><span style="position:fixed;top:5px;left:5px;width:10px;height:10px;display:block"></span>
            </div>"#,
            400,
            300,
        );
        assert_eq!(nth_rect(&geo, "p", 0), [380., 280., 20., 20.]);
        assert_eq!(nth_rect(&geo, "span", 0), [5., 5., 10., 10.]);
    }

    #[test]
    fn absolute_flex_child_follows_container_alignment() {
        let geo = geometry_of(
            r#"<body style="margin:0"><div style="display:flex;position:relative;width:200px;
            height:100px;justify-content:center;align-items:flex-end">
            <p style="position:absolute;width:40px;height:20px;margin:0"></p></div>"#,
            400,
            300,
        );
        assert_eq!(nth_rect(&geo, "p", 0), [80., 80., 40., 20.]);
    }

    #[test]
    fn the_body_gives_its_overflow_to_the_viewport() {
        // the body clips nothing and its margins collapse with its child's
        let p =
            "<style>body{overflow:hidden;margin:8px}p{margin:16px 0}</style><body><p id=p>x</p>";
        assert_eq!(rect(p, "p")[1], 16.);
        // unless the root has an overflow of its own, or containment stops it
        let p = "<style>html{overflow:hidden}body{overflow:hidden;margin:8px}p{margin:16px 0}</style><body><p id=p>x</p>";
        assert_eq!(rect(p, "p")[1], 24.);
        let p = "<style>body{overflow:hidden;contain:style;margin:8px}p{margin:16px 0}</style><body><p id=p>x</p>";
        assert_eq!(rect(p, "p")[1], 24.);
    }

    #[test]
    fn an_absolute_table_fits_its_content_between_two_insets() {
        let p = "<style>body{margin:0}td{padding:0}</style><div style='position:relative;width:500px'><table id=t style='position:absolute;left:0;right:0;border-spacing:0'><tr><td><div style='width:100px'></div></td></tr></table></div>";
        assert_eq!(rect(p, "t")[2], 100.);
    }

    #[test]
    fn right_to_left_lines_and_blocks_start_on_the_right() {
        // the line starts on the right: the first piece is the rightmost
        let p = "<style>body{margin:0;width:400px}span{display:inline-block;width:50px;height:10px}</style><div dir=rtl><span id=a></span><span id=b></span></div>";
        let (a, b) = (rect(p, "a")[0], rect(p, "b")[0]);
        assert!(a > b && a >= 340.);
        // a narrow block sits against the right edge
        let p = "<style>body{margin:0;width:400px}</style><div dir=rtl><div id=c style='width:100px;height:10px'></div></div>";
        assert_eq!(rect(p, "c")[0], 300.);
        // an absolutely positioned box's static position is the right edge
        let p = "<style>body{margin:0;width:400px}</style><div dir=rtl style='position:relative'><div id=d style='position:absolute;width:20px;height:10px'></div></div>";
        assert_eq!(rect(p, "d")[0], 380.);
    }

    #[test]
    fn sticky_boxes_stay_in_their_scrollport_and_containing_block() {
        let page = |css: &str| {
            format!(
                "<style>body{{margin:0}}#s{{position:sticky;height:50px;{css}}}</style><div style='height:2000px'><div style='height:100px'></div><div id=s></div></div>"
            )
        };
        // in place: already inside the inset rectangle
        assert_eq!(rect(&page("top:0"), "s")[1], 100.);
        // relative would move it; sticky has nothing to do
        assert_eq!(rect(&page("top:20px"), "s")[1], 100.);
        // pushed down to the inset
        assert_eq!(rect(&page("top:300px"), "s")[1], 300.);
        // below the viewport's bottom inset: pulled up, but not above its containing block
        let far = "<style>body{margin:0}#s{position:sticky;bottom:0;height:50px}</style><div style='height:2000px'><div style='height:1000px'></div><div id=s></div></div>";
        assert_eq!(rect(far, "s")[1], 550.);
        let cb = "<style>body{margin:0}#s{position:sticky;bottom:0;height:50px}</style><div style='margin-top:700px;height:100px'><div id=s></div></div>";
        assert_eq!(rect(cb, "s")[1], 700.);
    }
}
