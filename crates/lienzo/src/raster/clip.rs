//! Clipping segments to the clip rect before edges are built: SkLineClipper::ClipLine and
//! SkEdgeClipper. Parts left of the clip become vertical lines on its left side (they still
//! carry winding); parts right of it are culled, or kept on the right side for convex paths.

use super::geometry::*;
use super::path::{Point, Rect, Segment};

fn pin_unsorted<T: PartialOrd + Copy>(value: T, mut l0: T, mut l1: T) -> T {
    if l1 < l0 {
        std::mem::swap(&mut l0, &mut l1);
    }
    if value < l0 {
        l0
    } else if value > l1 {
        l1
    } else {
        value
    }
}

fn midpoint(a: f32, b: f32) -> f32 {
    (0.5 * (a as f64 + b as f64)) as f32
}

fn sect_with_horizontal(src: &[Point; 2], y: f32) -> f32 {
    let dy = src[1].y - src[0].y;
    if dy.abs() <= 1. / 4096. {
        midpoint(src[0].x, src[1].x)
    } else {
        let (x0, y0, x1, y1) = (
            src[0].x as f64,
            src[0].y as f64,
            src[1].x as f64,
            src[1].y as f64,
        );
        let result = x0 + (y as f64 - y0) * (x1 - x0) / (y1 - y0);
        pin_unsorted(result, x0, x1) as f32
    }
}

fn sect_with_vertical(src: &[Point; 2], x: f32) -> f32 {
    let dx = src[1].x - src[0].x;
    if dx.abs() <= 1. / 4096. {
        midpoint(src[0].y, src[1].y)
    } else {
        let (x0, y0, x1, y1) = (
            src[0].x as f64,
            src[0].y as f64,
            src[1].x as f64,
            src[1].y as f64,
        );
        (y0 + (x as f64 - x0) * (y1 - y0) / (x1 - x0)) as f32
    }
}

fn sect_clamp_with_vertical(src: &[Point; 2], x: f32) -> f32 {
    pin_unsorted(sect_with_vertical(src, x), src[0].y, src[1].y)
}

/// SkLineClipper::ClipLine: returns the number of lines written as a polyline into `lines`.
pub fn clip_line(pts: [Point; 2], clip: &Rect, lines: &mut [Point; 4], cull_right: bool) -> usize {
    let (i0, i1) = if pts[0].y < pts[1].y { (0, 1) } else { (1, 0) };
    if pts[i1].y <= clip.top || pts[i0].y >= clip.bottom {
        return 0;
    }
    let mut tmp = pts;
    if pts[i0].y < clip.top {
        tmp[i0] = Point::new(sect_with_horizontal(&pts, clip.top), clip.top);
    }
    if tmp[i1].y > clip.bottom {
        tmp[i1] = Point::new(sect_with_horizontal(&pts, clip.bottom), clip.bottom);
    }

    let mut storage = [Point::default(); 4];
    let (i0, i1, mut reverse) = if pts[0].x < pts[1].x {
        (0, 1, false)
    } else {
        (1, 0, true)
    };
    let result: &[Point];
    let count;
    if tmp[i1].x <= clip.left {
        tmp[0].x = clip.left;
        tmp[1].x = clip.left;
        reverse = false;
        count = 1;
        result = &tmp;
    } else if tmp[i0].x >= clip.right {
        if cull_right {
            return 0;
        }
        tmp[0].x = clip.right;
        tmp[1].x = clip.right;
        reverse = false;
        count = 1;
        result = &tmp;
    } else {
        let mut r = 0;
        if tmp[i0].x < clip.left {
            storage[r] = Point::new(clip.left, tmp[i0].y);
            r += 1;
            storage[r] = Point::new(clip.left, sect_clamp_with_vertical(&tmp, clip.left));
        } else {
            storage[r] = tmp[i0];
        }
        r += 1;
        if tmp[i1].x > clip.right {
            storage[r] = Point::new(clip.right, sect_clamp_with_vertical(&tmp, clip.right));
            r += 1;
            storage[r] = Point::new(clip.right, tmp[i1].y);
        } else {
            storage[r] = tmp[i1];
        }
        count = r;
        result = &storage;
    }
    if reverse {
        for i in 0..=count {
            lines[count - i] = result[i];
        }
    } else {
        lines[..=count].copy_from_slice(&result[..=count]);
    }
    count
}

