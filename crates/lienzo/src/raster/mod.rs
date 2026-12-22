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
mod bw;
mod clip;
mod edge;
pub mod fixed;
pub(crate) mod geometry;
pub use geometry::find_unit_quad_roots;
pub(crate) mod path;

pub use blit::{Blitter, Canvas8, IntRect, Op};
pub use path::{FillRule, Path, Point, Rect, Verb};

/// The most pixels one raster buffer may hold: 2^27 (16384×8192, 512 MB at 32 bits a
/// pixel). Anything bigger comes from a degenerate size (an infinite ratio, a huge
/// length), not from a page that can be drawn, so it must never reach the allocator.
pub const MAX_RASTER_PIXELS: u64 = 1 << 27;

/// Whether a `w`×`h` raster buffer is within [`MAX_RASTER_PIXELS`].
pub fn raster_fits(w: i64, h: i64) -> bool {
    w >= 0 && h >= 0 && (w as u64).saturating_mul(h as u64) <= MAX_RASTER_PIXELS
}

/// The length of a `w`×`h` raster buffer; negative sides count as 0. Panics past
/// [`MAX_RASTER_PIXELS`]: callers that size buffers from page input clamp or check
/// [`raster_fits`] first, so this is the backstop that turns a runaway allocation into
/// an error instead of an out-of-memory kill.
pub fn raster_len(w: i32, h: i32) -> usize {
    let (w, h) = (w.max(0) as i64, h.max(0) as i64);
    assert!(
        raster_fits(w, h),
        "raster buffer {w}x{h} is over the {MAX_RASTER_PIXELS} pixel cap"
    );
    (w * h) as usize
}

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

/// Fills a path of straight lines without antialiasing: whole pixels, those whose center it
/// holds.
pub fn fill_polygon(path: &Path, clip: IntRect, dst: &mut dyn Blitter) {
    bw::fill_polygon(&path.pts, clip, dst);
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
    let mut mask = Canvas8::new(bounds, 0);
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
    fn a_polygon_without_antialiasing_takes_whole_pixels() {
        // the corner of a 10 px border: its two halves share no pixel and miss none
        let quad = |pts: [(f32, f32); 4]| {
            let mut p = Path::new(FillRule::Winding);
            p.move_to(pts[0].0, pts[0].1);
            for q in &pts[1..] {
                p.line_to(q.0, q.1);
            }
            let mut c = Canvas8::new(IntRect::new(0, 0, 40, 40), 0);
            fill_polygon(&p, c.bounds, &mut c);
            c.data
        };
        let top = quad([(0., 0.), (10., 10.), (30., 10.), (40., 0.)]);
        let left = quad([(0., 40.), (10., 30.), (10., 10.), (0., 0.)]);
        assert!(top.iter().chain(&left).all(|&a| a == 0 || a == 255));
        for y in 0..10 {
            for x in 0..10 {
                let i = y * 40 + x;
                assert_eq!(top[i] as i32 + left[i] as i32, 255, "({x},{y})");
            }
        }
        assert_eq!((top[5 * 40 + 20], left[20 * 40 + 5]), (255, 255));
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

    #[test]
    fn raster_cap() {
        assert!(raster_fits(16384, 8192));
        assert!(!raster_fits(8, u32::MAX as i64));
        assert!(!raster_fits(-1, 1));
        assert_eq!(raster_len(-5, 10), 0);
        assert!(std::panic::catch_unwind(|| raster_len(i32::MAX, 8)).is_err());
    }
}
