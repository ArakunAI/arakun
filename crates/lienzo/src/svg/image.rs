//! `<image>` in an SVG (LayoutSVGImage and SVGImagePainter).

use super::*;

impl<'a> Rec<'a> {
    /// Draws an `<image>` and returns its box.
    pub(super) fn image(
        &self,
        el: ElementRef<'a>,
        s: &Style,
        anim: &HashMap<String, String>,
        ctm: &Aff,
        ops: &mut Vec<DrawOp>,
    ) -> Option<RF> {
        let url = url(&el)?;
        let host = self.host?;
        let natural = host.borrow_mut().image_size(url);
        let (vw, vh) = self.viewport.get();
        let len = |n: &str, basis: f32| self.len_attr(&el, anim, n, basis);
        let sides = (
            len("width", vw).filter(|v| *v >= 0.),
            len("height", vh).filter(|v| *v >= 0.),
        );
        // LayoutSVGImage::CalculateObjectSize
        let (w, h) = match (sides, natural) {
            ((Some(w), Some(h)), _) => (w, h),
            (_, None) => return None,
            ((None, None), Some(n)) => n.concrete((300., 150.)),
            ((Some(w), None), Some(n)) => match n.ratio {
                Some((rw, rh)) => (w, w * rh / rw),
                None => (w, n.concrete((300., 150.)).1),
            },
            ((None, Some(h)), Some(n)) => match n.ratio {
                Some((rw, rh)) => (h * rw / rh, h),
                None => (n.concrete((300., 150.)).0, h),
            },
        };
        let object = RF {
            x: len("x", vw).unwrap_or(0.),
            y: len("y", vh).unwrap_or(0.),
            w,
            h,
        };
        let Some(natural) = natural.filter(|_| s.visible && w > 0. && h > 0.) else {
            return Some(object);
        };
        let par = el.value().attr("preserveaspectratio");
        let par = par.or(el.value().attr("preserveAspectRatio")).unwrap_or("");
        let par = par.trim();
        // ComputeImageViewportSize: an SVG document lays out at the element's size, unless
        // it is to be stretched
        let size = if natural.vector && par != "none" {
            (w, h)
        } else {
            natural.concrete((w, h))
        };
        let (src, dst) = fit(par, size, &object);
        let at = ImageAt {
            url,
            src,
            dst,
            container: size,
            nearest: s.text.image_pixelated,
        };
        ops.extend(host.borrow_mut().image(at, &self.mats(ctm)));
        Some(object)
    }
}

/// The address of an `<image>`.
fn url<'a>(el: &ElementRef<'a>) -> Option<&'a str> {
    let v = el.value();
    // the HTML parser files xlink:href under the XLink namespace as `href`
    let href = v.attr("href");
    let href = href.or_else(|| v.attrs().find(|(k, _)| *k == "href").map(|a| a.1));
    href.map(str::trim).filter(|u| !u.is_empty())
}

/// SVGPreserveAspectRatio::TransformRect: the part of an image of `size` that shows, and
/// where in `b`.
fn fit(par: &str, size: (f32, f32), b: &RF) -> (Rect, Rect) {
    let (mut src, mut dst) = (
        RF {
            x: 0.,
            y: 0.,
            w: size.0,
            h: size.1,
        },
        RF { ..*b },
    );
    let mut words = par.split_whitespace();
    let align = match words.next().unwrap_or("xMidYMid") {
        "defer" => words.next().unwrap_or("xMidYMid"),
        a => a,
    };
    // how much of the free room goes before the image
    let part = |min: &str, mid: &str, room: f32, from: f32, side: f32| {
        if align.contains(min) {
            from
        } else if align.contains(mid) {
            from + room / 2. - side / 2.
        } else {
            from + room - side
        }
    };
    if align != "none" {
        let k = src.h / src.w;
        if words.next() == Some("slice") {
            if b.h < b.w * k {
                src.h = b.h * (size.0 / b.w);
                src.y = part("YMin", "YMid", size.1, 0., src.h);
            }
            if b.w < b.h / k {
                src.w = b.w * (size.1 / b.h);
                src.x = part("xMin", "xMid", size.0, 0., src.w);
            }
        } else {
            if b.h > b.w * k {
                dst.h = b.w * k;
                dst.y = part("YMin", "YMid", b.h, b.y, dst.h);
            }
            if b.w > b.h / k {
                dst.w = b.h / k;
                dst.x = part("xMin", "xMid", b.w, b.x, dst.w);
            }
        }
    }
    let rect = |r: &RF| Rect {
        left: r.x,
        top: r.y,
        right: r.right(),
        bottom: r.bottom(),
    };
    (rect(&src), rect(&dst))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_keeps_its_ratio_in_its_box() {
        let b = RF {
            x: 10.,
            y: 20.,
            w: 100.,
            h: 40.,
        };
        let sides = |r: &Rect| [r.left, r.top, r.right, r.bottom];
        let (src, dst) = fit("", (20., 20.), &b);
        assert_eq!(sides(&src), [0., 0., 20., 20.]);
        assert_eq!(sides(&dst), [40., 20., 80., 60.]);
        let (src, dst) = fit("xMinYMax slice", (20., 20.), &b);
        assert_eq!(sides(&src), [0., 12., 20., 20.]);
        assert_eq!(sides(&dst), [10., 20., 110., 60.]);
        let (_, dst) = fit("none", (20., 20.), &b);
        assert_eq!(sides(&dst), [10., 20., 110., 60.]);
    }
}
