//! An image at the size of a row's icon. App icons are drawn for a home
//! screen: a mark in the middle of a tile, with room around it. At 12 pixels,
//! on a sidebar as dark as the tile, that is a speck. So a small copy is made
//! that loses the tile when it can't be told from what is behind it, and the
//! room around the mark, and is scaled down once and well.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, Asset, ImageAssetLoader, ImageCacheError, RenderImage, Resource};

/// Colors this close, in every channel, look like one.
const SAME: u8 = 28;

/// A tile this close to what is behind it does not show.
const UNSEEN: u8 = 40;

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Small {
    pub path: PathBuf,
    /// In device pixels.
    pub side: u32,
    /// The color it is drawn on, as blue, green and red.
    pub ground: [u8; 3],
}

impl Asset for Small {
    type Source = Small;
    type Output = Result<Arc<RenderImage>, ImageCacheError>;

    fn load(
        source: Self::Source,
        cx: &mut App,
    ) -> impl Future<Output = Self::Output> + Send + 'static {
        let whole = ImageAssetLoader::load(Resource::from(source.path), cx);
        async move {
            let whole = whole.await?;
            let size = whole.size(0);
            let (w, h) = (size.width.0 as usize, size.height.0 as usize);
            let small = whole
                .as_bytes(0)
                .filter(|px| w > 0 && h > 0 && px.len() == w * h * 4)
                .map(|px| shrink(px.to_vec(), w, h, source.side as usize, source.ground))
                .and_then(|(px, side)| image::RgbaImage::from_raw(side as u32, side as u32, px));
            Ok(small.map_or(whole, |small| {
                Arc::new(RenderImage::new(vec![image::Frame::new(small)]))
            }))
        }
    }
}

fn near(a: &[u8], b: [u8; 3], by: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= by)
}

/// `px` (four bytes each, the last one alpha) without what is not the mark,
/// as a square of at most `side`, and the side it got.
fn shrink(mut px: Vec<u8>, w: usize, h: usize, side: usize, ground: [u8; 3]) -> (Vec<u8>, usize) {
    if let Some(tile) = tile(&px, w, h).filter(|t| near(t, ground, UNSEEN)) {
        let bare = without(&px, w, h, tile);
        let left = bare
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 128)
            .count();
        // A dark mark with no tile is all "tile": it stays as it is.
        if left * 20 > w * h {
            px = bare;
        }
    }
    let (x0, y0, x1, y1) = bounds(&px, w, h).unwrap_or((0, 0, w, h));
    let from = (x1 - x0).max(y1 - y0);
    let to = side.clamp(1, from);
    // The mark in the middle of a square.
    let left = x0 as f32 - (from - (x1 - x0)) as f32 / 2.;
    let top = y0 as f32 - (from - (y1 - y0)) as f32 / 2.;
    let step = from as f32 / to as f32;
    let mut out = Vec::with_capacity(to * to * 4);
    for y in 0..to {
        for x in 0..to {
            let (l, t) = (left + x as f32 * step, top + y as f32 * step);
            out.extend(average(&px, w, h, (l, t, l + step, t + step)));
        }
    }
    (out, to)
}

/// The color of the tile an icon sits on: what the middle of all four sides
/// starts with.
fn tile(px: &[u8], w: usize, h: usize) -> Option<[u8; 3]> {
    let first = |at: &dyn Fn(usize) -> usize, len: usize| {
        (0..len.div_ceil(8))
            .map(|n| &px[at(n) * 4..][..4])
            .find(|p| p[3] > 250)
            .map(|p| [p[0], p[1], p[2]])
    };
    let sides = [
        first(&|n| n * w + w / 2, h),
        first(&|n| (h - 1 - n) * w + w / 2, h),
        first(&|n| h / 2 * w + n, w),
        first(&|n| h / 2 * w + w - 1 - n, w),
    ];
    let tile = sides[0]?;
    sides
        .iter()
        .all(|s| s.is_some_and(|s| near(&s, tile, SAME)))
        .then_some(tile)
}

