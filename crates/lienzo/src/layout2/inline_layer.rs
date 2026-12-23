//! Inline boxes that paint as layers: opacity, filters, masks and positions apply to a
//! whole inline box at once, so what the lines of a block hold of it goes in one fragment.

use super::tree::{BoxNode, Tree};
use super::{Frag, FragKind, Lu, Placed};
use crate::style::Position;

/// LayoutInline::LayerTypeRequired
fn has_layer(b: &BoxNode) -> bool {
    let s = &b.style;
    b.is_inline_box()
        && (s.position != Position::Static
            || s.opacity < 1.
            || s.filter.is_some()
            || s.backdrop_blur > 0.
            || s.clip_path.is_some()
            || s.mask.has_image()
            || s.mix_blend_mode.is_some()
            || s.isolate
            || s.will_change.stacks && !s.will_change.transform)
}

/// Gathers what each block under `root` holds of such inline boxes.
pub(super) fn gather(tree: &Tree, root: &mut Frag) {
    if tree.boxes.iter().any(has_layer) {
        walk(tree, root);
    }
}

fn walk(tree: &Tree, f: &mut Frag) {
    for k in &mut f.kids {
        walk(tree, &mut k.frag);
    }
    let around: Vec<Vec<usize>> = f
        .kids
        .iter()
        .map(|k| layers_around(tree, &k.frag))
        .collect();
    if around.iter().any(|a| !a.is_empty()) {
        let kids = std::mem::take(&mut f.kids);
        f.kids = group(kids.into_iter().zip(around).collect(), 0);
    }
}

/// The inline boxes with a layer that a fragment of a line is in, the outermost first.
fn layers_around(tree: &Tree, f: &Frag) -> Vec<usize> {
    let mut at = match f.kind {
        _ if f.node == usize::MAX => None,
        FragKind::InlineBox => Some(f.node),
        _ => tree.boxes[f.node].parent,
    };
    let mut out = Vec::new();
    while let Some(p) = at.filter(|&p| tree.boxes[p].is_inline_box()) {
        if has_layer(&tree.boxes[p]) {
            out.push(p);
        }
        at = tree.boxes[p].parent;
    }
    out.reverse();
    out
}

/// Each layer goes where its first piece was, with the ones deeper than `depth` in it.
fn group(kids: Vec<(Placed, Vec<usize>)>, depth: usize) -> Vec<Placed> {
    enum Slot {
        Kid(Placed),
        Layer(usize, Vec<(Placed, Vec<usize>)>),
    }
    let mut slots: Vec<Slot> = Vec::new();
    for (k, around) in kids {
        let Some(&n) = around.get(depth) else {
            slots.push(Slot::Kid(k));
            continue;
        };
        let known = slots.iter_mut().find_map(|s| match s {
            Slot::Layer(m, kids) if *m == n => Some(kids),
            _ => None,
        });
        match known {
            Some(kids) => kids.push((k, around)),
            None => slots.push(Slot::Layer(n, vec![(k, around)])),
        }
    }
    slots
        .into_iter()
        .map(|s| match s {
            Slot::Kid(k) => k,
            Slot::Layer(n, kids) => layer(n, group(kids, depth + 1)),
        })
        .collect()
}

/// The fragment of inline box `n`, whose rect is the one around its pieces.
fn layer(n: usize, mut kids: Vec<Placed>) -> Placed {
    let own = |k: &&Placed| k.frag.node == n && k.frag.kind == FragKind::InlineBox;
    let pieces: Vec<&Placed> = kids.iter().filter(own).collect();
    let around: Vec<&Placed> = if pieces.is_empty() {
        kids.iter().collect()
    } else {
        pieces
    };
    let edge = |at: fn(&Placed) -> Lu, pick: fn(Lu, Lu) -> Lu| {
        around.iter().map(|k| at(k)).reduce(pick).unwrap_or(Lu(0))
    };
    let (x, y) = (edge(|k| k.x, Lu::min), edge(|k| k.y, Lu::min));
    let right = edge(|k| k.x + k.frag.w, Lu::max);
    let bottom = edge(|k| k.y + k.frag.h, Lu::max);
    for k in &mut kids {
        k.x -= x;
        k.y -= y;
    }
    let mut frag = Frag::new(n, right - x, bottom - y);
    frag.kind = FragKind::InlineLayer;
    frag.kids = kids;
    Placed { x, y, frag }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout2::fonts::FontDb;
    use crate::layout2::tree::Builder;
    use crate::style::Stylesheet;

    struct NoRes;
    impl crate::Resources for NoRes {
        fn fetch(&self, _: &str) -> Option<Vec<u8>> {
            None
        }
    }

    /// The layer fragments of `html`: (how many layers it is in, its width, its pieces).
    fn layers(html: &str) -> Vec<(usize, f32, usize)> {
        fn walk(f: &Frag, depth: usize, out: &mut Vec<(usize, f32, usize)>) {
            let mut depth = depth;
            if f.kind == FragKind::InlineLayer {
                out.push((depth, f.w.0 as f32 / 64., f.kids.len()));
                depth += 1;
            }
            for k in &f.kids {
                walk(&k.frag, depth, out);
            }
        }
        let doc = scraper::Html::parse_document(html);
        let tree = Builder::build(&doc, &Stylesheet::parse(&[]), &NoRes);
        let fonts_dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/fonts"));
        let mut fonts = FontDb::new(fonts_dir);
        let (root, _) = crate::layout2::layout_document(&tree, &mut fonts, 800, 600);
        let mut out = Vec::new();
        walk(&root, 0, &mut out);
        out
    }

    const IB: &str = "<i style='display:inline-block;width:20px;height:10px'></i>";

    #[test]
    fn an_inline_box_with_an_effect_or_a_position_becomes_one_layer() {
        for css in [
            "opacity:.5",
            "filter:blur(1px)",
            "position:relative",
            "mask-image:linear-gradient(black,black)",
            "clip-path:inset(1px)",
            "mix-blend-mode:multiply",
        ] {
            let html = format!("<div><span style='{css}'>{IB}{IB}</span></div>");
            let found = layers(&html);
            assert_eq!(found.len(), 1, "{css}: {found:?}");
            // as wide as the two pieces it wraps
            assert_eq!((found[0].0, found[0].1), (0, 40.), "{css}");
        }
        assert!(layers(&format!("<div><span style='color:red'>{IB}</span></div>")).is_empty());
        // a box that is not inline paints as itself
        let block = "<div style='display:inline-block;opacity:.5'>a</div>";
        assert!(layers(block).is_empty());
    }

    #[test]
    fn nested_inline_layers_go_one_inside_the_other() {
        let html = format!(
            "<div><span style='opacity:.5'>{IB}<b style='position:relative'>{IB}</b></span></div>"
        );
        let found = layers(&html);
        let shape: Vec<(usize, f32)> = found.iter().map(|l| (l.0, l.1)).collect();
        assert_eq!(shape, [(0, 40.), (1, 20.)], "{found:?}");
    }
}