fn sort_increasing_y<const N: usize>(src: &[Point]) -> ([Point; N], bool) {
    let mut dst = [Point::default(); N];
    if src[0].y > src[N - 1].y {
        for i in 0..N {
            dst[i] = src[N - i - 1];
        }
        (dst, true)
    } else {
        dst.copy_from_slice(&src[..N]);
        (dst, false)
    }
}

fn chop_mono_quad_at(c0: f32, c1: f32, c2: f32, target: f32) -> Option<f32> {
    let a = c0 - c1 - c1 + c2;
    let b = 2. * (c1 - c0);
    let c = c0 - target;
    let mut roots = [0f32; 2];
    if find_unit_quad_roots(a, b, c, &mut roots) > 0 {
        Some(roots[0])
    } else {
        None
    }
}

fn mono_cubic_closest_t(src: &[f32; 4], mut x: f32) -> f32 {
    let mut t = 0.5f32;
    let mut best_t = 0f32;
    let mut step = 0.25f32;
    let d = src[0];
    let a = src[3] + 3. * (src[1] - src[2]) - d;
    let b = 3. * (src[2] - src[1] - src[1] + d);
    let c = 3. * (src[1] - d);
    x -= d;
    let mut closest = f32::MAX;
    loop {
        let loc = ((a * t + b) * t + c) * t;
        let dist = (loc - x).abs();
        if closest > dist {
            closest = dist;
            best_t = t;
        }
        let last_t = t;
        t += if loc < x { step } else { -step };
        step *= 0.5;
        if !(closest > 0.25 && last_t != t) {
            break;
        }
    }
    best_t
}

fn chop_mono_cubic(src: &[Point; 4], v: f32, y_dir: bool) -> [Point; 7] {
    let mut dst = [Point::default(); 7];
    if !chop_mono_cubic_at(src, v, y_dir, &mut dst) {
        let coords = if y_dir {
            [src[0].y, src[1].y, src[2].y, src[3].y]
        } else {
            [src[0].x, src[1].x, src[2].x, src[3].x]
        };
        chop_cubic_at(src, &mut dst, mono_cubic_closest_t(&coords, v));
    }
    dst
}

/// SkEdgeClipper: clips one segment, collecting the pieces.
pub struct EdgeClipper {
    pub cull_right: bool,
    pub out: Vec<Segment>,
}

impl EdgeClipper {
    fn append_vline(&mut self, x: f32, mut y0: f32, mut y1: f32, reverse: bool) {
        if reverse {
            std::mem::swap(&mut y0, &mut y1);
        }
        self.out
            .push(Segment::Line([Point::new(x, y0), Point::new(x, y1)]));
    }

    fn append_quad(&mut self, p: &[Point], reverse: bool) {
        self.out.push(Segment::Quad(if reverse {
            [p[2], p[1], p[0]]
        } else {
            [p[0], p[1], p[2]]
        }));
    }

    fn append_cubic(&mut self, p: &[Point], reverse: bool) {
        self.out.push(Segment::Cubic(if reverse {
            [p[3], p[2], p[1], p[0]]
        } else {
            [p[0], p[1], p[2], p[3]]
        }));
    }

    pub fn clip_line(&mut self, p0: Point, p1: Point, clip: &Rect) {
        let mut lines = [Point::default(); 4];
        let n = clip_line([p0, p1], clip, &mut lines, self.cull_right);
        for i in 0..n {
            self.out.push(Segment::Line([lines[i], lines[i + 1]]));
        }
    }

