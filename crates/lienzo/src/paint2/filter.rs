//! CSS filters and text-shadow as Chrome 156 runs them in software: an SkImageFilter on a
//! saveLayer (cc SaveLayerOp with a PaintFilter).
//!
//! - drop-shadow(): SkImageFilters::DropShadow = Merge(MatrixTransform(offset,
//!   ColorFilter(Blend(color, SrcIn), Blur(σ))), input). The blur is SkBlurEngine's raster
//!   8888 algorithm with decal tiling: an X pass into a buffer outset by the Y radius, then an
//!   in-place Y pass, each the three-box approximation (ThreeBoxApproxPass) with
//!   ScaledDividerU32 rounding, results cast to bytes between passes.
//! - The color filter is deferred onto the blurred FilterResult and runs when Merge draws it:
//!   a sprite through SkRasterPipelineBlitter in lowp (8-bit uniform_color, srcin with
//!   div255_accurate). The input is drawn after it with Sprite_D32_S32 (S32A_Opaque), and the
//!   merged image restores as a sprite too.
//! - Each cc tile filters its own layer: SkCanvas sizes the source layer as the content
//!   bounds intersected with the filter's input bounds for the tile's clip (per leaf, then
//!   Merge's union), pads it by one transparent pixel, and the content is rasterized relative
//!   to that origin and clip — which AAA's coverage depends on.

use super::blend;
use super::effects::Graph;
use super::gradient::to_unorm;
use super::image::Bitmap;
use super::{Color, DrawOp};
use crate::raster::{IntRect, Rect};

/// The drop-shadow color as lowp's uniform_color holds it, [a, r, g, b]: cc hands Skia an
/// 8-bit SkColor (DropShadowPaintFilter: color_.toSkColor()), SkBlendModeColorFilter
/// premultiplies its float form, and appendConstantColor stores (v·255 + 0.5) as an integer.
pub fn shadow_color_u8(color: Color) -> [u32; 4] {
    let sk = color.sk();
    let a = (sk >> 24) as f32 * (1. / 255.);
    let q = |v: f32| (v * 255. + 0.5) as u32;
    [
        q(a),
        q(((sk >> 16) & 255) as f32 * (1. / 255.) * a),
        q(((sk >> 8) & 255) as f32 * (1. / 255.) * a),
        q((sk & 255) as f32 * (1. / 255.) * a),
    ]
}

/// lowp div255_accurate (x86): (v + 128 + ((v + 128) >> 8)) >> 8, exact rounding of v / 255.
pub fn div255_accurate(v: u32) -> u32 {
    let v = v + 128;
    (v + (v >> 8)) >> 8
}

/// SkBlurEngine::BoxBlurWindow
pub fn box_window(sigma: f32) -> i32 {
    let sigma = clamp_sigma(sigma);
    ((sigma * 3. * (2. * std::f32::consts::PI).sqrt() / 4. + 0.5).floor() as i32).max(1)
}

/// The largest blur sigma lienzo runs (Skia's kMaxBlurSigma). Past it Skia rescales the
/// image rather than widen the kernel, and the result is close to flat anyway; the cap
/// keeps the blur's buffers, which grow with 3σ on every side, bounded.
pub const MAX_SIGMA: f32 = 532.;

/// A blur sigma from CSS as the blur runs it: NaN and negative as none, capped.
pub fn clamp_sigma(sigma: f32) -> f32 {
    if sigma.is_nan() {
        0.
    } else {
        sigma.clamp(0., MAX_SIGMA)
    }
}

/// SkBlurEngine::SigmaToRadius
pub fn sigma_radius(sigma: f32) -> i32 {
    let sigma = clamp_sigma(sigma);
    if sigma <= 0.03 {
        0
    } else {
        (3. * sigma).ceil() as i32
    }
}

/// ThreeBoxApproxPass for one channel along one line.
struct ThreeBox {
    window: usize,
    border: i32,
    factor: u64,
    shift: u32,
    half: u32,
}

