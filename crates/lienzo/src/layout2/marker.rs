//! List markers (list_marker.cc, unpositioned_list_marker.cc). A marker outside its item
//! is a box of its own beside the item's content, on the baseline of its first line; it
//! takes no width there, and an item with no line is still as tall as its marker.

use super::tree::Kind;
use super::{Ctx, Frag, Lu, Space, font_spec};
use crate::list::Symbol;

/// The room between a bullet and the item's content (kCMarkerPaddingPx).
const PADDING: i32 = 7;

/// A drawn marker's box: as wide as Blink's symbol, from the top of its shape down to the
/// baseline (ListMarker::WidthOfSymbol, RelativeSymbolMarkerRect).
pub fn symbol_size(ctx: &mut Ctx, n: usize, symbol: Symbol) -> (Lu, Lu) {
    let s = ctx.style(n);
    if matches!(symbol, Symbol::Open | Symbol::Closed) {
        let side = Lu::from_f32(s.font_size * 0.66);
        return (side, side);
    }
    let ascent = ascent(ctx, n);
    let bullet = (ascent * 2 / 3 + 1) / 2;
    let top = 3 * (ascent - ascent * 2 / 3) / 2;
    (Lu::from_int(bullet + 2), Lu::from_int(ascent - top))
}

fn ascent(ctx: &mut Ctx, n: usize) -> i32 {
    let spec = font_spec(ctx.style(n));
    ctx.fonts.metrics(&spec).ascent.to_f32().round() as i32
}

/// Puts item `n`'s outside marker in its fragment. `line`: where the child with the item's
/// first line starts, and that line's baseline from there. Returns how far the content
/// from that child on moved down (a marker taller than the line pushes it) and the height
/// the marker needs when there is no line.
pub fn place(
    ctx: &mut Ctx,
    n: usize,
    frag: &mut Frag,
    content: (Lu, Lu, Lu),
    line: Option<(Lu, Lu)>,
) -> (Lu, Lu) {
    let (left, top, width) = content;
    let Some(&m) = ctx.tree.markers.get(&n) else {
        return (Lu(0), Lu(0));
    };
    let space = Space {
        shrink: true,
        ..Space::block(width, None)
    };
    let marker = ctx.layout(m, &space).frag;
    let kids = &ctx.tree.boxes[m].children;
    let start = if kids
        .iter()
        .any(|&k| matches!(ctx.tree.boxes[k].kind, Kind::Symbol(_)))
    {
        -Lu::from_int(ascent(ctx, m) * 2 / 3 + PADDING + 1)
    } else {
        -marker.w
    };
    let x = if ctx.style(n).rtl {
        left + width - start - marker.w
    } else {
        left + start
    };
    let (y, moved, alone) = match line {
        Some((y, baseline)) => {
            let own = marker.first_baseline.unwrap_or(marker.h);
            let moved = (own - baseline).clamp_negative_to_zero();
            (y + (baseline - own).clamp_negative_to_zero(), moved, Lu(0))
        }
        None => (top, Lu(0), marker.h),
    };
    if moved > Lu(0) {
        let from = line.map_or(top, |l| l.0);
        for k in frag.kids.iter_mut().filter(|k| k.y >= from) {
            k.y += moved;
        }
        for o in frag.oof.iter_mut().filter(|o| o.2 >= from) {
            o.2 += moved;
        }
        frag.first_baseline = frag.first_baseline.map(|b| b + moved);
        frag.last_baseline = frag.last_baseline.map(|b| b + moved);
        frag.line_baseline = frag.line_baseline.map(|b| b + moved);
    }
    frag.place(x, y, marker);
    (moved, alone)
}
