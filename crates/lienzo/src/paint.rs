//! Painting the laid-out box tree into a tiny-skia pixmap.

use std::collections::HashMap;

use tiny_skia::{
    FillRule, FilterQuality, GradientStop, LinearGradient, Mask, Paint, Path, PathBuilder, Pattern,
    Pixmap, PixmapPaint, Point, RadialGradient, Rect, Shader, SpreadMode, Transform,
};

use crate::Resources;
use crate::layout::{Kind, Tree};
use crate::style::{Computed, Position};
use crate::text::Fonts;
use crate::value::{Color, Image, Len, Stop};

/// Width and height of an encoded raster or SVG image.
pub fn intrinsic_size(bytes: &[u8]) -> Option<(f32, f32)> {
    if let Ok(img) = image::load_from_memory(bytes) {
        return Some((img.width() as f32, img.height() as f32));
    }
    // the document's width/height, the viewBox ratio filling a missing one (100×100 when
    // neither says)
    let (w, h, ratio) = crate::svg::intrinsic(bytes);
    if w.is_none() && h.is_none() && ratio.is_none() {
        crate::svg::Document::parse(bytes)?;
    }
    let w = w.or_else(|| Some(h? * ratio?)).unwrap_or(100.);
    let h = h.or_else(|| Some(w / ratio?)).unwrap_or(100.);
    Some((w, h))
}

enum Decoded {
    Raster(Pixmap),
    /// an SVG document with its natural size
    Svg(crate::svg::Document, (f32, f32)),
}

/// An SVG document by lienzo's SVG painter: parsed with its natural size.
fn decode_svg(bytes: &[u8]) -> Option<Decoded> {
    let size = intrinsic_size(bytes)?;
    Some(Decoded::Svg(crate::svg::Document::parse(bytes)?, size))
}

/// The document's paint record played at `w`×`h` onto a transparent tiny-skia pixmap.
fn raster_svg(doc: &crate::svg::Document, w: f32, h: f32) -> Option<Pixmap> {
    let (lw, lh) = (w.ceil().max(1.) as u32, h.ceil().max(1.) as u32);
    if !crate::raster::raster_fits(lw as i64, lh as i64) {
        return None;
    }
    let mut pm = crate::paint2::Pixmap {
        width: lw as i32,
        height: lh as i32,
        data: vec![0; crate::raster::raster_len(lw as i32, lh as i32)],
    };
    let ops = doc.record(
        crate::raster::Rect {
            left: 0.,
            top: 0.,
            right: w,
            bottom: h,
        },
        (w, h),
        None,
    );
    crate::paint2::play(&mut pm, &ops);
    let mut out = Pixmap::new(lw, lh)?;
    for (d, &p) in out.pixels_mut().iter_mut().zip(&pm.data) {
        // N32 premultiplied (ARGB) → tiny-skia's premultiplied RGBA
        let c = |sh: u32| (p >> sh & 0xFF) as u8;
        *d = tiny_skia::PremultipliedColorU8::from_rgba(c(16), c(8), c(0), c(24))
            .unwrap_or(tiny_skia::PremultipliedColorU8::TRANSPARENT);
    }
    Some(out)
}

pub struct Painter<'a> {
    pub fonts: &'a mut Fonts,
    pub res: &'a dyn Resources,
    images: HashMap<String, Option<Decoded>>,
}

fn rrect(x: f32, y: f32, w: f32, h: f32, r: [f32; 4]) -> Option<Path> {
    if w <= 0. || h <= 0. {
        return None;
    }
    let max = (w.min(h)) / 2.;
    let [tl, tr, br, bl] = r.map(|v| v.clamp(0., max));
    if tl == 0. && tr == 0. && br == 0. && bl == 0. {
        return Some(PathBuilder::from_rect(Rect::from_xywh(x, y, w, h)?));
    }
    // cubic approximation of quarter circles
    const K: f32 = 0.5523;
    let mut pb = PathBuilder::new();
    pb.move_to(x + tl, y);
    pb.line_to(x + w - tr, y);
    pb.cubic_to(
        x + w - tr + tr * K,
        y,
        x + w,
        y + tr - tr * K,
        x + w,
        y + tr,
    );
    pb.line_to(x + w, y + h - br);
    pb.cubic_to(
        x + w,
        y + h - br + br * K,
        x + w - br + br * K,
        y + h,
        x + w - br,
        y + h,
    );
    pb.line_to(x + bl, y + h);
    pb.cubic_to(
        x + bl - bl * K,
        y + h,
        x,
        y + h - bl + bl * K,
        x,
        y + h - bl,
    );
    pb.line_to(x, y + tl);
    pb.cubic_to(x, y + tl - tl * K, x + tl - tl * K, y, x + tl, y);
    pb.close();
    pb.finish()
}