impl ThreeBox {
    fn new(sigma: f32) -> ThreeBox {
        let w = box_window(sigma) as usize;
        let odd = w & 1 == 1;
        let border = if odd {
            3 * ((w as i32 - 1) / 2)
        } else {
            3 * (w as i32 / 2) - 1
        };
        let (w2, w3) = (w * w, w * w * w);
        let div = if odd { w3 } else { w3 + w2 } as u64;
        // skvx::ScaledDividerU32: round(2^32 / divisor), half = (divisor + 1) / 2. Skia
        // stops at a window of 254; past it 32 bits round full coverage up to 256
        let shift = if w < 255 { 32 } else { 52 };
        let factor = ((1. / div as f64) * (1u64 << shift) as f64).round() as u64;
        ThreeBox {
            window: w,
            border,
            factor,
            shift,
            half: ((div + 1) >> 1) as u32,
        }
    }

    /// Pass::blur: `src` holds the line at positions [src_left, src_left + len) of the output
    /// line [0, dst_len); zeros elsewhere.
    fn line(&self, src: &[u8], src_left: i32, dst: &mut [u8]) {
        let n = self.window - 1;
        let sizes = [n, n, if self.window & 1 == 1 { n } else { n + 1 }];
        let mut bufs = [
            vec![0u32; sizes[0]],
            vec![0u32; sizes[1]],
            vec![0u32; sizes[2]],
        ];
        let mut cur = [0usize; 3];
        // s2 reaches 255·window³, past u32 from a window of 255 (sigma 136) on
        let (mut s0, mut s1, mut s2) = (0u32, 0u32, self.half as u64);
        let dst_len = dst.len() as i32;
        dst.iter_mut().for_each(|v| *v = 0);
        let start = src_left.min(-self.border).min(0);
        // output d is produced after feeding input position d + border
        for pos in start..dst_len + self.border {
            let i = pos - src_left;
            let lead = if i >= 0 && (i as usize) < src.len() {
                src[i as usize] as u32
            } else {
                0
            };
            s0 = s0.wrapping_add(lead);
            s1 = s1.wrapping_add(s0);
            s2 = s2.wrapping_add(s1 as u64);
            let out = ((s2 * self.factor) >> self.shift) as u8;
            s2 = s2.wrapping_sub(bufs[2][cur[2]] as u64);
            bufs[2][cur[2]] = s1;
            cur[2] = if cur[2] + 1 < sizes[2] { cur[2] + 1 } else { 0 };
            s1 = s1.wrapping_sub(bufs[1][cur[1]]);
            bufs[1][cur[1]] = s0;
            cur[1] = if cur[1] + 1 < sizes[1] { cur[1] + 1 } else { 0 };
            s0 = s0.wrapping_sub(bufs[0][cur[0]]);
            bufs[0][cur[0]] = lead;
            cur[0] = if cur[0] + 1 < sizes[0] { cur[0] + 1 } else { 0 };
            let d = pos - self.border;
            if d >= 0 && d < dst_len {
                dst[d as usize] = out;
            }
        }
    }
}

/// Raster8888BlurAlgorithm with decal tiling over `src` (premultiplied, at `bounds`), a
/// sigma for each axis: the blurred image over `bounds` outset by the 3σ radii.
///
/// Chrome defines SK_AVOID_SLOW_RASTER_PIPELINE_BLURS, so small sigmas skip GaussianPass and
/// also take the three-box passes; a window of 1 is the identity (eval_blur_passes copies
/// the source), and sigma ≤ 0.03 is no blur at all (SkBlurImageFilter::mapSigma).
pub fn blur_8888(src: &Bitmap, bounds: IntRect, (sx, sy): (f32, f32)) -> Option<(IntRect, Bitmap)> {
    let (rx, ry) = (sigma_radius(sx), sigma_radius(sy));
    if rx == 0 && ry == 0 {
        return Some((bounds, src.clone()));
    }
    let out = IntRect::new(
        bounds.left - rx,
        bounds.top - ry,
        bounds.right + rx,
        bounds.bottom + ry,
    );
    let (ow, oh) = (out.width(), out.height());
    let (sw, sh) = (src.width, src.height);
    let mut res = Bitmap::new(ow, oh);
    let pass = |sigma: f32| {
        (sigma_radius(sigma) > 0 && box_window(sigma) > 1).then(|| ThreeBox::new(sigma))
    };
    let (across, down) = (pass(sx), pass(sy));
    if across.is_none() && down.is_none() {
        for y in 0..sh {
            let d = ((y + bounds.top - out.top) * ow + bounds.left - out.left) as usize;
            res.px[d..d + sw as usize]
                .copy_from_slice(&src.px[(y * sw) as usize..((y + 1) * sw) as usize]);
        }
        return Some((out, res));
    }
    for sh_bits in [0u32, 8, 16, 24] {
        // X pass over the source rows (the rows outside stay zero)
        let mut tmp = vec![0u8; crate::raster::raster_len(ow, oh)];
        let mut line = vec![0u8; sw as usize];
        let left = bounds.left - out.left;
        for y in 0..sh {
            for x in 0..sw {
                line[x as usize] = (src.px[(y * sw + x) as usize] >> sh_bits) as u8;
            }
            let row = ((y + bounds.top - out.top) * ow) as usize;
            let row = &mut tmp[row..row + ow as usize];
            match &across {
                Some(p) => p.line(&line, left, row),
                None => row[left as usize..(left + sw) as usize].copy_from_slice(&line),
            }
        }
        // Y pass over every column of the buffer
        let mut col = vec![0u8; oh as usize];
        let mut dcol = vec![0u8; oh as usize];
        for x in 0..ow {
            for y in 0..oh {
                col[y as usize] = tmp[(y * ow + x) as usize];
            }
            match &down {
                Some(p) => p.line(&col, 0, &mut dcol),
                None => dcol.copy_from_slice(&col),
            }
            for y in 0..oh {
                res.px[(y * ow + x) as usize] |= (dcol[y as usize] as u32) << sh_bits;
            }
        }
    }
    Some((out, res))
}

