//! Glyphs as Chrome 156 draws them on Linux, each rule measured against Chrome's pixels:
//!
//! - outlines from skrifa (Fontations, Chrome's scaler for web fonts), light autohinting;
//! - glyph origins on quarter pixels (subpixel positioning), baselines on whole pixels;
//! - coverage from the Skia AAA port in `raster`;
//! - Skia's mask gamma, built from its 8-bit stored settings (gamma 76/64, contrast
//!   51/255) for the text color's luminance quantized to 3 bits.

use skrifa::{DrawMemory, HintOptions, RasterTarget, ScalerFont};

use crate::raster::{FillRule, IntRect, Path, Point, fill_path_coverage};

/// Skia's mask gamma table for a luminance index (0..8), from SkMaskGamma.cpp.
fn gamma_table(lum_index: u8) -> [u8; 256] {
    let gamma = (1.2f32 * 64.0) as u8 as f32 / 64.0;
    let contrast = ((0.2f32 * 255.0) + 0.5) as u8 as f32 / 255.0;
    // sk_t_scale255<3>: the 3-bit index widened back to 8 bits
    let base = (lum_index as u32) << 5;
    let lum = base | base >> 3 | base >> 6;
    let src = lum as f32 / 255.0;
    let lin_src = src.powf(gamma);
    let dst = 1.0 - src;
    let lin_dst = dst.powf(gamma);
    let adjusted = contrast * lin_dst;
    let mut t = [0u8; 256];
    let mut ii = 0.0f32;
    for v in t.iter_mut() {
        let raw = ii / 255.0;
        let srca = raw + (1.0 - raw) * adjusted * raw;
        *v = if (src - dst).abs() < 1.0 / 256.0 {
            (255.0 * srca + 0.5).floor() as u8
        } else {
            let dsta = 1.0 - srca;
            let lin_out = lin_src * srca + dsta * lin_dst;
            let out = lin_out.powf(1.0 / gamma);
            let result = (out - dst) / (src - dst);
            (255.0 * result + 0.5).floor().clamp(0., 255.) as u8
        };
        ii += 1.0;
    }
    t
}

/// SkComputeLuminance.
fn luminance(rgb: [u8; 3]) -> u8 {
    ((rgb[0] as u32 * 54 + rgb[1] as u32 * 183 + rgb[2] as u32 * 19) >> 8) as u8
}

struct PathSink(Path, f32);
impl skrifa::font::glyph::outline::PathSink for PathSink {
    // y flips to device space; x picks up the synthetic italic skew
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x + self.1 * y, -y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x + self.1 * y, -y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.0.quad_to(cx + self.1 * cy, -cy, x + self.1 * y, -y);
    }
    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        self.0.cubic_to(
            ax + self.1 * ay,
            -ay,
            bx + self.1 * by,
            -by,
            x + self.1 * y,
            -y,
        );
    }
    fn close(&mut self) {
        self.0.close();
    }
}

/// A glyph's coverage mask in device pixels, before any gamma.
#[derive(Clone, Debug)]
pub struct GlyphMask {
    pub bounds: IntRect,
    pub cov: Vec<u8>,
    /// the glyph at the neighbouring x phase, when the raster's translate decides
    pub alt: Option<Box<(XPhase, GlyphMask)>>,
}

/// A glyph whose quarter-pixel x phase depends on the device translate it is drawn
/// under. Skia maps the blob position by the CTM pre-translated by the text origin, all
/// in f32 (x = pos + (ctm.tx + origin)), then quantizes x + 1/8 to quarters; the sum's
/// rounding follows the raster's translate (cc's tile offset), so a position within an
/// ulp of a phase boundary lands on either side depending on the tile.
#[derive(Clone, Copy, Debug)]
pub struct XPhase {
    /// the glyph's position in the blob
    pub pos: f32,
    /// the text origin under the recording's translate
    pub origin: f32,
    /// the phase-quantized x of the main mask and of the alternative, in recording space
    pub gx: f32,
    pub alt_gx: f32,
}

impl XPhase {
    /// Whether the glyph takes the alternative under device translate `dx`.
    pub fn use_alt(&self, dx: f32) -> bool {
        let x = self.pos + (dx + self.origin);
        let q = ((x + 0.125) * 4.).floor() as f64 / 4. - dx as f64;
        (q - self.alt_gx as f64).abs() < (q - self.gx as f64).abs()
    }
}