    pub fn clip_quad(&mut self, src: &[Point; 3], clip: &Rect) {
        let top = src[0].y.min(src[1].y).min(src[2].y);
        let bottom = src[0].y.max(src[1].y).max(src[2].y);
        if top >= clip.bottom || bottom <= clip.top {
            return;
        }
        let mut mono_y = [Point::default(); 5];
        let count_y = chop_quad_at_y_extrema(src, &mut mono_y);
        for y in 0..=count_y {
            let mut mono_x = [Point::default(); 5];
            let count_x = chop_quad_at_x_extrema(&mono_y[y * 2..], &mut mono_x);
            for x in 0..=count_x {
                self.clip_mono_quad(&mono_x[x * 2..x * 2 + 3], clip);
            }
        }
    }

    fn clip_mono_quad(&mut self, src: &[Point], clip: &Rect) {
        let (mut pts, mut reverse) = sort_increasing_y::<3>(src);
        if pts[2].y <= clip.top || pts[0].y >= clip.bottom {
            return;
        }
        let mut tmp = [Point::default(); 5];
        // chop_quad_in_Y
        if pts[0].y < clip.top {
            if let Some(t) = chop_mono_quad_at(pts[0].y, pts[1].y, pts[2].y, clip.top) {
                chop_quad_at(&pts, &mut tmp, t);
                tmp[2].y = clip.top;
                tmp[3].y = tmp[3].y.max(clip.top);
                pts[0] = tmp[2];
                pts[1] = tmp[3];
            } else {
                for p in &mut pts {
                    if p.y < clip.top {
                        p.y = clip.top;
                    }
                }
            }
        }
        if pts[2].y > clip.bottom {
            if let Some(t) = chop_mono_quad_at(pts[0].y, pts[1].y, pts[2].y, clip.bottom) {
                chop_quad_at(&pts, &mut tmp, t);
                if tmp[1].y > clip.bottom {
                    tmp[1].y = clip.bottom;
                }
                tmp[2].y = clip.bottom;
                pts[1] = tmp[1];
                pts[2] = tmp[2];
            } else {
                for p in &mut pts {
                    if p.y > clip.bottom {
                        p.y = clip.bottom;
                    }
                }
            }
        }

        if pts[0].x > pts[2].x {
            pts.swap(0, 2);
            reverse = !reverse;
        }
        if pts[2].x <= clip.left {
            self.append_vline(clip.left, pts[0].y, pts[2].y, reverse);
            return;
        }
        if pts[0].x >= clip.right {
            if !self.cull_right {
                self.append_vline(clip.right, pts[0].y, pts[2].y, reverse);
            }
            return;
        }
        if pts[0].x < clip.left {
            if let Some(t) = chop_mono_quad_at(pts[0].x, pts[1].x, pts[2].x, clip.left) {
                chop_quad_at(&pts, &mut tmp, t);
                self.append_vline(clip.left, tmp[0].y, tmp[2].y, reverse);
                tmp[2].x = clip.left;
                tmp[3].x = tmp[3].x.max(clip.left);
                pts[0] = tmp[2];
                pts[1] = tmp[3];
            } else {
                self.append_vline(clip.left, pts[0].y, pts[2].y, reverse);
                return;
            }
        }
        if pts[2].x > clip.right {
            if let Some(t) = chop_mono_quad_at(pts[0].x, pts[1].x, pts[2].x, clip.right) {
                chop_quad_at(&pts, &mut tmp, t);
                if tmp[1].x > clip.right {
                    tmp[1].x = clip.right;
                }
                tmp[2].x = clip.right;
                self.append_quad(&tmp[..3], reverse);
                self.append_vline(clip.right, tmp[2].y, tmp[4].y, reverse);
            } else {
                pts[1].x = pts[1].x.min(clip.right);
                pts[2].x = pts[2].x.min(clip.right);
                self.append_quad(&pts, reverse);
            }
        } else {
            self.append_quad(&pts, reverse);
        }
    }