/// skif LayerSpace<SkMatrix>::inverseMapRect for a translate: in doubles, rounded out
/// with a 1e-3 tolerance.
pub fn inverse_translate(r: IntRect, dx: f32, dy: f32) -> IntRect {
    const EPS: f64 = 1e-3f32 as f64;
    let (dx, dy) = (dx as f64, dy as f64);
    IntRect::new(
        ((r.left as f64 - dx) + EPS).floor() as i32,
        ((r.top as f64 - dy) + EPS).floor() as i32,
        ((r.right as f64 - dx) - EPS).ceil() as i32,
        ((r.bottom as f64 - dy) - EPS).ceil() as i32,
    )
}

/// What a filter layer does to its content.
#[derive(Clone, Debug)]
pub enum Kind {
    /// drop-shadow(dx dy blur color); `only` draws just the shadow. Blink floors the
    /// offsets (FilterEffectBuilder: gfx::ToFlooredVector2d), so they reach cc as integers.
    DropShadow {
        dx: f32,
        dy: f32,
        sigma: f32,
        color: Color,
        only: bool,
    },
    /// Color matrices (cc RenderSurfaceFilters: brightness, invert, opacity, contrast, …)
    /// in application order; SkImageFilters::ColorFilter composes adjacent ones into one
    /// SkColorFilterImageFilter, deferred until the layer restores.
    ColorMatrix(Vec<[f32; 20]>),
    /// An SVG feGaussianBlur on SourceGraphic: the blur at the device sigma, cropped to the
    /// filter region (absolute device pixels).
    Blur { sigma: f32, crop: Rect },
    /// Anything else an SVG `<filter>` or a chain of CSS functions asks for.
    Graph(std::sync::Arc<Graph>),
}

impl Kind {
    /// GetSaturateMatrix
    pub fn saturate(v: f32) -> [f32; 20] {
        let mut m = [0.; 20];
        (m[0], m[1]) = (0.213 + 0.787 * v, 0.715 - 0.715 * v);
        (m[5], m[6]) = (0.213 - 0.213 * v, 0.715 + 0.285 * v);
        (m[10], m[11]) = (0.213 - 0.213 * v, 0.715 - 0.715 * v);
        Kind::closed(m)
    }

    /// GetGrayscaleMatrix
    pub fn grayscale(v: f32) -> [f32; 20] {
        let v = 1. - v.min(1.);
        let mut m = [0.; 20];
        (m[0], m[1]) = (0.2126 + 0.7874 * v, 0.7152 - 0.7152 * v);
        (m[5], m[6]) = (0.2126 - 0.2126 * v, 0.7152 + 0.2848 * v);
        (m[10], m[11]) = (0.2126 - 0.2126 * v, 0.7152 - 0.7152 * v);
        Kind::closed(m)
    }

    /// The blue column that makes each row of a gray-preserving matrix add up to 1.
    fn closed(mut m: [f32; 20]) -> [f32; 20] {
        for r in [0, 5, 10] {
            m[r + 2] = 1. - (m[r] + m[r + 1]);
        }
        m[18] = 1.;
        m
    }