/// The mask gamma table Skia's pre-blend applies for text drawn in `color`.
pub fn text_lut(color: [u8; 3]) -> [u8; 256] {
    let lum = match std::env::var("LIENZO_LUM")
        .ok()
        .and_then(|v| v.parse::<u8>().ok())
    {
        Some(forced) => forced,
        // the descriptor stores the color canonicalized per channel to 3 bits
        // (CanonicalColor); the scaler then takes that color's luminance
        None => {
            luminance(color.map(|c| {
                let base = (c as u32 >> 5) << 5;
                (base | base >> 3 | base >> 6) as u8
            })) >> 5
        }
    };
    gamma_table(lum)
}

/// Light hinting as FreeType does it: the automatic hinter, except that a PostScript font
/// uses its own hints, which are vertical already (FT_LOAD_TARGET_LIGHT).
pub fn light_hinting(font: &skrifa::Font) -> HintOptions {
    use skrifa::raw::TableProvider;
    let postscript = font.tables().cff().is_ok() || font.tables().cff2().is_ok();
    if postscript {
        HintOptions::interpreter()
    } else {
        HintOptions::auto()
    }
    .with_target(RasterTarget::Light)
}

/// The scaler a face is drawn with: light hinting, unhinted when skewed.
pub fn glyph_scaler(font: &skrifa::Font, size: f32, synthetic_italic: bool) -> ScalerFont {
    if synthetic_italic {
        ScalerFont::unhinted(font.clone(), Some(size))
    } else {
        ScalerFont::hinted(font.clone(), size, light_hinting(font))
    }
}

/// One glyph's A8 coverage with its origin at (gx, gy) (already on the quarter-pixel grid),
/// as text draws it.
/// `bold` is the synthetic-bold stroke width (0 for none).
/// `xscale` is the scaler context's remaining matrix (sA) under a non-uniform device
/// scale: Fontations extracts the outline at the vertical size (PreMatrixScale::kVertical)
/// and transforms it by scale(A.scaleX / A.scaleY, 1).
#[allow(clippy::too_many_arguments)]
pub fn glyph_coverage(
    scaler: &ScalerFont,
    synthetic_italic: bool,
    bold: f32,
    glyph: u32,
    gx: f32,
    gy: f32,
    clip: IntRect,
    xscale: f32,
) -> Option<(IntRect, Vec<u8>)> {
    let outline = scaler.outline(harfrust::GlyphId::new(glyph))?;
    let skew = if synthetic_italic { -0.25 } else { 0.0 };
    let mut sink = PathSink(Path::new(FillRule::Winding), -skew);
    let _ = outline.draw(DrawMemory::Scratch, &mut sink);
    let mut path = sink.0;
    if xscale != 1. {
        for p in &mut path.pts {
            p.x *= xscale;
        }
    }
    // SkScalerContext::internalGetPath: the subpixel offset moves the path before the
    // frame stroke; the integer origin comes with the glyph mask's placement
    let (ix, iy) = (gx.floor(), gy.floor());
    if bold > 0. {
        path = embolden(&path.translated(gx - ix, gy - iy), bold);
        // GenerateImageFromPath draws the path into the glyph's mask, translated by the
        // mask's rounded-out top-left: coordinates stay small, as their float rounding
        let b = path.bounds()?;
        let (l, t) = (b.left.floor(), b.top.floor());
        let (dx, dy) = ((l + ix) as i32, (t + iy) as i32);
        let local = IntRect::new(
            clip.left - dx,
            clip.top - dy,
            clip.right - dx,
            clip.bottom - dy,
        );
        let (r, cov) = fill_path_coverage(&path.translated(-l, -t), local)?;
        return Some((
            IntRect::new(r.left + dx, r.top + dy, r.right + dx, r.bottom + dy),
            cov,
        ));
    }
    fill_path_coverage(&path.translated(gx, gy), clip)
}

