//! Block flow (block_layout_algorithm.cc): children stacked in the block direction,
//! margins collapsing between siblings, through empty blocks and with the parent's
//! when no border, padding or formatting-context boundary separates them.

use super::tree::Kind;
use super::{Clamp, Ctx, Frag, Laid, Lu, Space, Strut, bp, inline, margins, marker};
use crate::value::{Len, Sizing};

pub fn layout(ctx: &mut Ctx, n: usize, space: &Space) -> Laid {
    let s = ctx.style(n);
    let w = ctx.inline_size(n, space);
    let bpad = bp(s, space.avail_w);
    let content_w = (w - bpad.h()).clamp_negative_to_zero();
    let new_fc = ctx.is_new_fc(n, space);
    let own = margins(s, space.avail_w);
    let definite_h = ctx.definite_height(n, space, w, bpad);
    let child_cb_h = definite_h.map(|h| (h - bpad.v()).clamp_negative_to_zero());
    // the margins of the last child collapse through the bottom only when the content
    // alone gives the height
    let height_auto = space.fixed_h.is_none() && content_sized(s.height) && !ctx.has_ratio(n);

    let mut frag = Frag::new(n, w, Lu(0));
    let collapse_top = !new_fc && bpad.top == Lu(0);
    let collapse_bottom = !new_fc && bpad.bottom == Lu(0) && height_auto;
    let mut top = Strut::of(own.top);
    // where the child with the first line starts, and the line's baseline from there
    let mut first_line = None;
    let content_h;
    let mut bottom = Strut::of(own.bottom);
    let mut through = false;
    let co = (ctx.bfc_pos.0 + bpad.left, ctx.bfc_pos.1 + bpad.top);
    // line-clamp (css-overflow-4 continue: collapse): this box clamps its lines, or it is
    // inside a container that does. A textarea and a fieldset clamp nothing: their content
    // is in an inner box of its own
    let fieldset = ctx.tree.boxes[n]
        .dom
        .is_some_and(|d| ctx.tree.elements[d].0 == "fieldset");
    let own_clamp = if s.control == 6 || fieldset {
        None
    } else {
        own_clamp(ctx, n, space, bpad, co.1)
    };
    let clamp = own_clamp.or(space.clamp);
    let mut lines = 0u32;
    let mut clamped = false;

    // (co: the content box's top-left in the BFC, the parent's guess for this box's
    // border box, or the origin when the box starts its own BFC)
    let anon = matches!(ctx.tree.boxes[n].kind, Kind::Anon);
    if ctx.children_inline(n)
        || (anon
            && ctx.tree.boxes[n]
                .children
                .iter()
                .all(|&c| ctx.tree.boxes[c].is_oof()))
    {
        let r = inline::layout(ctx, n, content_w, child_cb_h, co, clamp);
        lines = r.lines;
        clamped = r.clamped;
        for p in r.kids {
            frag.place(p.x + bpad.left, p.y + bpad.top, p.frag);
        }
        for (o, x, y) in r.oof {
            frag.oof.push((o, x + bpad.left, y + bpad.top));
        }
        ctx.place_inline_oof(n, &mut frag, (content_w, child_cb_h));
        first_line = r.first_baseline.map(|b| (bpad.top, b));
        frag.first_baseline = r.first_baseline.map(|b| b + bpad.top);
        frag.last_baseline = r.last_baseline.map(|b| b + bpad.top);
        frag.line_baseline = frag.last_baseline;
        content_h = r.height;
        if r.height == Lu(0) && collapse_top && collapse_bottom && !r.has_lines {
            through = true;
        }
    } else {
        let mut y = Lu(0);
        let mut pending = Strut::default();
        let mut seen = false;
        let kids: Vec<usize> = ctx.tree.boxes[n].children.clone();
        for (ki, &c) in kids.iter().enumerate() {
            let cnode = &ctx.tree.boxes[c];
            // past the clamp point nothing more is shown or takes room, but out-of-flow
            // boxes still are (at the clamp point's static position)
            if clamped || clamp.is_some_and(|c| lines >= c.lines) {
                if cnode.is_oof() {
                    frag.oof.push((c, bpad.left, bpad.top + y + pending.sum()));
                }
                continue;
            }
            if cnode.is_oof() {
                // static position: where the next in-flow block's border box would start
                let off = if !seen && collapse_top {
                    Lu(0)
                } else {
                    pending.sum()
                };
                // in a right-to-left block the static position is the content box's right
                // edge
                if ctx.style(n).rtl {
                    ctx.oof_rtl.insert(c);
                    frag.oof.push((c, w - bpad.right, bpad.top + y + off));
                } else {
                    frag.oof.push((c, bpad.left, bpad.top + y + off));
                }
                continue;
            }
            if cnode.is_float() {
                // a float starts below the margins collapsed so far; at the start of a
                // box whose top margin is still open it moves with that box
                let oy = if !seen && collapse_top {
                    Lu(0)
                } else {
                    y + pending.sum()
                };
                let (f, fx, fy) =
                    ctx.float_box(c, content_w, child_cb_h, co.1 + oy, co.0, co.0 + content_w);
                frag.place(fx - co.0 + bpad.left, fy - co.1 + bpad.top, f);
                continue;
            }
            let cs = ctx.style(c);
            let mut child_space = Space::block(content_w, child_cb_h);
            let cm = margins(cs, content_w);
            let auto_l = cs.margin[3] == Len::Auto;
            let auto_r = cs.margin[1] == Len::Auto;
            // a container's text-align: -webkit-center / -webkit-right also moves block
            // children whose margins are not auto (the <center> element)
            let legacy = ctx.style(n).text_align.as_str();
            // in a right-to-left container an over-constrained box keeps its right margin
            // (and overflows to the left)
            let rtl = ctx.style(n).rtl;
            // horizontal position with auto margins (ResolveInlineAutoMargins) in an
            // inline range of the given size
            let left_margin = |cw: Lu, range: Lu| {
                let free = range - (cw + cm.h());
                if auto_l && auto_r {
                    (free / 2).clamp_negative_to_zero()
                } else if auto_l {
                    free.clamp_negative_to_zero()
                } else if !auto_r && legacy == "-webkit-center" {
                    cm.left + (free / 2).clamp_negative_to_zero()
                } else if !auto_r && legacy == "-webkit-right" {
                    cm.left + free.clamp_negative_to_zero()
                } else if !auto_r && rtl {
                    cm.left + free
                } else {
                    cm.left
                }
            };
            // the offset below the floats `clear` asks to clear, in content coordinates
            let clear_y = if cs.clear != 0 {
                ctx.excl.clearance(cs.clear).map(|b| b - co.1)
            } else {
                None
            };
            let child_fc = ctx.own_bfc(c, &child_space);
            // lines in the same block formatting context count toward the clamp
            let counts = !child_fc;
            if let Some(cl) = clamp.filter(|_| counts) {
                let more = cl.more || kids[ki + 1..].iter().any(|&k| has_content(ctx, k));
                child_space.clamp = Some(Clamp {
                    lines: cl.lines.saturating_sub(lines),
                    more,
                    ..cl
                });
            }
            // where the border box goes if its top margin collapses as usual
            let hyp_top = |top: Strut| {
                let mut m = pending;
                m.union(top);
                if !seen && collapse_top {
                    Lu(0)
                } else {
                    y + m.sum()
                }
            };
            let snap = ctx.excl.snap();
            let mut laid;
            let mut ml;
            let mut cy;
            let mut opp_x = Lu(0);
            if child_fc && ctx.excl.any_below(co.1 + hyp_top(Strut::of(cm.top))) {
                // a new formatting context doesn't overlap floats: it goes into the first
                // band beside them where it fits, narrowed to that band, else below them
                // (LayoutNewFormattingContext)
                cy = hyp_top(Strut::of(cm.top));
                if let Some(c) = clear_y {
                    cy = cy.max(c);
                }
                let width_auto = cs.width == Len::Auto && !cs.display.is_table();
                loop {
                    let (l, r, _) = ctx.excl.band(co.1 + cy, Lu(0), co.0, co.0 + content_w);
                    // the margins may overlap the floats, the border box may not
                    let bl = l.max(co.0 + if auto_l { Lu(0) } else { cm.left });
                    let br = r.min(co.0 + content_w - if auto_r { Lu(0) } else { cm.right });
                    child_space = Space::block(content_w, child_cb_h);
                    if width_auto && (l > co.0 || r < co.0 + content_w) {
                        let bpad_c = bp(cs, content_w);
                        child_space.fixed_w = Some(ctx.clamp_width(
                            c,
                            (br - bl).clamp_negative_to_zero(),
                            content_w,
                            bpad_c,
                        ));
                    }
                    ctx.bfc_pos = (Lu(0), Lu(0));
                    laid = ctx.layout(c, &child_space);
                    let (l2, r2, _) = ctx
                        .excl
                        .band(co.1 + cy, laid.frag.h, co.0, co.0 + content_w);
                    let fits = laid.frag.w <= r2.min(br) - l2.max(bl);
                    match ctx
                        .excl
                        .next_bottom(co.1 + cy, laid.frag.h, co.0, co.0 + content_w)
                    {
                        Some(b) if !fits => cy = b - co.1,
                        _ => {
                            // auto margins center or push it inside the band
                            let free = (br - bl - laid.frag.w).clamp_negative_to_zero();
                            ml = if auto_l && auto_r {
                                free / 2
                            } else if auto_l {
                                free
                            } else {
                                Lu(0)
                            };
                            opp_x = bl - co.0;
                            break;
                        }
                    }
                }
            } else {
                // guess the border box's place so floats inside land right; lay out again
                // if the guess was wrong and floats were involved
                let gw = ctx.inline_size(c, &child_space);
                let mut gx = left_margin(gw, content_w);
                let mut gy = hyp_top(Strut::of(cm.top));
                if let Some(c) = clear_y {
                    gy = gy.max(c);
                }
                let mut tries = 0;
                loop {
                    ctx.bfc_pos = (co.0 + gx, co.1 + gy);
                    laid = ctx.layout(c, &child_space);
                    ml = left_margin(laid.frag.w, content_w);
                    cy = hyp_top(laid.top);
                    if let Some(c) = clear_y {
                        cy = cy.max(c);
                    }
                    // only floats that reach the box (old ones or its own) care where it is
                    let involved = ctx.excl.any_below(co.1 + gy.min(cy));
                    tries += 1;
                    if (cy == gy && ml == gx) || !involved || child_fc || tries > 2 {
                        break;
                    }
                    ctx.excl.restore(snap);
                    gx = ml;
                    gy = cy;
                }
            }
            if counts && clamp.is_some() {
                lines += laid.lines;
                clamped |= laid.clamped;
            }
            let (rx, ry) = ctx.relative_offset(c, content_w, child_cb_h);
            // clearance or floats pushed it below where its margins would put it
            let cleared = cy > hyp_top(laid.top);
            if laid.through && !cleared {
                pending.union(laid.top);
                pending.union(laid.bottom);
                frag.place(bpad.left + opp_x + ml + rx, bpad.top + cy + ry, laid.frag);
                continue;
            }
            if cleared {
                // clearance separates the child's margins from the ones above
                if !seen && collapse_top {
                    top.union(pending);
                }
            } else {
                pending.union(laid.top);
                if !seen && collapse_top {
                    top.union(pending);
                }
            }
            if frag.first_baseline.is_none()
                && let Some(b) = laid.frag.first_baseline
            {
                first_line = Some((bpad.top + cy, b));
                frag.first_baseline = Some(bpad.top + cy + b);
            }
            if let Some(b) = laid.frag.last_baseline {
                frag.last_baseline = Some(bpad.top + cy + b);
            }
            let on_line = if ctx.style(c).scrolls() {
                Some(laid.frag.h + cm.bottom)
            } else {
                laid.frag.line_baseline
            };
            if let Some(b) = on_line {
                frag.line_baseline = Some(bpad.top + cy + b);
            }
            y = cy + laid.frag.h;
            frag.place(bpad.left + opp_x + ml + rx, bpad.top + cy + ry, laid.frag);
            pending = laid.bottom;
            if laid.through {
                pending.union(laid.top);
            }
            seen = true;
        }
        if !seen {
            if collapse_top {
                top.union(pending);
                pending = Strut::default();
                through = collapse_bottom;
            }
            content_h = y + pending.sum();
        } else if collapse_bottom {
            bottom.union(pending);
            content_h = y;
        } else {
            content_h = y + pending.sum();
        }
    }
    let mut content_h = content_h;
    if s.list_item {
        let content = (bpad.left, bpad.top, content_w);
        let (moved, alone) = marker::place(ctx, n, &mut frag, content, first_line);
        content_h = (content_h + moved).max(alone);
        through &= alone == Lu(0);
    }
    // a formatting context root grows to contain its floats
    if new_fc && let Some(b) = ctx.excl.max_bottom() {
        content_h = content_h.max(b - co.1);
    }
    // a textarea's auto height shows `rows` lines (LayoutTextControlMultiLine)
    if s.control == 6 && content_sized(s.height) {
        let m = ctx.fonts.metrics(&super::font_spec(s));
        content_h = inline::line_height(s, &m) * s.control_rows as i32;
    }
    // a themed <select> is as tall as its font (MenuListIntrinsicBlockSize)
    let inner_h = content_h;
    if s.control == 5 && !s.appearance_none && content_sized(s.height) {
        let m = ctx.fonts.metrics(&super::font_spec(s));
        content_h = m.ascent + m.descent + Lu::from_int(2);
    }
    if matches!(s.control, 3 | 4) && !s.appearance_none {
        content_h = super::CHECK_SIZE;
    }
    let h = ctx.block_size(n, space, w, content_h, bpad);
    if through && (h != Lu(0) || s.min_height != Len::Auto && h != Lu(0)) {
        through = false;
    }
    if through {
        top.union(bottom);
        bottom = Strut::default();
    }
    frag.h = h;
    frag.intrinsic_h = content_h + bpad.v();
    // text fields, buttons and selects center their content block vertically
    // (LayoutTextControlSingleLine's inner editor, the button's anonymous flex box)
    if matches!(s.control, 1 | 2 | 5) {
        let inner_h = if s.control == 5 { inner_h } else { content_h };
        let free = h - bpad.v() - inner_h;
        // only a text field's line may stick out at both ends
        let free = if s.control == 1 {
            free
        } else {
            free.clamp_negative_to_zero()
        };
        let shift = free / 2;
        if shift != Lu(0) {
            for k in &mut frag.kids {
                k.y += shift;
            }
            frag.first_baseline = frag.first_baseline.map(|b| b + shift);
            frag.last_baseline = frag.last_baseline.map(|b| b + shift);
            frag.line_baseline = frag.line_baseline.map(|b| b + shift);
        }
    }
    // the clamp ends inside a clamping box; its container's own clamp goes on
    let clamped = clamped && own_clamp.is_none();
    Laid {
        frag,
        top,
        bottom,
        through,
        lines,
        clamped,
    }
}