fn solid(c: Color, alpha: f32) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(c.with_alpha(alpha).to_skia());
    p.anti_alias = true;
    p
}

/// Gradient stops along a line `len` px long; lengths become fractions of it.
fn stops(list: &[Stop], len: f32, alpha: f32) -> Vec<GradientStop> {
    // positions missing in the list are spread evenly between their neighbours
    let n = list.len();
    let mut pos: Vec<Option<f32>> = list
        .iter()
        .map(|s| match s.pos {
            Some(Len::Pct(p)) => Some(p / 100.),
            Some(Len::Px(v)) if len > 0. => Some(v / len),
            _ => None,
        })
        .collect();
    if pos[0].is_none() {
        pos[0] = Some(0.);
    }
    if pos[n - 1].is_none() {
        pos[n - 1] = Some(1.);
    }
    let mut i = 0;
    while i < n {
        if pos[i].is_none() {
            let start = i - 1;
            let mut end = i;
            while pos[end].is_none() {
                end += 1;
            }
            let (a, b) = (pos[start].unwrap(), pos[end].unwrap());
            for k in start + 1..end {
                pos[k] = Some(a + (b - a) * (k - start) as f32 / (end - start) as f32);
            }
            i = end;
        }
        i += 1;
    }
    let mut last = 0f32;
    list.iter()
        .zip(pos)
        .map(|(s, p)| {
            let p = p.unwrap().max(last);
            last = p;
            GradientStop::new(p.clamp(0., 1.), s.color.with_alpha(alpha).to_skia())
        })
        .collect()
}

fn gradient_shader(
    img: &Image,
    w: f32,
    h: f32,
    ox: f32,
    oy: f32,
    alpha: f32,
) -> Option<Shader<'static>> {
    match img {
        Image::Linear {
            angle,
            stops: st,
            repeating,
            corner,
        } => {
            let (dx, dy) = match corner {
                // `to <corner>`: perpendicular to the diagonal between the other two
                // corners, so its angle depends on the box's shape
                Some((right, bottom)) if w > 0. && h > 0. => {
                    let (x, y) = (if *right { h } else { -h }, if *bottom { w } else { -w });
                    let n = x.hypot(y);
                    (x / n, y / n)
                }
                _ => {
                    let a = angle.to_radians();
                    (a.sin(), -a.cos())
                }
            };
            // gradient line length for the angle, as CSS defines it
            let len = (w * dx).abs() + (h * dy).abs();
            let (cx, cy) = (ox + w / 2., oy + h / 2.);
            let p0 = Point::from_xy(cx - dx * len / 2., cy - dy * len / 2.);
            let p1 = Point::from_xy(cx + dx * len / 2., cy + dy * len / 2.);
            let gs = stops(st, len, alpha);
            let mode = if *repeating {
                SpreadMode::Repeat
            } else {
                SpreadMode::Pad
            };
            if *repeating {
                // a repeating gradient's period ends at its last stop
                let end = match st.last().and_then(|s| s.pos) {
                    Some(Len::Pct(p)) => p / 100.,
                    Some(Len::Px(v)) if len > 0. => v / len,
                    _ => 1.,
                };
                if end > 0. && end < 1. {
                    let q1 = Point::from_xy(p0.x + (p1.x - p0.x) * end, p0.y + (p1.y - p0.y) * end);
                    let scaled = stops(st, len * end, alpha);
                    return LinearGradient::new(p0, q1, scaled, mode, Transform::identity());
                }
            }
            LinearGradient::new(p0, p1, gs, mode, Transform::identity())
        }
        Image::Radial {
            at,
            circle,
            size,
            stops: st,
        } => {
            let cx = ox + w * at.0;
            let cy = oy + h * at.1;
            // farthest-corner by default
            let fx = (w * at.0).max(w * (1. - at.0));
            let fy = (h * at.1).max(h * (1. - at.1));
            let (rx, ry) = match size {
                Some((a, b)) => (a.resolve(w).unwrap_or(fx), b.resolve(h).unwrap_or(fy)),
                None if *circle => {
                    let r = (fx * fx + fy * fy).sqrt();
                    (r, r)
                }
                None => (fx * std::f32::consts::SQRT_2, fy * std::f32::consts::SQRT_2),
            };
            if rx <= 0. || ry <= 0. {
                return None;
            }
            let t = Transform::from_translate(cx, cy).pre_scale(1., ry / rx);
            RadialGradient::new(
                Point::from_xy(0., 0.),
                0.,
                Point::from_xy(0., 0.),
                rx,
                stops(st, rx, alpha),
                SpreadMode::Pad,
                t,
            )
        }
        Image::Url(_) => None,
    }
}