/// SkScalerContextRec::computeMatrices(kVertical) for a glyph under a skewing or
/// flipping device 2×2 `m` (sx, kx, ky, sy; already relaxed by MakeRecAndEffects): A is
/// m · scale(size), G the Givens rotation (SkComputeGivensRotation) taking A's baseline
/// to +x; the outline is extracted at |(G·A).scaleY| and transformed by the remaining
/// A · scale(1/s). Returns (s, sA as sx, kx, ky, sy).
pub fn scaler_matrices(m: [f32; 4], size: f32) -> Option<(f32, [f32; 4])> {
    use crate::paint2::matrix::Matrix;
    let dev = Matrix([m[0], m[1], 0., m[2], m[3], 0., 0., 0., 1.]);
    let a = Matrix::concat(&dev, &Matrix::scale_translate(size, size, 0., 0.));
    let (ha, hb) = (a.0[0], a.0[3]);
    let (c, s) = if hb == 0. {
        (1f32.copysign(ha), 0.)
    } else if ha == 0. {
        (0., -(1f32.copysign(hb)))
    } else if hb.abs() > ha.abs() {
        let t = ha / hb;
        let u = (1. + t * t).sqrt().copysign(hb);
        let s = -1. / u;
        (-s * t, s)
    } else {
        let t = hb / ha;
        let u = (1. + t * t).sqrt().copysign(ha);
        let c = 1. / u;
        (c, -c * t)
    };
    let g = Matrix::sin_cos(s, c, 0., 0.);
    let ga = Matrix::concat(&g, &a);
    let ys = ga.0[4].abs();
    if ga.0[0].abs() <= 1. / 4096. || ys <= 1. / 4096. || !ga.0.iter().all(|v| v.is_finite()) {
        return None;
    }
    let sa = a.pre_scale(1. / ys, 1. / ys);
    Some((ys, [sa.0[0], sa.0[1], sa.0[3], sa.0[4]]))
}

/// A glyph's A8 coverage under a scaler matrix that isn't a plain scale: the outline at the
/// scaler's size mapped by `sa` (sx, kx, ky, sy), its origin at (gx, gy).
#[allow(clippy::too_many_arguments)]
pub fn glyph_coverage_affine(
    scaler: &ScalerFont,
    synthetic_italic: bool,
    glyph: u32,
    sa: [f32; 4],
    gx: f32,
    gy: f32,
    clip: IntRect,
) -> Option<(IntRect, Vec<u8>)> {
    let outline = scaler.outline(harfrust::GlyphId::new(glyph))?;
    let skew = if synthetic_italic { 0.25 } else { 0. };
    let mut sink = PathSink(Path::new(FillRule::Winding), skew);
    let _ = outline.draw(DrawMemory::Scratch, &mut sink);
    let mut path = sink.0;
    for p in &mut path.pts {
        (p.x, p.y) = (p.x * sa[0] + p.y * sa[1], p.x * sa[2] + p.y * sa[3]);
    }
    // GenerateImageFromPath draws into the glyph's mask translated by its rounded-out
    // top-left, so the edges see small positive coordinates: AAA truncates them to fixed
    // point toward zero, which rounds negative ones the other way
    let path = path.translated(gx, gy);
    let b = path.bounds()?;
    let (l, t) = (b.left.floor(), b.top.floor());
    let (dx, dy) = (l as i32, t as i32);
    let local = IntRect::new(
        clip.left - dx,
        clip.top - dy,
        clip.right - dx,
        clip.bottom - dy,
    );
    let (r, cov) = fill_path_coverage(&path.translated(-l, -t), local)?;
    Some((
        IntRect::new(r.left + dx, r.top + dy, r.right + dx, r.bottom + dy),
        cov,
    ))
}

/// What frames a glyph's outline, in the text's own space.
pub enum Pen {
    Stroke(crate::paint2::stroke::StrokeStyle),
    /// a synthetic bold: the outline and a stroke of this width around it
    Bold(f32),
}