    /// GetSepiaMatrix
    pub fn sepia(v: f32) -> [f32; 20] {
        let v = 1. - v.min(1.);
        let mut m = [0.; 20];
        (m[0], m[1], m[2]) = (0.393 + 0.607 * v, 0.769 - 0.769 * v, 0.189 - 0.189 * v);
        (m[5], m[6], m[7]) = (0.349 - 0.349 * v, 0.686 + 0.314 * v, 0.168 - 0.168 * v);
        (m[10], m[11], m[12]) = (0.272 - 0.272 * v, 0.534 - 0.534 * v, 0.131 + 0.869 * v);
        m[18] = 1.;
        m
    }

    /// GetHueRotateMatrix
    pub fn hue_rotate(degrees: f32) -> [f32; 20] {
        let (s, c) = (degrees * std::f32::consts::PI / 180.).sin_cos();
        let mut m = [0.; 20];
        m[0] = 0.213 + c * 0.787 - s * 0.213;
        m[1] = 0.715 - c * 0.715 - s * 0.715;
        m[2] = 0.072 - c * 0.072 + s * 0.928;
        m[5] = 0.213 - c * 0.213 + s * 0.143;
        m[6] = 0.715 + c * 0.285 + s * 0.140;
        m[7] = 0.072 - c * 0.072 - s * 0.283;
        m[10] = 0.213 - c * 0.213 - s * 0.787;
        m[11] = 0.715 - c * 0.715 + s * 0.715;
        m[12] = 0.072 + c * 0.928 + s * 0.072;
        m[18] = 1.;
        m
    }

    /// GetBrightnessMatrix
    pub fn brightness(v: f32) -> [f32; 20] {
        let mut m = [0.; 20];
        (m[0], m[6], m[12], m[18]) = (v, v, v, 1.);
        m
    }

    /// GetContrastMatrix
    pub fn contrast(v: f32) -> [f32; 20] {
        let mut m = [0.; 20];
        (m[0], m[6], m[12], m[18]) = (v, v, v, 1.);
        let t = -0.5 * v + 0.5;
        (m[4], m[9], m[14]) = (t, t, t);
        m
    }

    /// GetInvertMatrix
    pub fn invert(v: f32) -> [f32; 20] {
        let mut m = [0.; 20];
        let d = 1. - 2. * v;
        (m[0], m[6], m[12], m[18]) = (d, d, d, 1.);
        (m[4], m[9], m[14]) = (v, v, v);
        m
    }

    /// GetOpacityMatrix
    pub fn opacity(v: f32) -> [f32; 20] {
        let mut m = [0.; 20];
        (m[0], m[6], m[12], m[18]) = (1., 1., 1., v);
        m
    }
}

/// SkMatrixColorFilter::appendStages, highp: unpremul unless the input is known opaque,
/// matrix_4x5 as nested FMAs, clamp_01, premul unless alpha stays opaque. A composed filter
/// runs the inner one first; its output counts as opaque only if the input was and the
/// inner matrix leaves alpha alone.
pub fn color_matrices(ms: &[[f32; 20]], mut px: [f32; 4], mut opaque: bool) -> [f32; 4] {
    for m in ms {
        let alpha_unchanged =
            m[15] == 0. && m[16] == 0. && m[17] == 0. && m[18] == 1. && m[19] == 0.;
        let [mut r, mut g, mut b, a] = px;
        if !opaque {
            // 1/a where finite, else 0
            let inv = 1. / a;
            let sc = if inv < f32::INFINITY { inv } else { 0. };
            (r, g, b) = (r * sc, g * sc, b * sc);
        }
        let row = |i: usize| {
            r.mul_add(
                m[i],
                g.mul_add(m[i + 1], b.mul_add(m[i + 2], a.mul_add(m[i + 3], m[i + 4]))),
            )
        };
        let out = [row(0), row(5), row(10), row(15)].map(|v| v.max(0.).min(1.));
        let stays = opaque && alpha_unchanged;
        px = if stays {
            out
        } else {
            [out[0] * out[3], out[1] * out[3], out[2] * out[3], out[3]]
        };
        opaque = stays;
    }
    px
}

