//! A canvas's cover: one frame drawn small on a dark surface, for the list of canvases.
//! Runs on `raster::pool()`; the result is one image, not a pyramid of tiles.

use std::sync::Arc;

use gpui::RenderImage;

use super::raster;

/// The large cover and the page covers under it, in pixels: 16:10 both.
pub const LARGE: (u32, u32) = (960, 600);
pub const THUMB: (u32, u32) = (320, 200);
/// A frame at least this wide fills the cover's width from its top; a narrower one is
/// centered whole, as a phone screen or a card would be.
pub const WIDE: u32 = 600;
/// The surface a cover is drawn on (0xAARRGGBB): frames can be transparent.
const SURFACE: u32 = 0xFF15151A;

/// Where a frame sits on a cover of `cover` pixels, and the scale to render it at:
/// (scale, viewport w, viewport h, x, y).
fn place(w: u32, h: u32, cover: (u32, u32)) -> (f32, u32, u32, u32, u32) {
    let (cw, ch) = (cover.0 as f32, cover.1 as f32);
    if w >= WIDE {
        let s = cw / w as f32;
        let vh = ((ch / s).ceil() as u32).clamp(1, h.max(1));
        return (s, w, vh, 0, 0);
    }
    let s = (cw * 0.8 / w as f32).min(ch * 0.8 / h as f32);
    let x = ((cw - w as f32 * s) / 2.).max(0.) as u32;
    let y = ((ch - h as f32 * s) / 2.).max(0.) as u32;
    (s, w, h, x, y)
}

/// Draws `html` (a `w`×`h` frame) as a cover of `size` pixels.
pub fn render(
    html: &str,
    w: u32,
    h: u32,
    base_url: Option<&str>,
    size: (u32, u32),
) -> Arc<RenderImage> {
    let (w, h) = (w.max(1), h.max(1));
    let (scale, vw, vh, ox, oy) = place(w, h, size);
    let mut page = lienzo::embed::Page::new(html, &raster::options(base_url, scale));
    // at rest: at the start of its animations a frame that fades in is blank
    let (rendered, _) = page.render(vw, vh, lienzo::embed::SETTLED);
    let mut out = vec![SURFACE; (size.0 * size.1) as usize];
    for y in 0..rendered.height {
        if oy + y >= size.1 {
            break;
        }
        for x in 0..rendered.width {
            if ox + x >= size.0 {
                break;
            }
            let src = rendered.pixels[(y * rendered.width + x) as usize];
            let dst = &mut out[((oy + y) * size.0 + ox + x) as usize];
            *dst = over(src, *dst);
        }
    }
    let bytes: Vec<u8> = out.iter().flat_map(|p| p.to_le_bytes()).collect();
    let buffer = image::RgbaImage::from_raw(size.0, size.1, bytes).expect("cover size");
    Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))
}

/// `src` (premultiplied) over an opaque `dst`.
fn over(src: u32, dst: u32) -> u32 {
    let a = src >> 24;
    if a == 255 {
        return src;
    }
    let k = 255 - a;
    let ch = |shift: u32| {
        let s = (src >> shift) & 0xFF;
        let d = (dst >> shift) & 0xFF;
        (s + d * k / 255).min(255) << shift
    };
    0xFF00_0000 | ch(16) | ch(8) | ch(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_frame_fills_the_width_from_the_top() {
        let (s, vw, vh, x, y) = place(1440, 1024, LARGE);
        assert!((s - 960. / 1440.).abs() < 1e-4);
        assert_eq!((vw, x, y), (1440, 0, 0));
        assert_eq!(vh, 900);
    }

    #[test]
    fn a_narrow_frame_sits_in_the_middle() {
        let (s, vw, vh, x, y) = place(390, 844, LARGE);
        assert_eq!((vw, vh), (390, 844));
        assert!(s < 0.6);
        assert!(x > 100 && y > 0);
    }

    #[test]
    fn a_frame_that_fades_in_is_drawn_as_it_ends() {
        let html = "<style>body{margin:0} @keyframes in{from{opacity:0}}
            p{margin:0;height:100px;background:#123456;animation:in 1s both}</style><p>";
        let cover = render(html, WIDE, 100, None, (60, 10));
        let px = &cover.as_bytes(0).unwrap()[..4];
        assert_eq!(px, [0x56, 0x34, 0x12, 0xff]);
    }

    #[test]
    fn transparent_pixels_show_the_surface() {
        assert_eq!(over(0, SURFACE), SURFACE);
        assert_eq!(over(0xFF123456, SURFACE), 0xFF123456);
    }
}