/// A glyph's A8 coverage framed by `pen` (SkScalerContext::internalGetPath): the outline
/// goes back through the device 2×2 `m` to the text's own space, is stroked there and is
/// mapped again. `sa` is the scaler's remaining matrix, as for `glyph_coverage_affine`.
pub fn glyph_framed(
    scaler: &ScalerFont,
    synthetic_italic: bool,
    glyph: u32,
    sa: [f32; 4],
    (gx, gy): (f32, f32),
    pen: &Pen,
    m: [f32; 4],
) -> Option<(IntRect, Vec<u8>)> {
    use crate::paint2::matrix::Matrix;
    let outline = scaler.outline(harfrust::GlyphId::new(glyph))?;
    let skew = if synthetic_italic { 0.25 } else { 0. };
    let mut sink = PathSink(Path::new(FillRule::Winding), skew);
    let _ = outline.draw(DrawMemory::Scratch, &mut sink);
    let mut path = sink.0;
    for p in &mut path.pts {
        (p.x, p.y) = (p.x * sa[0] + p.y * sa[1], p.x * sa[2] + p.y * sa[3]);
    }
    let path = path.translated(gx, gy);
    let frame = |p: &Path| match pen {
        Pen::Stroke(s) => crate::paint2::stroke::stroke(p, s, 1.),
        Pen::Bold(width) => embolden(p, *width),
    };
    let path = if m == [1., 0., 0., 1.] {
        frame(&path)
    } else {
        let dev = Matrix([m[0], m[1], 0., m[2], m[3], 0., 0., 0., 1.]);
        let local = crate::svg::path::transformed(&path, &dev.invert()?);
        crate::svg::path::transformed(&frame(&local), &dev)
    };
    let b = path.bounds()?;
    let (l, t) = (b.left.floor(), b.top.floor());
    let (dx, dy) = (l as i32, t as i32);
    let big = IntRect::new(-4096, -4096, 4096, 4096);
    let (r, cov) = fill_path_coverage(&path.translated(-l, -t), big)?;
    Some((
        IntRect::new(r.left + dx, r.top + dy, r.right + dx, r.bottom + dy),
        cov,
    ))
}

/// A glyph Skia draws as a path (SkStrikeSpec::ShouldDrawAsPath: past 256 px): the unhinted
/// outline at kCanonicalTextSizeForPaths (64), concatenated with scale(size / 64) and the
/// glyph's unrounded origin.
pub fn glyph_path(
    font: &skrifa::Font,
    synthetic_italic: bool,
    glyph: u32,
    size: f32,
    ox: f32,
    oy: f32,
) -> Option<Path> {
    let scaler = ScalerFont::unhinted(font.clone(), Some(64.));
    let outline = scaler.outline(harfrust::GlyphId::new(glyph))?;
    let skew = if synthetic_italic { -0.25 } else { 0.0 };
    let mut sink = PathSink(Path::new(FillRule::Winding), -skew);
    let _ = outline.draw(DrawMemory::Scratch, &mut sink);
    let mut path = sink.0;
    let scale = size / 64.;
    for p in &mut path.pts {
        p.x = p.x * scale + ox;
        p.y = p.y * scale + oy;
    }
    Some(path)
}

/// One contour of a path as its own path.
fn contours(path: &Path) -> Vec<Path> {
    use crate::raster::Verb;
    let mut out: Vec<Path> = Vec::new();
    let (mut pi, mut wi) = (0usize, 0usize);
    for v in &path.verbs {
        let p = &path.pts;
        match v {
            Verb::Move => {
                let mut c = Path::new(path.fill);
                c.move_to(p[pi].x, p[pi].y);
                out.push(c);
                pi += 1;
            }
            Verb::Line => {
                out.last_mut().unwrap().line_to(p[pi].x, p[pi].y);
                pi += 1;
            }
            Verb::Quad => {
                out.last_mut()
                    .unwrap()
                    .quad_to(p[pi].x, p[pi].y, p[pi + 1].x, p[pi + 1].y);
                pi += 2;
            }
            Verb::Conic => {
                out.last_mut().unwrap().conic_to(
                    p[pi].x,
                    p[pi].y,
                    p[pi + 1].x,
                    p[pi + 1].y,
                    path.weights[wi],
                );
                pi += 2;
                wi += 1;
            }
            Verb::Cubic => {
                out.last_mut().unwrap().cubic_to(
                    p[pi].x,
                    p[pi].y,
                    p[pi + 1].x,
                    p[pi + 1].y,
                    p[pi + 2].x,
                    p[pi + 2].y,
                );
                pi += 3;
            }
            Verb::Close => {
                out.last_mut().unwrap().close();
            }
        }
    }
    out
}

/// SkPath::reverseAddPath of one contour: from its last point back to its start.
fn reversed(c: &Path) -> Path {
    use crate::raster::Verb;
    let mut out = Path::new(c.fill);
    let p = &c.pts;
    let Some(last) = p.last() else { return out };
    out.move_to(last.x, last.y);
    let mut pi = p.len() - 1;
    let mut wi = c.weights.len();
    for v in c.verbs.iter().rev() {
        match v {
            Verb::Line => {
                pi -= 1;
                out.line_to(p[pi].x, p[pi].y);
            }
            Verb::Quad => {
                out.quad_to(p[pi - 1].x, p[pi - 1].y, p[pi - 2].x, p[pi - 2].y);
                pi -= 2;
            }
            Verb::Conic => {
                wi -= 1;
                out.conic_to(
                    p[pi - 1].x,
                    p[pi - 1].y,
                    p[pi - 2].x,
                    p[pi - 2].y,
                    c.weights[wi],
                );
                pi -= 2;
            }
            Verb::Cubic => {
                out.cubic_to(
                    p[pi - 1].x,
                    p[pi - 1].y,
                    p[pi - 2].x,
                    p[pi - 2].y,
                    p[pi - 3].x,
                    p[pi - 3].y,
                );
                pi -= 3;
            }
            Verb::Move | Verb::Close => {}
        }
    }
    if c.verbs.last() == Some(&crate::raster::Verb::Close) {
        out.close();
    }
    out
}