/// Clears the tile from the edges in, as far as its color goes.
fn without(px: &[u8], w: usize, h: usize, tile: [u8; 3]) -> Vec<u8> {
    let mut px = px.to_vec();
    let mut seen = vec![false; w * h];
    let mut todo: Vec<usize> = (0..w)
        .flat_map(|x| [x, (h - 1) * w + x])
        .chain((0..h).flat_map(|y| [y * w, y * w + w - 1]))
        .collect();
    while let Some(i) = todo.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        let p = &mut px[i * 4..][..4];
        if p[3] > 8 && !near(&p[..3], tile, SAME) {
            continue;
        }
        p[3] = 0;
        let (x, y) = (i % w, i / w);
        if x > 0 {
            todo.push(i - 1);
        }
        if x + 1 < w {
            todo.push(i + 1);
        }
        if y > 0 {
            todo.push(i - w);
        }
        if y + 1 < h {
            todo.push(i + w);
        }
    }
    px
}

fn bounds(px: &[u8], w: usize, h: usize) -> Option<(usize, usize, usize, usize)> {
    let mut b: Option<(usize, usize, usize, usize)> = None;
    for (i, p) in px.as_chunks::<4>().0.iter().enumerate().take(w * h) {
        if p[3] > 16 {
            let (x, y) = (i % w, i / w);
            let (l, t, r, d) = b.unwrap_or((x, y, x + 1, y + 1));
            b = Some((l.min(x), t.min(y), r.max(x + 1), d.max(y + 1)));
        }
    }
    b
}

/// The mean color of a box of pixels, each weighed by how much of it is in
/// the box and how opaque it is.
fn average(px: &[u8], w: usize, h: usize, (l, t, r, b): (f32, f32, f32, f32)) -> [u8; 4] {
    let mut sum = [0f32; 4];
    for y in t.floor().max(0.) as usize..(b.ceil().max(0.) as usize).min(h) {
        let tall = b.min(y as f32 + 1.) - t.max(y as f32);
        for x in l.floor().max(0.) as usize..(r.ceil().max(0.) as usize).min(w) {
            let part = tall * (r.min(x as f32 + 1.) - l.max(x as f32));
            let p = &px[(y * w + x) * 4..][..4];
            let alpha = part * f32::from(p[3]) / 255.;
            for c in 0..3 {
                sum[c] += f32::from(p[c]) * alpha;
            }
            sum[3] += alpha;
        }
    }
    if sum[3] <= 0. {
        return [0; 4];
    }
    let color = |c: usize| (sum[c] / sum[3]).round() as u8;
    let alpha = (sum[3] / ((r - l) * (b - t)) * 255.).round() as u8;
    [color(0), color(1), color(2), alpha]
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: [u8; 4] = [21, 21, 21, 255];
    const PALE: [u8; 4] = [232, 239, 241, 255];
    const NONE: [u8; 4] = [0; 4];
    const SIDEBAR: [u8; 3] = [11, 11, 11];

    /// A 40 by 40 picture, with `mark` over 10 by 20 in its middle.
    fn picture(ground: [u8; 4], mark: [u8; 4]) -> Vec<u8> {
        (0..1600)
            .flat_map(|i| {
                let (x, y) = (i % 40, i / 40);
                let inside = (15..25).contains(&x) && (10..30).contains(&y);
                if inside { mark } else { ground }
            })
            .collect()
    }

    fn at(px: &(Vec<u8>, usize), x: usize, y: usize) -> [u8; 4] {
        px.0[(y * px.1 + x) * 4..][..4].try_into().unwrap()
    }

    #[test]
    fn a_tile_as_dark_as_the_sidebar_goes_and_the_mark_fills_the_square() {
        let small = shrink(picture(DARK, PALE), 40, 40, 10, SIDEBAR);
        assert_eq!(small.1, 10);
        assert_eq!(at(&small, 5, 0), PALE);
        assert_eq!(at(&small, 5, 9), PALE);
        assert_eq!(at(&small, 0, 5), NONE);
    }

    #[test]
    fn a_tile_that_shows_stays() {
        let small = shrink(picture(DARK, PALE), 40, 40, 10, [240, 240, 240]);
        assert_eq!(at(&small, 0, 0), DARK);
        assert_eq!(at(&small, 5, 5), PALE);
    }

    #[test]
    fn a_dark_mark_without_a_tile_is_not_cleared() {
        let small = shrink(picture(NONE, DARK), 40, 40, 10, SIDEBAR);
        assert_eq!(at(&small, 5, 5), DARK);
        let full = shrink(picture(DARK, DARK), 40, 40, 10, SIDEBAR);
        assert_eq!(at(&full, 5, 5), DARK);
    }

    #[test]
    fn a_small_picture_is_not_made_larger() {
        let small = shrink(picture(NONE, PALE), 40, 40, 64, SIDEBAR);
        assert_eq!(small.1, 20);
    }
}