    pub fn clip_cubic(&mut self, src: &[Point; 4], clip: &Rect) {
        let top = src.iter().map(|p| p.y).fold(src[0].y, f32::min);
        let bottom = src.iter().map(|p| p.y).fold(src[0].y, f32::max);
        if !(bottom > clip.top && top < clip.bottom) {
            return;
        }
        let left = src.iter().map(|p| p.x).fold(src[0].x, f32::min);
        let right = src.iter().map(|p| p.x).fold(src[0].x, f32::max);
        let limit = (1 << 22) as f32;
        if left < -limit || top < -limit || right > limit || bottom > limit {
            self.clip_line(src[0], src[3], clip);
            return;
        }
        let mut mono_y = [Point::default(); 10];
        let count_y = chop_cubic_at_y_extrema(src, &mut mono_y);
        for y in 0..=count_y {
            let mut mono_x = [Point::default(); 10];
            let count_x = chop_cubic_at_x_extrema(&mono_y[y * 3..y * 3 + 4], &mut mono_x);
            for x in 0..=count_x {
                self.clip_mono_cubic(&mono_x[x * 3..x * 3 + 4], clip);
            }
        }
    }

    fn clip_mono_cubic(&mut self, src: &[Point], clip: &Rect) {
        let (mut pts, mut reverse) = sort_increasing_y::<4>(src);
        if pts[3].y <= clip.top || pts[0].y >= clip.bottom {
            return;
        }
        // chop_cubic_in_Y
        if pts[0].y < clip.top {
            let mut tmp = chop_mono_cubic(&pts, clip.top, true);
            if tmp[3].y < clip.top && tmp[4].y < clip.top && tmp[5].y < clip.top {
                let tmp2 = [tmp[3], tmp[4], tmp[5], tmp[6]];
                tmp = chop_mono_cubic(&tmp2, clip.top, true);
            }
            tmp[3].y = clip.top;
            tmp[4].y = tmp[4].y.max(clip.top);
            pts[0] = tmp[3];
            pts[1] = tmp[4];
            pts[2] = tmp[5];
        }
        if pts[3].y > clip.bottom {
            let mut tmp = chop_mono_cubic(&pts, clip.bottom, true);
            tmp[3].y = clip.bottom;
            if tmp[2].y > clip.bottom {
                tmp[2].y = clip.bottom;
            }
            pts[1] = tmp[1];
            pts[2] = tmp[2];
            pts[3] = tmp[3];
        }

        if pts[0].x > pts[3].x {
            pts.swap(0, 3);
            pts.swap(1, 2);
            reverse = !reverse;
        }
        if pts[3].x <= clip.left {
            self.append_vline(clip.left, pts[0].y, pts[3].y, reverse);
            return;
        }
        if pts[0].x >= clip.right {
            if !self.cull_right {
                self.append_vline(clip.right, pts[0].y, pts[3].y, reverse);
            }
            return;
        }
        if pts[0].x < clip.left {
            let mut tmp = chop_mono_cubic(&pts, clip.left, false);
            self.append_vline(clip.left, tmp[0].y, tmp[3].y, reverse);
            tmp[3].x = clip.left;
            tmp[4].x = tmp[4].x.max(clip.left);
            pts[0] = tmp[3];
            pts[1] = tmp[4];
            pts[2] = tmp[5];
        }
        if pts[3].x > clip.right {
            let mut tmp = chop_mono_cubic(&pts, clip.right, false);
            tmp[3].x = clip.right;
            if tmp[2].x > clip.right {
                tmp[2].x = clip.right;
            }
            self.append_cubic(&tmp[..4], reverse);
            self.append_vline(clip.right, tmp[3].y, tmp[6].y, reverse);
        } else {
            self.append_cubic(&pts, reverse);
        }
    }
}