/// Twice the signed area of a contour's polygon (positive: clockwise with y down).
fn signed_area(c: &Path) -> f32 {
    let p = &c.pts;
    (0..p.len())
        .map(|i| {
            let (a, b) = (p[i], p[(i + 1) % p.len()]);
            a.x * b.y - b.x * a.y
        })
        .sum()
}

/// A single closed contour of four axis-aligned lines (SkPath::isRect).
fn as_rect(path: &Path) -> Option<crate::raster::Rect> {
    use crate::raster::Verb;
    let lines = path.verbs.iter().filter(|v| **v == Verb::Line).count();
    if path.verbs.first() != Some(&Verb::Move)
        || path.verbs.last() != Some(&Verb::Close)
        || !(3..=4).contains(&lines)
        || !path.is_line_only()
    {
        return None;
    }
    let mut pts: Vec<_> = path.pts.clone();
    if pts.len() == 5 && pts[4] == pts[0] {
        pts.pop();
    }
    if pts.len() != 4 {
        return None;
    }
    for i in 0..4 {
        let (a, b) = (pts[i], pts[(i + 1) % 4]);
        if a.x != b.x && a.y != b.y {
            return None;
        }
    }
    let b = path.bounds()?;
    (b.right > b.left && b.bottom > b.top).then_some(b)
}

/// SkPath::isConvex for one closed line-only contour: every turn the same way.
fn convex_lines(path: &Path) -> bool {
    use crate::raster::Verb;
    if path.verbs.iter().filter(|v| **v == Verb::Move).count() != 1
        || path.verbs.last() != Some(&Verb::Close)
        || !path.is_line_only()
    {
        return false;
    }
    let p = &path.pts;
    let n = p.len();
    let mut sign = 0f32;
    for i in 0..n {
        let (a, b, c) = (p[i], p[(i + 1) % n], p[(i + 2) % n]);
        let cross = (b.x - a.x) * (c.y - b.y) - (b.y - a.y) * (c.x - b.x);
        if cross != 0. {
            if sign != 0. && cross.signum() != sign {
                return false;
            }
            sign = cross.signum();
        }
    }
    true
}