fn blur_alpha(pix: &mut Pixmap, radius: f32) {
    // three box blurs approximate a gaussian with sigma = radius / 2
    let sigma = radius / 2.;
    if sigma < 0.5 {
        return;
    }
    let r = ((sigma * sigma * 12. / 3. + 1.).sqrt() / 2.)
        .round()
        .max(1.) as i32;
    let (w, h) = (pix.width() as i32, pix.height() as i32);
    let data = pix.data_mut();
    let mut buf = vec![0f32; (w * h) as usize];
    for (i, px) in data.chunks(4).enumerate() {
        buf[i] = px[3] as f32;
    }
    let mut tmp = vec![0f32; (w * h) as usize];
    for _ in 0..3 {
        for y in 0..h {
            let mut acc = 0.;
            for x in -r..=r {
                acc += buf[(y * w + x.clamp(0, w - 1)) as usize];
            }
            for x in 0..w {
                tmp[(y * w + x) as usize] = acc / (2 * r + 1) as f32;
                acc += buf[(y * w + (x + r + 1).min(w - 1)) as usize]
                    - buf[(y * w + (x - r).max(0)) as usize];
            }
        }
        for x in 0..w {
            let mut acc = 0.;
            for y in -r..=r {
                acc += tmp[(y.clamp(0, h - 1) * w + x) as usize];
            }
            for y in 0..h {
                buf[(y * w + x) as usize] = acc / (2 * r + 1) as f32;
                acc += tmp[((y + r + 1).min(h - 1) * w + x) as usize]
                    - tmp[((y - r).max(0) * w + x) as usize];
            }
        }
    }
    for (i, px) in data.chunks_mut(4).enumerate() {
        px[3] = buf[i].round().clamp(0., 255.) as u8;
    }
}

impl<'a> Painter<'a> {
    pub fn new(fonts: &'a mut Fonts, res: &'a dyn Resources) -> Self {
        Painter {
            fonts,
            res,
            images: HashMap::new(),
        }
    }

    fn decoded(&mut self, url: &str) -> Option<&Decoded> {
        if !self.images.contains_key(url) {
            let d = self.res.fetch(url).and_then(|bytes| {
                if let Ok(img) = image::load_from_memory(&bytes) {
                    let rgba = img.to_rgba8();
                    let (w, h) = rgba.dimensions();
                    let mut pm = Pixmap::new(w, h)?;
                    for (dst, src) in pm.pixels_mut().iter_mut().zip(rgba.pixels()) {
                        let [r, g, b, a] = src.0;
                        *dst = tiny_skia::ColorU8::from_rgba(r, g, b, a).premultiply();
                    }
                    Some(Decoded::Raster(pm))
                } else {
                    decode_svg(&bytes)
                }
            });
            self.images.insert(url.to_string(), d);
        }
        self.images.get(url).and_then(|d| d.as_ref())
    }

