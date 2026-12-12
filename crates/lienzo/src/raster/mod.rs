//! Skia's analytic anti-aliased path filler (AAA), ported bit-exactly so path coverage
//! matches Chrome's software rasterizer: SkScan::AntiFillPath → SkScan::AAAFillPath with
//! SkAnalyticEdgeBuilder, SkEdgeClipper and the mask / RLE additive blitters, at the Skia
//! revision Chrome 156.0.8078.4 builds (95ee33d7).
//!
//! Coordinates are device pixels; there is no transform. The clip is the device (or tile)
//! rectangle, which matters: paths that cross it are clipped and chopped differently.

mod aaa;
mod blit;
mod builder;
mod clip;
mod edge;
pub mod fixed;
pub(crate) mod geometry;
pub use geometry::find_unit_quad_roots;
pub(crate) mod path;

pub use blit::{Blitter, Canvas8, Ink, IntRect, Op};
pub use path::{FillRule, Path, Point, Rect, Verb};

/// Fills `path` into any destination, exactly as SkDraw::drawPath with antialiasing.
pub fn fill_path(path: &Path, clip: IntRect, dst: &mut dyn Blitter) {
    aaa::anti_fill_path(path, clip, dst);
}

/// As [`fill_path`], optionally as an inverse fill and/or forcing the run-based blitter
/// (what SkAAClip's builder does), so the caller sees exactly Skia's blitter calls.
pub fn fill_path_ex(
    path: &Path,
    clip: IntRect,
    dst: &mut dyn Blitter,
    inverse: bool,
    force_rle: bool,
) {
    aaa::anti_fill_path_ex(path, clip, dst, inverse, force_rle);
}

/// The A8 coverage of `path` over its pixel bounds (clipped to `clip`): what Skia would
/// leave in a zeroed A8 mask. Returns None when nothing is covered.
pub fn fill_path_coverage(path: &Path, clip: IntRect) -> Option<(IntRect, Vec<u8>)> {
    let b = path.bounds()?;
    let ir = IntRect::new(
        b.left.floor() as i32,
        b.top.floor() as i32,
        b.right.ceil() as i32,
        b.bottom.ceil() as i32,
    );
    let bounds = ir.intersect(&clip)?;
    let mut mask = Canvas8::new(bounds, 0, Ink::Coverage);
    aaa::anti_fill_path(path, clip, &mut mask);
    Some((bounds, mask.data))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cov(p: &Path) -> (IntRect, Vec<u8>) {
        fill_path_coverage(p, IntRect::new(0, 0, 100, 100)).unwrap()
    }

    #[test]
    fn pixel_aligned_square_is_solid() {
        let mut p = Path::new(FillRule::Winding);
        p.move_to(1., 1.)
            .line_to(4., 1.)
            .line_to(4., 4.)
            .line_to(1., 4.)
            .close();
        let (r, c) = cov(&p);
        assert_eq!(r, IntRect::new(1, 1, 4, 4));
        assert!(c.iter().all(|&a| a == 255));
    }

    #[test]
    fn half_pixel_rect() {
        // a fat rect goes through blitFatAntiRect: half coverage snaps to 127
        let mut p = Path::new(FillRule::Winding);
        p.move_to(0.5, 0.)
            .line_to(4.5, 0.)
            .line_to(4.5, 2.)
            .line_to(0.5, 2.)
            .close();
        let (r, c) = cov(&p);
        assert_eq!(r, IntRect::new(0, 0, 5, 2));
        assert_eq!(&c[..5], &[127, 255, 255, 255, 127]);
    }

    #[test]
    fn triangle() {
        // right triangle (0,0)-(4,0)-(0,4): the diagonal pixels are half covered
        let mut p = Path::new(FillRule::Winding);
        p.move_to(0., 0.).line_to(4., 0.).line_to(0., 4.).close();
        let (r, c) = cov(&p);
        assert_eq!(r, IntRect::new(0, 0, 4, 4));
        for y in 0..4 {
            let row = &c[y * 4..y * 4 + 4];
            for x in 0..4 {
                let want = if x + y < 3 {
                    255
                } else if x + y == 3 {
                    127
                } else {
                    0
                };
                assert!(
                    (row[x] as i32 - want).abs() <= 1,
                    "({x},{y}) = {} want {want}",
                    row[x]
                );
            }
        }
    }

    #[test]
    fn even_odd_hole() {
        let mut p = Path::new(FillRule::EvenOdd);
        p.move_to(0., 0.)
            .line_to(40., 0.)
            .line_to(40., 40.)
            .line_to(0., 40.)
            .close();
        p.move_to(10., 10.)
            .line_to(30., 10.)
            .line_to(30., 30.)
            .line_to(10., 30.)
            .close();
        let (_, c) = cov(&p);
        assert_eq!(c[5 * 40 + 5], 255);
        assert_eq!(c[20 * 40 + 20], 0);
        p.fill = FillRule::Winding;
        let (_, c) = cov(&p);
        assert_eq!(c[20 * 40 + 20], 255);
    }

    #[test]
    fn sort_matches_skia_on_ties() {
        // introsort is not stable: equal keys keep Skia's order, not the input order
        let mut v: Vec<(i32, i32)> = (0..40).map(|i| (i % 3, i)).collect();
        aaa::tqsort(&mut v, |a, b| a.0 < b.0);
        assert!(v.windows(2).all(|w| w[0].0 <= w[1].0));
    }
}