/// SkStrokeRec::applyToPath with kStrokeAndFill_Style (useStrokeForFakeBold's frame and
/// fill: miter joins, the default miter limit 4, resScale 1): a closed rect outsets
/// (strokeRect); a convex line-only contour keeps only the larger of its offsets
/// (ignoreCenter); otherwise the stroke plus the source, reversed when its first
/// direction is counter-clockwise.
fn embolden(path: &Path, width: f32) -> Path {
    use crate::paint2::stroke::{Join, stroke_path};
    let radius = width / 2.;
    if let Some(r) = as_rect(path) {
        let mut out = Path::new(FillRule::Winding);
        let (l, t, rt, b) = (
            r.left - radius,
            r.top - radius,
            r.right + radius,
            r.bottom + radius,
        );
        if signed_area(path) >= 0. {
            out.move_to(l, t)
                .line_to(rt, t)
                .line_to(rt, b)
                .line_to(l, b)
                .close();
        } else {
            out.move_to(l, t)
                .line_to(l, b)
                .line_to(rt, b)
                .line_to(rt, t)
                .close();
        }
        return out;
    }
    let mut out = stroke_path(path, width, Join::Miter, 4., 1.);
    if convex_lines(path) {
        let cs = contours(&out);
        if cs.len() == 2 {
            let (o, i) = (cs[0].bounds(), cs[1].bounds());
            let keep = match (o, i) {
                (Some(o), Some(i))
                    if i.left <= o.left
                        && i.top <= o.top
                        && i.right >= o.right
                        && i.bottom >= o.bottom =>
                {
                    1
                }
                _ => 0,
            };
            return cs[keep].clone();
        }
        return out;
    }
    // SkPathPriv::ComputeFirstDirection: the contour holding the topmost point
    let cs = contours(path);
    let top = cs
        .iter()
        .enumerate()
        .filter_map(|(k, c)| c.bounds().map(|b| (k, b.top)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|t| t.0);
    let ccw = top.is_some_and(|k| signed_area(&cs[k]) < 0.);
    for c in &cs {
        let c = if ccw { reversed(c) } else { c.clone() };
        out.pts.extend_from_slice(&c.pts);
        out.verbs.extend_from_slice(&c.verbs);
        out.weights.extend_from_slice(&c.weights);
    }
    out
}

/// The synthetic-bold stroke width at a text size (kStdFakeBoldInterpKeys/Values).
pub fn fake_bold_width(size: f32) -> f32 {
    let scale = if size <= 9. {
        1. / 24.
    } else if size >= 36. {
        1. / 32.
    } else {
        1. / 24. + (size - 9.) / 27. * (1. / 32. - 1. / 24.)
    };
    size * scale
}

/// SkGlyph::ensureIntercepts: the leftmost and rightmost x where `path` lies in the band
/// `top..=bottom` (y down), or None when it misses the band. Curves are flattened.
pub fn intercept(path: &Path, top: f32, bottom: f32) -> Option<(f32, f32)> {
    use crate::raster::Verb;
    let b = path.bounds()?;
    if b.bottom < top || bottom < b.top {
        return None;
    }
    if b.top >= top && b.bottom <= bottom {
        return Some((b.left, b.right));
    }
    let (mut lo, mut hi) = (f32::MAX, f32::MIN);
    let mut seg = |a: Point, c: Point| {
        // the part of segment a-c inside the band
        if a == c {
            return;
        }
        let (y0, y1) = (a.y.min(c.y), a.y.max(c.y));
        if y1 < top || y0 > bottom {
            return;
        }
        let at = |y: f32| {
            if c.y == a.y {
                a.x
            } else {
                a.x + (c.x - a.x) * (y - a.y) / (c.y - a.y)
            }
        };
        let (ya, yb) = (y0.max(top), y1.min(bottom));
        for x in [at(ya), at(yb)] {
            lo = lo.min(x);
            hi = hi.max(x);
        }
    };
    let p = &path.pts;
    let (mut pi, mut wi) = (0usize, 0usize);
    let (mut cur, mut start) = (Point { x: 0., y: 0. }, Point { x: 0., y: 0. });
    const N: usize = 16;
    for v in &path.verbs {
        match v {
            Verb::Move => {
                // an open contour closes for filling
                seg(cur, start);
                cur = p[pi];
                start = cur;
                pi += 1;
            }
            Verb::Line => {
                seg(cur, p[pi]);
                cur = p[pi];
                pi += 1;
            }
            Verb::Quad | Verb::Conic => {
                let (c, e) = (p[pi], p[pi + 1]);
                let w = if *v == Verb::Conic {
                    path.weights[wi]
                } else {
                    1.
                };
                let mut prev = cur;
                for k in 1..=N {
                    let t = k as f32 / N as f32;
                    let (a, bb, cc) = ((1. - t) * (1. - t), 2. * t * (1. - t) * w, t * t);
                    let d = a + bb + cc;
                    let q = Point {
                        x: (a * cur.x + bb * c.x + cc * e.x) / d,
                        y: (a * cur.y + bb * c.y + cc * e.y) / d,
                    };
                    seg(prev, q);
                    prev = q;
                }
                cur = e;
                pi += 2;
                if *v == Verb::Conic {
                    wi += 1;
                }
            }
            Verb::Cubic => {
                let (c1, c2, e) = (p[pi], p[pi + 1], p[pi + 2]);
                let mut prev = cur;
                for k in 1..=N {
                    let t = k as f32 / N as f32;
                    let u = 1. - t;
                    let (a, bb, cc, dd) = (u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t);
                    let q = Point {
                        x: a * cur.x + bb * c1.x + cc * c2.x + dd * e.x,
                        y: a * cur.y + bb * c1.y + cc * c2.y + dd * e.y,
                    };
                    seg(prev, q);
                    prev = q;
                }
                cur = e;
                pi += 3;
            }
            Verb::Close => {
                seg(cur, start);
                cur = start;
            }
        }
    }
    seg(cur, start);
    (lo < hi).then_some((lo, hi))
}