/// Whether a height is the content's: auto, or a keyword that means the same in the
/// block direction.
fn content_sized(h: Len) -> bool {
    matches!(h, Len::Auto | Len::Size(_)) && h != Len::Size(Sizing::Stretch)
}

/// The clamp box `n` starts: line-clamp's line count, or for line-clamp: auto the
/// bottom of its content box at its max-height (else its height), in BFC coordinates.
fn own_clamp(
    ctx: &Ctx,
    n: usize,
    space: &Space,
    bpad: super::Sides,
    content_top: Lu,
) -> Option<Clamp> {
    let s = ctx.style(n);
    if let Some(lines) = s.clamp_lines() {
        return Some(Clamp {
            lines,
            bottom: None,
            more: false,
        });
    }
    if !s.line_clamp_auto || s.multicol {
        return None;
    }
    let limit = [s.max_height, s.height]
        .into_iter()
        .find_map(|l| super::len_lu(l, space.cb_h))?;
    let content = if s.box_sizing_border {
        (limit - bpad.v()).clamp_negative_to_zero()
    } else {
        limit
    };
    Some(Clamp {
        lines: u32::MAX,
        bottom: Some(content_top + content),
        more: false,
    })
}

/// Whether box `c` (an in-flow sibling after the clamp point) has anything to show.
fn has_content(ctx: &Ctx, c: usize) -> bool {
    let b = &ctx.tree.boxes[c];
    if b.is_oof() {
        return false;
    }
    match &b.kind {
        Kind::Text(t) => !t.trim().is_empty(),
        // an anonymous block or an inline box (the part of a split inline after its
        // last block) with only white space in it shows nothing
        Kind::Anon => b.children.iter().any(|&k| has_content(ctx, k)),
        Kind::Element if b.style.display == crate::style::Display::Inline => {
            b.children.iter().any(|&k| has_content(ctx, k))
        }
        Kind::Element => !b.children.is_empty(),
        _ => true,
    }
}