/// saveLayer(filter) + content + restore.
#[derive(Clone, Debug)]
pub struct FilterOp {
    pub kind: Kind,
    /// the content's visual bounds (the SaveLayerOp's bounds)
    pub bounds: Rect,
    pub content: Vec<DrawOp>,
    /// the op in its layer's space under a CTM that isn't a translate, shared by the tiles
    pub(super) mapped: std::sync::OnceLock<Box<Mapped>>,
}

/// skif::Mapping::decomposeCTM without the translate: the op in the layer's space, and the
/// 2×2 [sx, kx, ky, sy] that takes the layer to the device when it isn't device space.
#[derive(Clone, Debug)]
pub(super) struct Mapped {
    pub op: FilterOp,
    pub rest: Option<[f32; 4]>,
}

impl FilterOp {
    pub fn new(kind: Kind, bounds: Rect, content: Vec<DrawOp>) -> FilterOp {
        FilterOp {
            kind,
            bounds,
            content,
            mapped: Default::default(),
        }
    }

    /// The op under a CTM whose 2×2 is `lin`. Color filters take any CTM as the layer's
    /// matrix; blurs and shadows only a scale, the content drawing scaled into the layer
    /// and the filter's offsets, sigmas and crop mapped by it. What is left of the CTM (a
    /// rotation or skew) draws the filtered layer.
    pub(super) fn under(&self, lin: [f32; 4]) -> Mapped {
        let [sx, kx, ky, sy] = lin;
        let straight = kx == 0. && ky == 0.;
        let whole = match self.kind {
            Kind::ColorMatrix(_) => true,
            // a graph maps by a uniform positive scale only
            Kind::Graph(_) => straight && sx == sy && sx > 0.,
            _ => straight,
        };
        if whole {
            return Mapped {
                op: self.mapped_by(lin),
                rest: None,
            };
        }
        // SkMatrix::decomposeScale
        let (mut w, mut h) = ((sx * sx + ky * ky).sqrt(), (kx * kx + sy * sy).sqrt());
        if w == 0. || h == 0. {
            (w, h) = (1., 1.);
        }
        if matches!(self.kind, Kind::Graph(_)) {
            (w, h) = ((w * h).sqrt(), (w * h).sqrt());
        }
        Mapped {
            op: self.mapped_by([w, 0., 0., h]),
            rest: Some([sx / w, kx / h, ky / w, sy / h]),
        }
    }

    fn mapped_by(&self, lin: [f32; 4]) -> FilterOp {
        let m = super::matrix::Matrix::affine(lin, 0., 0.);
        let map = |r: &Rect| super::map_corners(&m, r);
        let kind = match &self.kind {
            Kind::DropShadow {
                dx,
                dy,
                sigma,
                color,
                only,
            } => Kind::DropShadow {
                dx: dx * lin[0],
                dy: dy * lin[3],
                sigma: m.map_radius(*sigma),
                color: *color,
                only: *only,
            },
            Kind::ColorMatrix(m) => Kind::ColorMatrix(m.clone()),
            Kind::Blur { sigma, crop } => Kind::Blur {
                sigma: m.map_radius(*sigma),
                crop: map(crop),
            },
            Kind::Graph(g) => Kind::Graph(std::sync::Arc::new(g.scaled_by(lin[0]))),
        };
        FilterOp::new(
            kind,
            map(&self.bounds),
            vec![DrawOp::Transform(m, self.content.clone())],
        )
    }

    /// cc FilterOperations::MapRect: what Blink propagates to the parent effect's
    /// SaveLayer bounds. A drop-shadow adds the content outset by 3σ and moved by the
    /// (floored) offset, rounded out; color matrices keep the rect.
    pub fn output_rect(&self) -> Rect {
        let r = self.bounds;
        match &self.kind {
            Kind::DropShadow {
                dx,
                dy,
                sigma,
                only,
                ..
            } => {
                let e = 3. * sigma;
                let (dx, dy) = (dx.floor(), dy.floor());
                let sh = Rect {
                    left: r.left - e + dx,
                    top: r.top - e + dy,
                    right: r.right + e + dx,
                    bottom: r.bottom + e + dy,
                };
                let u = if *only {
                    sh
                } else {
                    Rect {
                        left: sh.left.min(r.left),
                        top: sh.top.min(r.top),
                        right: sh.right.max(r.right),
                        bottom: sh.bottom.max(r.bottom),
                    }
                };
                Rect {
                    left: u.left.floor(),
                    top: u.top.floor(),
                    right: u.right.ceil(),
                    bottom: u.bottom.ceil(),
                }
            }
            Kind::ColorMatrix(_) => r,
            Kind::Graph(g) => g.output_rect(&r),
            Kind::Blur { sigma, crop } => {
                let e = 3. * sigma;
                let o = Rect {
                    left: (r.left - e).max(crop.left),
                    top: (r.top - e).max(crop.top),
                    right: (r.right + e).min(crop.right),
                    bottom: (r.bottom + e).min(crop.bottom),
                };
                Rect {
                    left: o.left.floor(),
                    top: o.top.floor(),
                    right: o.right.ceil(),
                    bottom: o.bottom.ceil(),
                }
            }
        }
    }

