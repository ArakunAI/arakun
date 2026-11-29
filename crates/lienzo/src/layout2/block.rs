//! Block flow (block_layout_algorithm.cc): children stacked in the block direction,
//! margins collapsing between siblings, through empty blocks and with the parent's
//! when no border, padding or formatting-context boundary separates them.

use super::tree::Kind;
use super::{Ctx, Frag, Laid, Lu, Space, Strut, bp, inline, margins};
use crate::value::Len;

pub fn layout(ctx: &mut Ctx, n: usize, space: &Space) -> Laid {
    let s = ctx.style(n);
    let w = ctx.inline_size(n, space);
    let bpad = bp(s, space.avail_w);
    let content_w = (w - bpad.h()).clamp_negative_to_zero();
    let new_fc = ctx.is_new_fc(n, space);
    let own = margins(s, space.avail_w);
    let definite_h = ctx.definite_height(n, space, bpad);
    let child_cb_h = definite_h.map(|h| (h - bpad.v()).clamp_negative_to_zero());
    let height_auto = space.fixed_h.is_none() && s.height == Len::Auto;

    let mut frag = Frag::new(n, w, Lu(0));
    let collapse_top = !new_fc && bpad.top == Lu(0);
    let collapse_bottom = !new_fc && bpad.bottom == Lu(0) && height_auto;
    let mut top = Strut::of(own.top);
    let content_h;
    let mut bottom = Strut::of(own.bottom);
    let mut through = false;

    // the content box's top-left in the BFC (the parent's guess for this box's border
    // box, or the origin when the box starts its own BFC)
    let co = (ctx.bfc_pos.0 + bpad.left, ctx.bfc_pos.1 + bpad.top);
    let anon = matches!(ctx.tree.boxes[n].kind, Kind::Anon);
    if ctx.children_inline(n)
        || (anon
            && ctx.tree.boxes[n]
                .children
                .iter()
                .all(|&c| ctx.tree.boxes[c].is_oof()))
    {
        let r = inline::layout(ctx, n, content_w, child_cb_h, co);
        for p in r.kids {
            frag.place(p.x + bpad.left, p.y + bpad.top, p.frag);
        }
        for (o, x, y) in r.oof {
            frag.oof.push((o, x + bpad.left, y + bpad.top));
        }
        frag.first_baseline = r.first_baseline.map(|b| b + bpad.top);
        frag.last_baseline = r.last_baseline.map(|b| b + bpad.top);
        content_h = r.height;
        if r.height == Lu(0) && collapse_top && collapse_bottom && !r.has_lines {
            through = true;
        }
    } else {
        let mut y = Lu(0);
        let mut pending = Strut::default();
        let mut seen = false;
        let kids: Vec<usize> = ctx.tree.boxes[n].children.clone();
        for c in kids {
            let cnode = &ctx.tree.boxes[c];
            if cnode.is_oof() {
                // static position: where the next in-flow block's border box would start
                let off = if !seen && collapse_top {
                    Lu(0)
                } else {
                    pending.sum()
                };
                frag.oof.push((c, bpad.left, bpad.top + y + off));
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
                frag.first_baseline = Some(bpad.top + cy + b);
            }
            if let Some(b) = laid.frag.last_baseline {
                frag.last_baseline = Some(bpad.top + cy + b);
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
    // a formatting context root grows to contain its floats
    let mut content_h = content_h;
    if new_fc && let Some(b) = ctx.excl.max_bottom() {
        content_h = content_h.max(b - co.1);
    }
    // a textarea's auto height shows `rows` lines (LayoutTextControlMultiLine)
    if s.control == 6 && s.height == Len::Auto {
        let m = ctx.fonts.metrics(&super::font_spec(s));
        content_h = Lu::from_int(
            s.control_rows as i32 * inline::line_height(s, &m).to_f32().round() as i32,
        );
    }
    let h = ctx.block_size(n, space, content_h, bpad);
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
        let free = (h - bpad.v() - content_h).clamp_negative_to_zero();
        let shift = free / 2;
        if shift > Lu(0) {
            for k in &mut frag.kids {
                k.y += shift;
            }
            frag.first_baseline = frag.first_baseline.map(|b| b + shift);
            frag.last_baseline = frag.last_baseline.map(|b| b + shift);
        }
    }
    if (s.overflow_hidden || ctx.is_inline_block(n)) && s.control == 0 {
        // the last-line baseline of an inline-block, unless it clips (then the margin edge);
        // a form control keeps its text's baseline
        if s.overflow_hidden {
            frag.last_baseline = None;
        }
    }
    Laid {
        frag,
        top,
        bottom,
        through,
    }
}

impl Ctx<'_> {
    pub fn is_inline_block(&self, n: usize) -> bool {
        self.style(n).display == crate::style::Display::InlineBlock
    }
}