    /// Draws an image into the box (x, y, w, h), honouring object-fit and a clip.
    fn draw_image(
        &mut self,
        pix: &mut Pixmap,
        url_or_svg: Result<&str, &str>,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        fit: &str,
        pos: (f32, f32),
        clip: Option<&Mask>,
        alpha: f32,
    ) {
        let owned_svg;
        let decoded = match url_or_svg {
            Ok(url) => match self.decoded(url) {
                Some(d) => d,
                None => return,
            },
            Err(markup) => {
                let Some(d) = decode_svg(markup.as_bytes()) else {
                    return;
                };
                owned_svg = d;
                &owned_svg
            }
        };
        let (iw, ih) = match decoded {
            Decoded::Raster(p) => (p.width() as f32, p.height() as f32),
            Decoded::Svg(_, (w, h)) => (*w, *h),
        };
        if iw <= 0. || ih <= 0. || w <= 0. || h <= 0. {
            return;
        }
        let (sx, sy) = match fit {
            "cover" => {
                let k = (w / iw).max(h / ih);
                (k, k)
            }
            "contain" => {
                let k = (w / iw).min(h / ih);
                (k, k)
            }
            "none" => (1., 1.),
            _ => (w / iw, h / ih),
        };
        let dw = iw * sx;
        let dh = ih * sy;
        let dx = x + (w - dw) * pos.0;
        let dy = y + (h - dh) * pos.1;
        // clip to the box as well as to the inherited clip
        let mut mask = Mask::new(pix.width(), pix.height()).unwrap();
        if let Some(r) = Rect::from_xywh(x, y, w, h) {
            mask.fill_path(
                &PathBuilder::from_rect(r),
                FillRule::Winding,
                true,
                Transform::identity(),
            );
        }
        if let Some(c) = clip {
            intersect(&mut mask, c);
        }
        match decoded {
            Decoded::Raster(p) => {
                let paint = PixmapPaint {
                    opacity: alpha,
                    quality: FilterQuality::Bicubic,
                    ..Default::default()
                };
                pix.draw_pixmap(
                    0,
                    0,
                    p.as_ref(),
                    &paint,
                    Transform::from_row(sx, 0., 0., sy, dx, dy),
                    Some(&mask),
                );
            }
            Decoded::Svg(doc, _) => {
                // render into a layer, then composite with the clip and opacity
                if let Some(layer) = raster_svg(doc, dw, dh) {
                    let paint = PixmapPaint {
                        opacity: alpha,
                        ..Default::default()
                    };
                    pix.draw_pixmap(
                        dx.round() as i32,
                        dy.round() as i32,
                        layer.as_ref(),
                        &paint,
                        Transform::identity(),
                        Some(&mask),
                    );
                }
            }
        }
    }