    /// SkImageFilter_Base::getInputBounds: the source pixels the filter reads to produce
    /// `desired`, each leaf intersected with the content bounds (getChildInputLayerBounds)
    /// before Merge takes the union. All in absolute pixels.
    fn input_bounds(&self, desired: IntRect, content: IntRect) -> Option<IntRect> {
        match &self.kind {
            Kind::DropShadow {
                dx,
                dy,
                sigma,
                only,
                ..
            } => {
                // MatrixTransform (kLinear): the inverse-mapped rect plus one pixel for the
                // bilerp kernel, even for integer offsets; then the blur's ceil(3σ) outset.
                let r = sigma_radius(*sigma);
                let t = inverse_translate(desired, dx.floor(), dy.floor());
                let sh = IntRect::new(
                    t.left - 1 - r,
                    t.top - 1 - r,
                    t.right + 1 + r,
                    t.bottom + 1 + r,
                )
                .intersect(&content);
                // Merge adds the source's own desired output
                let src = if *only {
                    None
                } else {
                    desired.intersect(&content)
                };
                match (sh, src) {
                    (Some(a), Some(b)) => Some(IntRect::new(
                        a.left.min(b.left),
                        a.top.min(b.top),
                        a.right.max(b.right),
                        a.bottom.max(b.bottom),
                    )),
                    (a, b) => a.or(b),
                }
            }
            Kind::ColorMatrix(_) => desired.intersect(&content),
            // `evaluate` asks the graph itself
            Kind::Graph(_) => None,
            Kind::Blur { sigma, .. } => {
                let r = sigma_radius(*sigma);
                IntRect::new(
                    desired.left - r,
                    desired.top - r,
                    desired.right + r,
                    desired.bottom + r,
                )
                .intersect(&content)
            }
        }
    }