impl Ctx<'_> {
    pub fn is_inline_block(&self, n: usize) -> bool {
        self.style(n).display == crate::style::Display::InlineBlock
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{geometry_of, nth_rect};

    fn size(html: &str, tag: &str) -> [f64; 2] {
        let html = format!("<body style='margin:0;width:600px'>{html}");
        let r = nth_rect(&geometry_of(&html, 800, 600), tag, 0);
        [r[2], r[3]]
    }

    #[test]
    fn a_block_control_shrinks_to_fit() {
        for (html, tag) in [
            ("<input>", "input"),
            ("<button>ok</button>", "button"),
            ("<select><option>ok</select>", "select"),
            ("<textarea></textarea>", "textarea"),
        ] {
            let inline = size(html, tag)[0];
            let block = html.replacen('>', " style='display:block'>", 1);
            assert!(inline < 300., "{tag}: {inline}");
            assert_eq!(size(&block, tag)[0], inline, "{tag}");
        }
    }

    #[test]
    fn a_textarea_is_as_tall_as_its_rows() {
        let height = |rows: &str, text: &str| {
            let html = format!(
                "<textarea {rows} style='line-height:20px;padding:0;border:0'>{text}</textarea>"
            );
            size(&html, "textarea")[1]
        };
        assert_eq!(height("", ""), 40.);
        assert_eq!(height("rows=5", ""), 100.);
        // what is typed does not change it
        assert_eq!(height("rows=1", "a\nb\nc"), 20.);
    }

    #[test]
    fn padding_does_not_grow_a_checkbox_or_a_radio() {
        for kind in ["checkbox", "radio"] {
            let html = format!("<input type={kind} style='padding:20px'>");
            assert_eq!(size(&html, "input"), [13., 13.], "{kind}");
        }
    }
}