    pub fn paint(&mut self, tree: &mut Tree, width: u32, height: u32) -> Pixmap {
        let mut pix = Pixmap::new(width, height).unwrap();
        pix.fill(tree.canvas_color.to_skia());
        let root = tree.root;
        self.paint_box(tree, root, &mut pix, 0., 0., None, 1., false);
        pix
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_box(
        &mut self,
        tree: &mut Tree,
        i: usize,
        pix: &mut Pixmap,
        px: f32,
        py: f32,
        clip: Option<&Mask>,
        alpha: f32,
        in_mask: bool,
    ) {
        let node = tree.boxes[i].node;
        let l = *tree.taffy.layout(node).unwrap();
        let x = px + l.location.x;
        let y = py + l.location.y;
        let (w, h) = (l.size.width, l.size.height);
        let st = tree.boxes[i].style.clone();
        if !in_mask
            && let Some(mask_img) = st.mask_image.clone()
            && !matches!(mask_img, Image::Url(_))
            && w >= 1.
            && h >= 1.
            && let Some(mut layer) = Pixmap::new(w.ceil() as u32, h.ceil() as u32)
        {
            // the box and its descendants into a layer of its own size, then its
            // alpha multiplied by the mask gradient's
            self.paint_box(tree, i, &mut layer, px - x, py - y, None, alpha, true);
            if let Some(shader) = gradient_shader(&mask_img, w, h, 0., 0., 1.)
                && let Some(mut m) = Pixmap::new(layer.width(), layer.height())
            {
                let mut p = Paint::default();
                p.shader = shader;
                m.fill_rect(
                    Rect::from_xywh(0., 0., w, h).unwrap(),
                    &p,
                    Transform::identity(),
                    None,
                );
                for (d, mm) in layer.pixels_mut().iter_mut().zip(m.pixels()) {
                    let k = mm.alpha() as u32;
                    *d = tiny_skia::PremultipliedColorU8::from_rgba(
                        (d.red() as u32 * k / 255) as u8,
                        (d.green() as u32 * k / 255) as u8,
                        (d.blue() as u32 * k / 255) as u8,
                        (d.alpha() as u32 * k / 255) as u8,
                    )
                    .unwrap();
                }
            }
            pix.draw_pixmap(
                x.round() as i32,
                y.round() as i32,
                layer.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                clip,
            );
            return;
        }
        let alpha = alpha * st.opacity;
        if alpha <= 0.001 {
            return;
        }
        let radius = st
            .border_radius
            .map(|r| if r < 0. { -r / 100. * w.min(h) } else { r });
        if !st.visibility_hidden && !matches!(tree.boxes[i].kind, Kind::Text(_)) {
            self.paint_decorations(&st, pix, x, y, w, h, radius, clip, alpha);
        }
        let content_x = x + l.border.left + l.padding.left;
        let content_y = y + l.border.top + l.padding.top;
        let content_w = l.content_box_width();
        let content_h = l.content_box_height();
        match &tree.boxes[i].kind {
            Kind::Text(p) if !st.visibility_hidden => {
                let p = *p;
                let para = &mut tree.paragraphs[p];
                para.measure(self.fonts, Some(content_w.max(0.) + 0.01));
                match clip.zip(Pixmap::new(pix.width(), pix.height())) {
                    // glyphs blend straight into the pixmap: under an overflow clip they
                    // go to a layer that is drawn through the clip's mask
                    Some((c, mut layer)) => {
                        para.draw(self.fonts, &mut layer, content_x, content_y, None, alpha);
                        pix.draw_pixmap(
                            0,
                            0,
                            layer.as_ref(),
                            &PixmapPaint::default(),
                            Transform::identity(),
                            Some(c),
                        );
                    }
                    None => para.draw(self.fonts, pix, content_x, content_y, None, alpha),
                }
            }
            Kind::Image(src) => {
                let src = src.clone();
                let mut rclip = clip_mask(pix, x, y, w, h, radius);
                if let (Some(m), Some(c)) = (rclip.as_mut(), clip) {
                    intersect(m, c);
                }
                self.draw_image(
                    pix,
                    Ok(&src),
                    content_x,
                    content_y,
                    content_w,
                    content_h,
                    &st.object_fit,
                    st.object_position,
                    rclip.as_ref().or(clip),
                    alpha,
                );
            }
            Kind::Svg(markup) => {
                let markup = markup.clone();
                self.draw_image(
                    pix,
                    Err(&markup),
                    content_x,
                    content_y,
                    content_w,
                    content_h,
                    "contain",
                    (0.5, 0.5),
                    clip,
                    alpha,
                );
            }
            _ => {}
        }
        // children: overflow clips them; positioned ones and higher z-index paint later
        let own_clip = if st.overflow_hidden {
            let mut m = clip_mask(pix, x, y, w, h, radius);
            if let (Some(m), Some(c)) = (m.as_mut(), clip) {
                intersect(m, c);
            }
            m
        } else {
            None
        };
        let child_clip = own_clip.as_ref().or(clip);
        let mut order: Vec<(i32, u8, usize, usize)> = tree.boxes[i]
            .children
            .iter()
            .enumerate()
            .map(|(n, &c)| {
                let cs = &tree.boxes[c].style;
                let positioned = cs.position != Position::Static;
                (
                    if positioned { cs.z_index } else { 0 },
                    positioned as u8,
                    n,
                    c,
                )
            })
            .collect();
        order.sort();
        for (_, _, _, c) in order {
            self.paint_box(tree, c, pix, x, y, child_clip, alpha, false);
        }
    }

    fn paint_decorations(
        &mut self,
        st: &Computed,
        pix: &mut Pixmap,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: [f32; 4],
        clip: Option<&Mask>,
        alpha: f32,
    ) {
        // outer shadows
        for sh in st.box_shadow.iter().rev().filter(|s| !s.inset) {
            let pad = sh.blur + sh.spread.abs() + 2.;
            let (sx, sy, sw, shh) = (
                x + sh.x - sh.spread,
                y + sh.y - sh.spread,
                w + 2. * sh.spread,
                h + 2. * sh.spread,
            );
            let (lw, lh) = (
                (sw + 2. * pad).ceil() as u32,
                (shh + 2. * pad).ceil() as u32,
            );
            if lw == 0 || lh == 0 || lw > 6000 || lh > 12000 {
                continue;
            }
            let Some(mut layer) = Pixmap::new(lw, lh) else {
                continue;
            };
            let r = radius.map(|v| (v + sh.spread).max(0.));
            if let Some(path) = rrect(pad, pad, sw, shh, r) {
                layer.fill_path(
                    &path,
                    &solid(Color::BLACK, 1.),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            blur_alpha(&mut layer, sh.blur);
            // tint: color × blurred alpha
            let c = sh.color.with_alpha(alpha);
            for p in layer.pixels_mut() {
                let a = p.alpha() as f32 / 255. * c.a;
                *p = tiny_skia::ColorU8::from_rgba(
                    (c.r * 255.) as u8,
                    (c.g * 255.) as u8,
                    (c.b * 255.) as u8,
                    (a * 255.).round() as u8,
                )
                .premultiply();
            }
            // the shadow does not show under the box itself
            let mut mask = Mask::new(pix.width(), pix.height()).unwrap();
            mask.data_mut().fill(255);
            if let Some(path) = rrect(x, y, w, h, radius) {
                let mut inner = Mask::new(pix.width(), pix.height()).unwrap();
                inner.fill_path(&path, FillRule::Winding, true, Transform::identity());
                for (m, i) in mask.data_mut().iter_mut().zip(inner.data()) {
                    *m = 255 - *i;
                }
            }
            if let Some(cm) = clip {
                intersect(&mut mask, cm);
            }
            pix.draw_pixmap(
                (sx - pad).round() as i32,
                (sy - pad).round() as i32,
                layer.as_ref(),
                &PixmapPaint::default(),
                Transform::identity(),
                Some(&mask),
            );
        }
        let Some(path) = rrect(x, y, w, h, radius) else {
            return;
        };
        if st.background_color.is_visible() {
            pix.fill_path(
                &path,
                &solid(st.background_color, alpha),
                FillRule::Winding,
                Transform::identity(),
                clip,
            );
        }
        // background layers paint bottom-up: the first listed is on top
        for img in st.background_images.iter().rev() {
            self.paint_background_image(st, img, pix, &path, x, y, w, h, radius, clip, alpha);
        }
        self.paint_border(st, pix, x, y, w, h, radius, clip, alpha);
    }

    fn paint_background_image(
        &mut self,
        st: &Computed,
        img: &Image,
        pix: &mut Pixmap,
        path: &Path,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: [f32; 4],
        clip: Option<&Mask>,
        alpha: f32,
    ) {
        // tile size from background-size
        let (tw, th) = match st.background_size.as_deref().map(crate::value::tokens) {
            Some(t) if t.len() == 2 => (
                crate::value::parse_len(&t[0], st.font_size)
                    .and_then(|l| l.resolve(w))
                    .unwrap_or(w),
                crate::value::parse_len(&t[1], st.font_size)
                    .and_then(|l| l.resolve(h))
                    .unwrap_or(h),
            ),
            Some(t) if t.len() == 1 && t[0] != "cover" && t[0] != "contain" => {
                let v = crate::value::parse_len(&t[0], st.font_size)
                    .and_then(|l| l.resolve(w))
                    .unwrap_or(w);
                (v, v)
            }
            _ => (w, h),
        };
        match img {
            Image::Url(url) => {
                let url = url.clone();
                let fit = st.background_size.clone().unwrap_or_default();
                let fit = if fit == "cover" || fit == "contain" {
                    fit
                } else {
                    "fill".into()
                };
                let mut m = clip_mask(pix, x, y, w, h, radius);
                if let (Some(m), Some(c)) = (m.as_mut(), clip) {
                    intersect(m, c);
                }
                let (bw, bh) = if fit == "fill" { (tw, th) } else { (w, h) };
                self.draw_image(
                    pix,
                    Ok(&url),
                    x,
                    y,
                    bw,
                    bh,
                    &fit,
                    st.background_position,
                    m.as_ref().or(clip),
                    alpha,
                );
            }
            _ if (tw < w - 0.5 || th < h - 0.5) && st.background_repeat && tw >= 1. && th >= 1. => {
                // a tiled gradient (dot grids, stripes): one tile, repeated as a pattern
                let Some(mut tile) = Pixmap::new(tw.ceil() as u32, th.ceil() as u32) else {
                    return;
                };
                if let Some(sh) = gradient_shader(img, tw, th, 0., 0., alpha) {
                    let mut p = Paint::default();
                    p.shader = sh;
                    tile.fill_rect(
                        Rect::from_xywh(0., 0., tw, th).unwrap(),
                        &p,
                        Transform::identity(),
                        None,
                    );
                }
                let ox = x + (w - tw) * st.background_position.0;
                let oy = y + (h - th) * st.background_position.1;
                let pattern = Pattern::new(
                    tile.as_ref(),
                    SpreadMode::Repeat,
                    FilterQuality::Nearest,
                    1.,
                    Transform::from_translate(ox, oy),
                );
                let mut p = Paint::default();
                p.shader = pattern;
                pix.fill_path(path, &p, FillRule::Winding, Transform::identity(), clip);
            }
            _ => {
                // the whole tile, positioned (a tile larger than the box starts before
                // it), then cut to the box
                let bx = x + (w - tw) * st.background_position.0;
                let by = y + (h - th) * st.background_position.1;
                if let Some(sh) = gradient_shader(img, tw, th, bx, by, alpha) {
                    let mut p = Paint::default();
                    p.shader = sh;
                    p.anti_alias = true;
                    let covers = bx <= x + 0.5
                        && by <= y + 0.5
                        && bx + tw >= x + w - 0.5
                        && by + th >= y + h - 0.5;
                    if covers {
                        pix.fill_path(path, &p, FillRule::Winding, Transform::identity(), clip);
                    } else if let Some(r) = Rect::from_ltrb(
                        bx.max(x),
                        by.max(y),
                        (bx + tw).min(x + w),
                        (by + th).min(y + h),
                    ) {
                        pix.fill_rect(r, &p, Transform::identity(), clip);
                    }
                }
            }
        }
    }

    fn paint_border(
        &mut self,
        st: &Computed,
        pix: &mut Pixmap,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: [f32; 4],
        clip: Option<&Mask>,
        alpha: f32,
    ) {
        let bw = st.border_width;
        if bw.iter().all(|v| *v <= 0.) {
            return;
        }
        let uniform = bw.iter().all(|v| (*v - bw[0]).abs() < 0.01)
            && st.border_color.iter().all(|c| *c == st.border_color[0]);
        if uniform || radius.iter().any(|r| *r > 0.) {
            // outer rounded rect minus the inner one
            let inner_r = [
                (radius[0] - bw[0].max(bw[3])).max(0.),
                (radius[1] - bw[0].max(bw[1])).max(0.),
                (radius[2] - bw[2].max(bw[1])).max(0.),
                (radius[3] - bw[2].max(bw[3])).max(0.),
            ];
            let color = st
                .border_color
                .iter()
                .zip(bw)
                .find(|(_, w)| *w > 0.)
                .map(|(c, _)| *c)
                .unwrap_or(Color::BLACK);
            let mut pb = PathBuilder::new();
            if let Some(o) = rrect(x, y, w, h, radius) {
                pb.push_path(&o);
            }
            if let Some(i) = rrect(
                x + bw[3],
                y + bw[0],
                w - bw[1] - bw[3],
                h - bw[0] - bw[2],
                inner_r,
            ) {
                pb.push_path(&i);
            }
            if let Some(path) = pb.finish() {
                pix.fill_path(
                    &path,
                    &solid(color, alpha),
                    FillRule::EvenOdd,
                    Transform::identity(),
                    clip,
                );
            }
            return;
        }
        let sides = [
            (x, y, w, bw[0], st.border_color[0]),
            (x + w - bw[1], y, bw[1], h, st.border_color[1]),
            (x, y + h - bw[2], w, bw[2], st.border_color[2]),
            (x, y, bw[3], h, st.border_color[3]),
        ];
        for (sx, sy, sw, sh, c) in sides {
            if sw > 0.
                && sh > 0.
                && c.is_visible()
                && let Some(r) = Rect::from_xywh(sx, sy, sw, sh)
            {
                pix.fill_rect(r, &solid(c, alpha), Transform::identity(), clip);
            }
        }
    }
}

fn clip_mask(pix: &Pixmap, x: f32, y: f32, w: f32, h: f32, radius: [f32; 4]) -> Option<Mask> {
    let path = rrect(x, y, w, h, radius)?;
    let mut m = Mask::new(pix.width(), pix.height())?;
    m.fill_path(&path, FillRule::Winding, true, Transform::identity());
    Some(m)
}

fn intersect(dst: &mut Mask, other: &Mask) {
    for (d, o) in dst.data_mut().iter_mut().zip(other.data()) {
        *d = ((*d as u16 * *o as u16) / 255) as u8;
    }
}

#[allow(dead_code)]
fn unused(_: Len) {}

#[cfg(test)]
mod tests {
    use crate::{Engine, Resources};

    struct NoNet;
    impl Resources for NoNet {
        fn fetch(&self, _: &str) -> Option<Vec<u8>> {
            None
        }
    }

    fn render(html: &str, w: u32, h: u32) -> tiny_skia::Pixmap {
        let fonts = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
        Engine::new(&[&fonts]).render(html, w, h, &NoNet)
    }

    fn rgb(p: &tiny_skia::Pixmap, x: u32, y: u32) -> (u8, u8, u8) {
        let c = p.pixel(x, y).unwrap();
        (c.red(), c.green(), c.blue())
    }

    #[test]
    fn corner_gradients_follow_the_box_shape() {
        // to top right: the top-left and bottom-right corners sit on the 50 % line
        let p = render(
            "<body style='margin:0'><div style='width:200px;height:50px;\
             background:linear-gradient(to top right, #f00, #00f)'></div>",
            200,
            50,
        );
        let (a, b) = (rgb(&p, 0, 0), rgb(&p, 199, 49));
        assert!(
            a.0.abs_diff(b.0) <= 8 && a.2.abs_diff(b.2) <= 8,
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn a_gradient_tile_larger_than_the_box_keeps_its_size() {
        let p = render(
            "<body style='margin:0'><div style='width:100px;height:20px;\
             background:linear-gradient(to right, #f00, #00f) no-repeat;\
             background-size:200px 20px'></div>",
            100,
            20,
        );
        // the box shows the tile's left half: its right edge is halfway, not blue
        let (r, _, b) = rgb(&p, 99, 10);
        assert!(r > 100 && b < 160, "{r} {b}");
    }

    #[test]
    fn text_is_cut_by_an_overflow_clip() {
        let p = render(
            "<body style='margin:0;background:#fff'><div style='width:20px;height:20px;\
             overflow:hidden;font-size:40px;color:#000'>MMMMMMMM</div>",
            200,
            60,
        );
        for y in 0..60 {
            for x in 24..200 {
                assert_eq!(rgb(&p, x, y), (255, 255, 255), "({x}, {y})");
            }
        }
    }
}