    /// The filter's output for a canvas whose device clip is `desired` (absolute pixels).
    ///
    /// SkCanvas::internalSaveLayer sizes the source layer as the content bounds intersected
    /// with the filter's input bounds for the device clip (get_layer_mapping_and_bounds), so
    /// each cc tile gets its own layer; the layer is padded by one transparent pixel that a
    /// non-AA clip keeps empty. The content is rasterized relative to that padded origin, so
    /// path coordinates (and AAA's float rounding) depend on it.
    /// `frac` is the fractional part of the CTM's translate: the content and its bounds
    /// shift by it.
    pub(super) fn evaluate(
        &self,
        desired: IntRect,
        frac: (f32, f32),
        space: super::Space,
    ) -> Option<Vec<(IntRect, Bitmap)>> {
        let mv = |r: &Rect| Rect {
            left: r.left + frac.0,
            top: r.top + frac.1,
            right: r.right + frac.0,
            bottom: r.bottom + frac.1,
        };
        let content = super::round_out(&mv(&self.bounds));
        if let Kind::Graph(g) = &self.kind {
            let source = g
                .input_bounds(desired, frac)
                .and_then(|r| r.intersect(&content))
                .map(|b| (b, self.layer(b, frac, space)));
            return Some(vec![g.run(source, desired, frac)?]);
        }
        let b = self.input_bounds(desired, content)?;
        let layer = self.layer(b, frac, space);
        match &self.kind {
            Kind::DropShadow {
                dx,
                dy,
                sigma,
                color,
                only,
            } => {
                let (ob, blurred) = blur_8888(&layer, b, (*sigma, *sigma))?;
                let (ix, iy) = (dx.floor() as i32, dy.floor() as i32);
                let sb = IntRect::new(ob.left + ix, ob.top + iy, ob.right + ix, ob.bottom + iy);
                // Merge: one surface over the union of the shadow and the input
                let mb = if *only {
                    sb
                } else {
                    IntRect::new(
                        sb.left.min(b.left),
                        sb.top.min(b.top),
                        sb.right.max(b.right),
                        sb.bottom.max(b.bottom),
                    )
                };
                let mut out = Bitmap::new(mb.width(), mb.height());
                // Blend(color, SrcIn) in the lowp pipeline of the sprite blitter that merge()
                // draws the blurred image with: uniform_color holds the premultiplied color as
                // 8-bit values (premul·255 + 0.5, truncated), srcin is div255_accurate(s·da),
                // and the srcover onto the cleared surface keeps it.
                let c = shadow_color_u8(*color);
                for y in 0..ob.height() {
                    for x in 0..ob.width() {
                        let sa = blurred.px[(y * ob.width() + x) as usize] >> 24;
                        if sa == 0 {
                            continue;
                        }
                        let [al, r, g, bl] = c.map(|v| div255_accurate(v * sa));
                        let (px, py) = (x + sb.left - mb.left, y + sb.top - mb.top);
                        out.px[(py * mb.width() + px) as usize] = al << 24 | r << 16 | g << 8 | bl;
                    }
                }
                if !only {
                    // the input over the shadow as a sprite (S32A_Opaque)
                    for y in 0..b.height() {
                        for x in 0..b.width() {
                            let s = layer.px[(y * b.width() + x) as usize];
                            let i =
                                ((y + b.top - mb.top) * mb.width() + x + b.left - mb.left) as usize;
                            out.px[i] = blend::src_over(s, out.px[i]);
                        }
                    }
                }
                Some(vec![(mb, out)])
            }
            // the source as is: the deferred color filter runs in the restore's draw
            Kind::ColorMatrix(_) | Kind::Graph(_) => Some(vec![(b, layer)]),
            Kind::Blur { sigma, crop } => {
                let (ob, blurred) = blur_8888(&layer, b, (*sigma, *sigma))?;
                // the crop rect (the filter region), rounded out
                let crop = mv(crop);
                let c = IntRect::new(
                    crop.left.floor() as i32,
                    crop.top.floor() as i32,
                    crop.right.ceil() as i32,
                    crop.bottom.ceil() as i32,
                );
                let kb = ob.intersect(&c)?;
                let mut out = Bitmap::new(kb.width(), kb.height());
                for y in 0..kb.height() {
                    let src = ((y + kb.top - ob.top) * ob.width() + kb.left - ob.left) as usize;
                    let dst = (y * kb.width()) as usize;
                    out.px[dst..dst + kb.width() as usize]
                        .copy_from_slice(&blurred.px[src..src + kb.width() as usize]);
                }
                Some(vec![(kb, out)])
            }
        }
    }

    /// The content's pixels in `b`.
    fn layer(&self, b: IntRect, frac: (f32, f32), space: super::Space) -> Bitmap {
        let mut padded = Bitmap::new(b.width() + 2, b.height() + 2);
        let inner = IntRect::new(1, 1, b.width() + 1, b.height() + 1);
        super::raster_ops_clipped(
            &mut padded,
            b.left - 1,
            b.top - 1,
            frac,
            inner,
            &self.content,
            space,
        );
        let mut layer = Bitmap::new(b.width(), b.height());
        for y in 0..b.height() {
            let src = ((y + 1) * padded.width + 1) as usize;
            let dst = (y * b.width()) as usize;
            layer.px[dst..dst + b.width() as usize]
                .copy_from_slice(&padded.px[src..src + b.width() as usize]);
        }
        layer
    }

    /// The restore of one pixel of the filter's output `s` over `d`: a sprite. Plain
    /// outputs take Sprite_D32_S32 (S32A_Opaque); a deferred color filter puts the draw
    /// through SkRasterPipelineSpriteBlitter, in highp floats because matrix_4x5 has no
    /// lowp stage (load_8888, the filter, srcover, store_8888 rounding to nearest even).
    /// `cover`: the AA clip's coverage of the pixel, which S32A_Blend blends by below 255
    /// and the pipeline scales the filtered color by (scale_1_float).
    pub(super) fn restore(&self, s: u32, d: u32, cover: u32) -> u32 {
        match &self.kind {
            Kind::ColorMatrix(ms) => {
                let f = |v: u32, sh: u32| ((v >> sh) & 255) as f32 * (1. / 255.);
                let mut src = color_matrices(ms, [f(s, 16), f(s, 8), f(s, 0), f(s, 24)], false);
                if cover < 255 {
                    src = src.map(|v| v * (cover as f32 * (1. / 255.)));
                }
                let dst = [f(d, 16), f(d, 8), f(d, 0), f(d, 24)];
                let inv = 1. - src[3];
                let o = [0, 1, 2, 3].map(|i| to_unorm(dst[i].mul_add(inv, src[i])));
                o[3] << 24 | o[0] << 16 | o[1] << 8 | o[2]
            }
            _ if cover < 255 => blend::blend_argb32(s, d, cover),
            _ => blend::src_over(s, d),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_box_keeps_flat_regions() {
        let p = ThreeBox::new(4.);
        let src = vec![200u8; 64];
        let mut dst = vec![0u8; 64];
        p.line(&src, 0, &mut dst);
        assert_eq!(dst[32], 200);
        assert!(dst[0] < 200 && dst[0] > 0);
    }

    #[test]
    fn brightness_zero_invert_one_is_white_with_alpha() {
        let ms = [Kind::brightness(0.), Kind::invert(1.)];
        let out = color_matrices(&ms, [0.2, 0.1, 0.3, 0.5], false);
        assert_eq!(out, [0.5, 0.5, 0.5, 0.5]);
        // transparent black stays transparent (the filter doesn't flood the layer)
        assert_eq!(color_matrices(&ms, [0.; 4], false), [0.; 4]);
    }

    #[test]
    fn drop_shadow_output_rect_floors_offsets() {
        let r = Rect {
            left: 10.,
            top: 10.,
            right: 20.,
            bottom: 20.,
        };
        let k = Kind::DropShadow {
            dx: 1.5,
            dy: -2.5,
            sigma: 1.,
            color: Color::rgb(0, 0, 0),
            only: false,
        };
        let o = FilterOp::new(k, r, vec![]).output_rect();
        assert_eq!((o.left, o.top, o.right, o.bottom), (8., 4., 24., 20.));
    }

    #[test]
    fn div255_accurate_rounds() {
        for v in 0..=255 * 255 {
            assert_eq!(div255_accurate(v), (v as f64 / 255.).round() as u32);
        }
    }

    #[test]
    fn shadow_color_quantizes_premul() {
        // rgba(157,240,166,.18): alpha 46, premul 28.3 / 43.3 / 29.9
        assert_eq!(
            shadow_color_u8(Color::rgba(157, 240, 166, 0.18)),
            [46, 28, 43, 30]
        );
    }

    #[test]
    fn inverse_translate_rounds_out() {
        let r = IntRect::new(0, 0, 10, 10);
        assert_eq!(inverse_translate(r, 4., -6.), IntRect::new(-4, 6, 6, 16));
        assert_eq!(
            inverse_translate(r, 0.5, 0.0004),
            IntRect::new(-1, 0, 10, 10)
        );
    }

    #[test]
    fn window_and_radius() {
        assert_eq!(box_window(9.), 17);
        assert_eq!(sigma_radius(9.), 27);
        assert_eq!(sigma_radius(0.01), 0);
    }

    #[test]
    fn huge_sigmas_are_capped() {
        assert_eq!(sigma_radius(f32::INFINITY), sigma_radius(MAX_SIGMA));
        assert_eq!(sigma_radius(1e30), 1596);
        assert_eq!(sigma_radius(f32::NAN), 0);
        assert_eq!(box_window(f32::INFINITY), box_window(MAX_SIGMA));
    }

    #[test]
    fn a_wide_blur_of_an_opaque_line_does_not_wrap() {
        for sigma in [135., 136., 200., MAX_SIGMA] {
            let pass = ThreeBox::new(sigma);
            let w = pass.window;
            let mut out = vec![0u8; 8 * w];
            pass.line(&vec![255; 4 * w], 2 * w as i32, &mut out);
            assert_eq!(out[4 * w], 255, "sigma {sigma}: the middle stays opaque");
            let (left, right) = out.split_at(4 * w);
            assert!(left.is_sorted(), "sigma {sigma}: rises to the middle");
            assert!(
                right.is_sorted_by(|a, b| a >= b),
                "sigma {sigma}: falls from the middle"
            );
        }
    }
}
