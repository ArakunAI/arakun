//! A frame's HTML to GPU-ready images, off the UI thread: lienzo renders it, then the
//! pixels are cut into tiles and halved into a pyramid of levels, so the canvas uploads
//! only the tiles it shows and samples a level near the zoom (the sprite atlas has no
//! mipmaps; minifying a full-size texture shimmers and wastes bandwidth).
//!
//! Level 0 is rendered at a device scale (lienzo's `Options::scale`): 1 pixel per CSS
//! pixel up to 100 % on a 1x screen, 2 or 4 when the canvas is zoomed in or the
//! screen is HiDPI, so text and edges stay sharp past 100 %.

use std::sync::{Arc, OnceLock};
use std::time::Instant;

use gpui::RenderImage;
use rayon::prelude::*;

/// A tile's side without its gutter. With the 1 px gutter on each side an image is
/// 512 px square, so four fill the atlas's smallest 1024 px texture.
pub const TILE: u32 = 510;
/// Pixels of the neighbouring tile around each tile: bilinear sampling at a tile's edge
/// reads real content instead of whatever else the atlas holds there.
const GUTTER: u32 = 1;

/// A rectangle in a level's pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PxRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone)]
pub struct Tile {
    /// What the tile shows.
    pub inner: PxRect,
    /// What its image holds: `inner` and the gutter.
    pub outer: PxRect,
    pub image: Arc<RenderImage>,
}

impl Tile {
    pub fn bytes(&self) -> usize {
        (self.outer.w * self.outer.h * 4) as usize
    }
}

/// The frame at one resolution.
pub struct Level {
    /// Level pixels per canvas pixel: the render scale, then half of it, a quarter…
    pub scale: f32,
    pub tiles: Vec<Tile>,
}

/// A rendered frame: level 0 is lienzo's output, each next level half the last, down to
/// one tile.
pub struct Raster {
    pub levels: Vec<Level>,
    /// Level 0's pixels per canvas pixel: the device scale it was rendered at.
    pub scale: f32,
    /// lienzo's time, and the time to cut and halve it.
    pub render_ms: f32,
    pub tile_ms: f32,
}

impl Raster {
    pub fn bytes(&self) -> usize {
        self.levels
            .iter()
            .flat_map(|l| &l.tiles)
            .map(Tile::bytes)
            .sum()
    }

    /// The level to sample when one canvas pixel covers `device_px` screen pixels: the
    /// smallest one still at least as sharp as the screen.
    pub fn level_for(&self, device_px: f32) -> usize {
        let k = (self.scale / device_px.max(1e-3)).log2().floor().max(0.) as usize;
        k.min(self.levels.len() - 1)
    }

    /// The raster without the levels sharper than `max_scale` (what a frame zoomed far
    /// in kept once the camera moved away), or None when there is nothing to drop.
    pub fn trimmed(&self, max_scale: f32) -> Option<Raster> {
        let keep = self
            .levels
            .iter()
            .position(|l| l.scale <= max_scale + 1e-3)
            .unwrap_or(self.levels.len() - 1);
        (keep > 0).then(|| Raster {
            levels: self.levels[keep..]
                .iter()
                .map(|l| Level {
                    scale: l.scale,
                    tiles: l.tiles.clone(),
                })
                .collect(),
            scale: self.levels[keep].scale,
            render_ms: self.render_ms,
            tile_ms: self.tile_ms,
        })
    }
}

/// The renderers' threads: below the UI thread's priority, so panning stays smooth
/// while frames render, and two short of the machine's cores.
pub fn pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| threads("lienzo", cores().saturating_sub(2).max(2)))
}

/// The threads that play animated frames, a third of the cores (2 to 8). A step paints
/// little: spread over every thread of `pool()` it takes twice the processor time and ends
/// no sooner. Apart from it, they don't wait behind the renders of a page that opens.
pub fn play_pool() -> &'static rayon::ThreadPool {
    static POOL: OnceLock<rayon::ThreadPool> = OnceLock::new();
    POOL.get_or_init(|| threads("lienzo-play", (cores() / 3).clamp(2, 8)))
}

fn cores() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get())
}

fn threads(name: &'static str, n: usize) -> rayon::ThreadPool {
    rayon::ThreadPoolBuilder::new()
        .num_threads(n)
        .thread_name(move |i| format!("{name}-{i}"))
        // the canvas catches a render's panic itself; anything else must not abort arakun
        .panic_handler(|_| {})
        .start_handler(|_| lower_priority())
        .build()
        .expect("the canvas render pool")
}

#[cfg(target_os = "linux")]
fn lower_priority() {
    // On Linux a thread's nice value is its own: this leaves the rest of arakun alone.
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS, tid, 10);
    }
}

#[cfg(not(target_os = "linux"))]
fn lower_priority() {}

pub fn options(base_url: Option<&str>, scale: f32) -> lienzo::embed::Options {
    static OPTS: OnceLock<lienzo::embed::Options> = OnceLock::new();
    let opts = OPTS.get_or_init(lienzo::embed::Options::default);
    lienzo::embed::Options {
        base_url: base_url.map(str::to_string),
        scale,
        ..opts.clone()
    }
}

/// The largest device scale a `w`×`h` frame renders at: lienzo paints the whole
/// viewport, so a big frame far in is capped near `MAX_PX` pixels.
pub fn max_scale(w: u32, h: u32) -> f32 {
    const MAX_PX: f32 = 40e6;
    let mut s = 8.;
    while s > 1. && (w as f32 * s) * (h as f32 * s) > MAX_PX {
        s /= 2.;
    }
    s
}

/// The device scale to render at so `device_px` screen pixels per canvas pixel stay
/// sharp: the next power of two, at least 1, at most `max_scale`.
pub fn scale_for(device_px: f32, w: u32, h: u32) -> f32 {
    let want = device_px.max(1.).log2().ceil().exp2();
    want.min(max_scale(w, h))
}

/// A frame's first render, and what plays it on when it moves.
pub struct First {
    pub raster: Raster,
    /// Some when something in the frame changes over time.
    pub player: Option<Player>,
    /// The page time of its next change.
    pub next_ms: Option<f64>,
}

/// Renders `html` in a `w`×`h` viewport (CSS px) at device scale `scale`, at page time
/// `t_ms`, and cuts the result. Runs on `pool()`.
pub fn rasterize(
    html: &str,
    w: u32,
    h: u32,
    base_url: Option<&str>,
    scale: f32,
    t_ms: f64,
) -> First {
    let t0 = Instant::now();
    let mut page = lienzo::embed::Page::new(html, &options(base_url, scale));
    let (rendered, activity) = page.render(w, h, t_ms);
    let render_ms = t0.elapsed().as_secs_f32() * 1000.;
    let t1 = Instant::now();
    let animated = activity.animated && activity.next_change_ms.is_some();
    let (levels, mips) = pyramid(
        &rendered.pixels,
        rendered.width,
        rendered.height,
        animated,
        rendered.scale,
    );
    let raster = Raster {
        levels,
        scale: rendered.scale,
        render_ms,
        tile_ms: t1.elapsed().as_secs_f32() * 1000.,
    };
    let player = animated.then(|| Player {
        page,
        regions: activity.regions,
        levels: raster
            .levels
            .iter()
            .map(|l| Level {
                scale: l.scale,
                tiles: l.tiles.clone(),
            })
            .collect(),
        last: Some(rendered),
        mips,
    });
    First {
        raster,
        player,
        next_ms: activity.next_change_ms,
    }
}

/// Renders `html` at exactly device scale `scale` (any value, such as 0.93), as one level
/// and no pyramid: what the canvas draws pixel for pixel once the camera holds still at a
/// zoom between the powers of two. Runs on `pool()`.
pub fn rasterize_exact(
    html: &str,
    w: u32,
    h: u32,
    base_url: Option<&str>,
    scale: f32,
    t_ms: f64,
) -> Raster {
    let t0 = Instant::now();
    let mut page = lienzo::embed::Page::new(html, &options(base_url, scale));
    let (rendered, _) = page.render(w, h, t_ms);
    let render_ms = t0.elapsed().as_secs_f32() * 1000.;
    let t1 = Instant::now();
    let tiles = cut(&rendered.pixels, rendered.width, rendered.height);
    Raster {
        levels: vec![Level {
            scale: rendered.scale,
            tiles,
        }],
        scale: rendered.scale,
        render_ms,
        tile_ms: t1.elapsed().as_secs_f32() * 1000.,
    }
}

/// A level's pixels: (pixels, width, height).
pub type Mip = (Vec<u32>, u32, u32);

/// The levels of a `w`×`h` image, and, with `keep`, the pixels of every level past the
/// first (what an animated frame halves again where it changes).
fn pyramid(px: &[u32], w: u32, h: u32, keep: bool, scale: f32) -> (Vec<Level>, Vec<Mip>) {
    let mut levels = vec![Level {
        scale,
        tiles: cut(px, w, h),
    }];
    let mut mips: Vec<Mip> = Vec::new();
    let mut last: Option<Mip> = None;
    let (mut lw, mut lh) = (w, h);
    let mut scale = scale;
    while lw.max(lh) > TILE {
        let next = match &last {
            Some((p, pw, ph)) => half(p, *pw, *ph),
            None => half(px, w, h),
        };
        (lw, lh) = (next.1, next.2);
        scale *= 0.5;
        levels.push(Level {
            scale,
            tiles: cut(&next.0, next.1, next.2),
        });
        if let Some(prev) = last.replace(next)
            && keep
        {
            mips.push(prev);
        }
    }
    if keep && let Some(l) = last {
        mips.push(l);
    }
    (levels, mips)
}

/// An animated frame between ticks: lienzo's page (parsed, images decoded, layout kept),
/// the last frame it drew and its pyramid, so a tick repaints only what moved.
pub struct Player {
    page: lienzo::embed::Page,
    /// The last frame, at level 0; `update` paints the next one over it.
    last: Option<lienzo::embed::Rendered>,
    /// Where the last frame can change, in page pixels.
    regions: Vec<lienzo::anim::Region>,
    /// Levels 1.. as pixels.
    mips: Vec<Mip>,
    levels: Vec<Level>,
}

// SAFETY: lienzo's page holds `Rc`s and a non-atomic DOM, all of them reachable only from
// inside the page (nothing in it is shared with another value or a thread-local). The
// canvas keeps each Player behind a Mutex and plays it from one pool thread at a time,
// so it moves between threads whole, never shared.
unsafe impl Send for Player {}

/// One tick of an animated frame.
pub struct Tick {
    pub raster: Raster,
    pub next_ms: Option<f64>,
    /// Tiles cut again, over every level.
    pub tiles: usize,
}

impl Player {
    /// The frame at page time `t_ms`: lienzo repaints the regions that moved since the
    /// last tick, and only the tiles meeting them are cut again (each level halved again
    /// just there), the rest shared with the last raster.
    pub fn tick(&mut self, t_ms: f64) -> Tick {
        let t0 = Instant::now();
        let last = self.last.take().expect("a Player keeps its last frame");
        let (w, h) = (last.width, last.height);
        let (frame, activity) = self.page.update(last, t_ms, &self.regions);
        let render_ms = t0.elapsed().as_secs_f32() * 1000.;
        let t1 = Instant::now();
        let mut dirty: Vec<PxRect> = Vec::new();
        for r in lienzo::anim::changed(&self.regions, &activity.regions) {
            let (l, t) = (
                r[0].clamp(0, w as i32) as u32,
                r[1].clamp(0, h as i32) as u32,
            );
            let (rr, b) = (
                r[2].clamp(0, w as i32) as u32,
                r[3].clamp(0, h as i32) as u32,
            );
            if rr > l && b > t {
                dirty.push(PxRect {
                    x: l,
                    y: t,
                    w: rr - l,
                    h: b - t,
                });
            }
        }
        self.regions = activity.regions;
        let tiles = recut(&mut self.levels, &mut self.mips, &frame.pixels, w, h, dirty);
        let levels = self
            .levels
            .iter()
            .map(|l| Level {
                scale: l.scale,
                tiles: l.tiles.clone(),
            })
            .collect();
        let scale = frame.scale;
        self.last = Some(frame);
        let next_ms = if activity.animated {
            activity.next_change_ms
        } else {
            None
        };
        Tick {
            raster: Raster {
                levels,
                scale,
                render_ms,
                tile_ms: t1.elapsed().as_secs_f32() * 1000.,
            },
            next_ms,
            tiles,
        }
    }
}

/// Brings `levels` up to date where the rects `dirty` of level 0 changed: level 0's
/// pixels are `px0` (`w`×`h`), each next level (its pixels in `mips[level - 1]`) is
/// halved again from the one above just there, and the tiles meeting a changed rect are
/// cut again; the rest stay shared. Returns how many tiles were cut.
pub(crate) fn recut(
    levels: &mut [Level],
    mips: &mut [Mip],
    px0: &[u32],
    w: u32,
    h: u32,
    mut dirty: Vec<PxRect>,
) -> usize {
    let mut tiles = 0;
    for li in 0..levels.len() {
        if li > 0 {
            // this level's pixels over the changed rects, from the level above
            let (mut dst, dw, dh) = std::mem::take(&mut mips[li - 1]);
            let (src, sw, sh): (&[u32], u32, u32) = if li == 1 {
                (px0, w, h)
            } else {
                let (p, pw, ph) = &mips[li - 2];
                (p, *pw, *ph)
            };
            for r in &mut dirty {
                let x1 = (r.x + r.w).div_ceil(2).min(dw);
                let y1 = (r.y + r.h).div_ceil(2).min(dh);
                *r = PxRect {
                    x: r.x / 2,
                    y: r.y / 2,
                    w: x1 - r.x / 2,
                    h: y1 - r.y / 2,
                };
                half_rect(src, sw, sh, &mut dst, dw, *r);
            }
            mips[li - 1] = (dst, dw, dh);
        }
        let (px, lw, lh): (&[u32], u32, u32) = if li == 0 {
            (px0, w, h)
        } else {
            let (p, pw, ph) = &mips[li - 1];
            (p, *pw, *ph)
        };
        let cols = lw.div_ceil(TILE);
        let level = &mut levels[li];
        let stale: Vec<usize> = (0..level.tiles.len())
            .filter(|&i| {
                let o = level.tiles[i].outer;
                dirty.iter().any(|d| {
                    d.x < o.x + o.w && o.x < d.x + d.w && d.y < o.y + o.h && o.y < d.y + d.h
                })
            })
            .collect();
        tiles += stale.len();
        let fresh: Vec<(usize, Tile)> = stale
            .into_par_iter()
            .map(|i| (i, tile(px, lw, lh, i as u32 % cols, i as u32 / cols)))
            .collect();
        for (i, t) in fresh {
            level.tiles[i] = t;
        }
    }
    tiles
}

/// The pixels of each of `raster`'s levels, put back together from its tiles (level 0
/// first, then what `recut` takes as `mips`).
pub fn pixels_of(raster: &Raster) -> Vec<Mip> {
    raster
        .levels
        .iter()
        .map(|l| {
            let (w, h) = l.tiles.iter().fold((0, 0), |(w, h), t| {
                (w.max(t.inner.x + t.inner.w), h.max(t.inner.y + t.inner.h))
            });
            let mut px = vec![0u32; (w * h) as usize];
            let cols = w.div_ceil(TILE).max(1);
            px.par_chunks_mut(w.max(1) as usize)
                .enumerate()
                .for_each(|(y, row)| {
                    let y = y as u32;
                    let ty = y / TILE;
                    for tx in 0..cols {
                        let Some(t) = l.tiles.get((ty * cols + tx) as usize) else {
                            continue;
                        };
                        let Some(bytes) = t.image.as_bytes(0) else {
                            continue;
                        };
                        let sy = (y - t.outer.y) as usize;
                        let sx = (t.inner.x - t.outer.x) as usize;
                        let from = (sy * t.outer.w as usize + sx) * 4;
                        let src = &bytes[from..from + t.inner.w as usize * 4];
                        let dst = &mut row[t.inner.x as usize..(t.inner.x + t.inner.w) as usize];
                        for (d, s) in dst.iter_mut().zip(src.as_chunks::<4>().0) {
                            *d = u32::from_le_bytes(*s);
                        }
                    }
                });
            (px, w, h)
        })
        .collect()
}

/// The tiles of a `w`×`h` image, row by row, as BGRA images with their gutters.
fn cut(px: &[u32], w: u32, h: u32) -> Vec<Tile> {
    let (cols, rows) = (w.div_ceil(TILE), h.div_ceil(TILE));
    (0..rows * cols)
        .into_par_iter()
        .map(|i| tile(px, w, h, i % cols, i / cols))
        .collect()
}

/// The tile in column `tx`, row `ty` of a `w`×`h` image.
fn tile(px: &[u32], w: u32, h: u32, tx: u32, ty: u32) -> Tile {
    let inner = PxRect {
        x: tx * TILE,
        y: ty * TILE,
        w: TILE.min(w - tx * TILE),
        h: TILE.min(h - ty * TILE),
    };
    let x0 = inner.x.saturating_sub(GUTTER);
    let y0 = inner.y.saturating_sub(GUTTER);
    let x1 = (inner.x + inner.w + GUTTER).min(w);
    let y1 = (inner.y + inner.h + GUTTER).min(h);
    let outer = PxRect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    };
    let mut bytes = Vec::with_capacity((outer.w * outer.h * 4) as usize);
    for y in y0..y1 {
        let row = &px[(y * w + x0) as usize..(y * w + x1) as usize];
        // 0xAARRGGBB little-endian is B, G, R, A: what GPUI's atlas holds.
        bytes.extend(row.iter().flat_map(|p| p.to_le_bytes()));
    }
    let buffer = image::RgbaImage::from_raw(outer.w, outer.h, bytes).expect("tile size");
    Tile {
        inner,
        outer,
        image: Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])),
    }
}

/// The image at half size: each pixel the mean of the 2×2 it covers (premultiplied, so
/// averaging is right), the last odd row or column repeated.
fn half(px: &[u32], w: u32, h: u32) -> (Vec<u32>, u32, u32) {
    let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
    let mut out = vec![0u32; (nw * nh) as usize];
    half_rect(
        px,
        w,
        h,
        &mut out,
        nw,
        PxRect {
            x: 0,
            y: 0,
            w: nw,
            h: nh,
        },
    );
    (out, nw, nh)
}

/// `half` of a `w`×`h` image written into `out` (the half image, `nw` wide) only over `r`.
fn half_rect(px: &[u32], w: u32, h: u32, out: &mut [u32], nw: u32, r: PxRect) {
    out.par_chunks_mut(nw as usize)
        .enumerate()
        .skip(r.y as usize)
        .take(r.h as usize)
        .for_each(|(y, row)| {
            let y0 = (2 * y as u32).min(h - 1) as usize;
            let y1 = (2 * y as u32 + 1).min(h - 1) as usize;
            for (x, out) in row
                .iter_mut()
                .enumerate()
                .skip(r.x as usize)
                .take(r.w as usize)
            {
                let x0 = (2 * x as u32).min(w - 1) as usize;
                let x1 = (2 * x as u32 + 1).min(w - 1) as usize;
                let w = w as usize;
                let quad = [
                    px[y0 * w + x0],
                    px[y0 * w + x1],
                    px[y1 * w + x0],
                    px[y1 * w + x1],
                ];
                let mut v = 0u32;
                for shift in [0, 8, 16, 24] {
                    let sum: u32 = quad.iter().map(|p| (p >> shift) & 0xFF).sum();
                    v |= ((sum + 2) / 4) << shift;
                }
                *out = v;
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halving_averages_and_keeps_odd_edges() {
        let px = [
            0xFF00_0000,
            0xFF00_00FF,
            0xFFFF_FFFF,
            0xFF00_0000,
            0xFF00_00FF,
            0xFFFF_FFFF,
        ];
        let (out, w, h) = half(&px, 3, 2);
        assert_eq!((w, h), (2, 1));
        assert_eq!(out[0], 0xFF00_0080);
        assert_eq!(out[1], 0xFFFF_FFFF);
    }

    #[test]
    fn a_tick_cuts_what_a_full_render_would() {
        // taller and wider than a tile, so there are levels to halve again
        let html = "<style>@keyframes m{to{transform:translate(700px,300px)}}i{display:block;width:40px;height:40px;\
                    background:#08f;animation:m 1s linear infinite}</style><body style='margin:0;background:#fe9'><i></i>";
        let (w, h) = (1100, 700);
        let first = rasterize(html, w, h, None, 1., 0.);
        let mut player = first.player.expect("the page moves");
        let tick = player.tick(370.);
        assert!(
            tick.tiles > 0
                && tick.tiles
                    < tick
                        .raster
                        .levels
                        .iter()
                        .map(|l| l.tiles.len())
                        .sum::<usize>()
        );
        let mut page = lienzo::embed::Page::new(html, &options(None, 1.));
        let (full, _) = page.render(w, h, 370.);
        let (levels, _) = pyramid(&full.pixels, w, h, false, 1.);
        assert_eq!(levels.len(), tick.raster.levels.len());
        for (a, b) in levels.iter().zip(&tick.raster.levels) {
            for (ta, tb) in a.tiles.iter().zip(&b.tiles) {
                assert_eq!(ta.image.as_bytes(0), tb.image.as_bytes(0));
            }
        }
    }

    #[test]
    fn a_device_scale_renders_more_pixels_and_picks_levels_by_it() {
        let html =
            "<body style='margin:0;background:#fff'><p style='font:20px sans-serif'>Hamburg</p>";
        let first = rasterize(html, 300, 200, None, 2., 0.);
        let r = &first.raster;
        assert_eq!(r.scale, 2.);
        let l0 = &r.levels[0];
        let (w, h) = l0.tiles.iter().fold((0, 0), |(w, h), t| {
            (w.max(t.inner.x + t.inner.w), h.max(t.inner.y + t.inner.h))
        });
        assert_eq!((w, h), (600, 400));
        assert_eq!(r.levels[1].scale, 1.);
        // 1.5 screen px per canvas px still needs level 0 (2x); 1x is level 1
        assert_eq!(r.level_for(1.5), 0);
        assert_eq!(r.level_for(1.), 1);
        assert_eq!(r.level_for(0.3), r.levels.len() - 1);
        let t = r.trimmed(1.).expect("level 0 is sharper than 1x");
        assert_eq!((t.scale, t.levels.len()), (1., r.levels.len() - 1));
        assert!(t.trimmed(1.).is_none());
    }

    #[test]
    fn render_scales_are_powers_of_two_within_the_cap() {
        assert_eq!(scale_for(0.2, 1440, 1024), 1.);
        assert_eq!(scale_for(1., 1440, 1024), 1.);
        assert_eq!(scale_for(1.01, 1440, 1024), 2.);
        assert_eq!(scale_for(3., 1440, 1024), 4.);
        // 1440×1024 at 8x is 94 M pixels: capped at 4x
        assert_eq!(scale_for(7., 1440, 1024), 4.);
        assert_eq!(scale_for(7., 120, 80), 8.);
    }

    /// `CANVAS_SMOKE=<exported folder> cargo test … -- --ignored smoke`: renders the first
    /// frame of every page at 1x and 2x and writes them to `$TMPDIR/canvas-smoke`. With
    /// `CANVAS_SMOKE_ALL=1`, every frame through `rasterize` at the scales in
    /// `CANVAS_SMOKE_SCALES` (`1,2,4`; 1 by default), and the ones that panic.
    #[test]
    #[ignore]
    fn smoke_an_exported_canvas() {
        let Ok(dir) = std::env::var("CANVAS_SMOKE") else {
            return;
        };
        let doc = crate::load::load(&dir).expect("the export loads");
        if std::env::var_os("CANVAS_SMOKE_ALL").is_some() {
            // every frame through `rasterize`, as the tab does: panics and times
            let scales: Vec<f32> = std::env::var("CANVAS_SMOKE_SCALES")
                .unwrap_or_else(|_| "1".into())
                .split(',')
                .filter_map(|s| s.trim().parse().ok())
                .collect();
            if std::env::var_os("CANVAS_SMOKE_PAR").is_some() {
                // every frame at every scale at once on the tab's pool, a few times over:
                // what only fails while other renders run
                let jobs: Vec<_> = (0..3)
                    .flat_map(|_| doc.pages.iter().flat_map(|p| &p.frames))
                    .flat_map(|f| scales.iter().map(move |&s| (f, s.min(max_scale(f.w, f.h)))))
                    .collect();
                let failed: Vec<String> = pool().install(|| {
                    jobs.par_iter()
                        .filter_map(|&(f, scale)| {
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                rasterize(&f.html, f.w, f.h, f.base_url.as_deref(), scale, 0.)
                            }))
                            .err()
                            .map(|_| format!("{} {}x{} @{scale}", f.id, f.w, f.h))
                        })
                        .collect()
                });
                eprintln!(
                    "{} renders at once, {} failed: {failed:#?}",
                    jobs.len(),
                    failed.len()
                );
                return;
            }
            let (mut ms, mut failed, mut animated) = (Vec::new(), Vec::new(), 0);
            for page in &doc.pages {
                for f in &page.frames {
                    for &scale in &scales {
                        // the tab never renders past the cap
                        let scale = scale.min(max_scale(f.w, f.h));
                        let t = Instant::now();
                        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            rasterize(&f.html, f.w, f.h, f.base_url.as_deref(), scale, 0.)
                        }));
                        ms.push(t.elapsed().as_secs_f32() * 1000.);
                        match r {
                            Ok(first) => {
                                animated += (scale == scales[0] && first.player.is_some()) as usize
                            }
                            Err(_) => failed.push(format!(
                                "{} / {} ({}) {}x{} @{scale}",
                                page.name, f.name, f.id, f.w, f.h
                            )),
                        }
                    }
                }
            }
            if ms.is_empty() {
                eprintln!("no HTML frames");
                return;
            }
            ms.sort_by(f32::total_cmp);
            let q = |p: f32| ms[((ms.len() - 1) as f32 * p) as usize];
            eprintln!(
                "{} renders: p50 {:.0} p90 {:.0} max {:.0} ms, {animated} animated, {} failed: {failed:#?}",
                ms.len(),
                q(0.5),
                q(0.9),
                q(1.),
                failed.len()
            );
            return;
        }
        let out = std::env::temp_dir().join("canvas-smoke");
        std::fs::create_dir_all(&out).unwrap();
        // `CANVAS_SMOKE_FRAME=<id>`: that frame instead, at the `CANVAS_SMOKE_SCALES`
        let only = std::env::var("CANVAS_SMOKE_FRAME").ok();
        let scales: Vec<f32> = std::env::var("CANVAS_SMOKE_SCALES")
            .unwrap_or_else(|_| "1,2".into())
            .split(',')
            .filter_map(|s| s.trim().parse().ok())
            .collect();
        for (pi, page) in doc.pages.iter().enumerate() {
            let f = match &only {
                Some(id) => page.frames.iter().find(|f| &f.id == id),
                None => page.frames.first(),
            };
            let Some(f) = f else {
                continue;
            };
            for &scale in &scales {
                let t = Instant::now();
                let mut p =
                    lienzo::embed::Page::new(&f.html, &options(f.base_url.as_deref(), scale));
                let (r, a) = p.render(f.w, f.h, 0.);
                let ms = t.elapsed().as_millis();
                let img = image::RgbaImage::from_raw(r.width, r.height, r.rgba()).unwrap();
                img.save(out.join(format!("p{pi:02}-{}-{scale}x.png", f.id)))
                    .unwrap();
                eprintln!(
                    "{:<40} {:<28} {}x{} @{scale}: {}x{} in {ms} ms{}",
                    page.name,
                    f.name,
                    f.w,
                    f.h,
                    r.width,
                    r.height,
                    if a.animated { " (animated)" } else { "" }
                );
            }
        }
    }

    /// `CANVAS_BENCH=<saved canvas> cargo test --profile release-local … -- --ignored
    /// _bench --nocapture` (`tools/bench/canvas.sh` runs it): what opening the canvas's
    /// largest page costs, as the tab does it. The files read, then every frame through
    /// `rasterize` at once on `pool()`, at 1x (the scale a whole page fits at) and at 2x
    /// (100 % on a HiDPI screen).
    #[test]
    #[ignore]
    fn open_bench() {
        let Ok(dir) = std::env::var("CANVAS_BENCH") else {
            return;
        };
        let ms = |t: Instant| t.elapsed().as_secs_f32() * 1000.;
        let t = Instant::now();
        let doc = crate::load::load(&dir).expect("the canvas loads");
        let load_ms = ms(t);
        let all: usize = doc.pages.iter().map(|p| p.frames.len()).sum();
        let largest = (0..doc.pages.len())
            .max_by_key(|&i| doc.pages[i].frames.len())
            .expect("a page");
        let canvas = crate::Canvas::page(&doc, largest);
        let frames: Vec<_> = canvas.frames.iter().filter(|f| !f.scene).collect();
        eprintln!(
            "open: {} frames on \"{}\" ({all} in the canvas), files read in {load_ms:.0} ms",
            frames.len(),
            canvas.name
        );
        for scale in [1., 2.] {
            let t0 = Instant::now();
            // (render ms, ms since the start when it was ready, tile bytes), None if it panicked
            let done: Vec<Option<(f32, f32, usize)>> = pool().install(|| {
                frames
                    .par_iter()
                    .map(|f| {
                        let base_url = f.base_url.as_deref().or(canvas.base_url.as_deref());
                        let s = f32::min(scale, max_scale(f.w, f.h));
                        let t = Instant::now();
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            rasterize(&f.html, f.w, f.h, base_url, s, 0.)
                        }))
                        .ok()
                        .map(|first| (ms(t), ms(t0), first.raster.bytes()))
                    })
                    .collect()
            });
            let ok: Vec<_> = done.iter().flatten().collect();
            let failed = done.len() - ok.len();
            let mut render: Vec<f32> = ok.iter().map(|d| d.0).collect();
            let mut ready: Vec<f32> = ok.iter().map(|d| d.1).collect();
            render.sort_by(f32::total_cmp);
            ready.sort_by(f32::total_cmp);
            let q = |v: &[f32], p: f32| {
                v.get(((v.len().max(1) - 1) as f32 * p).round() as usize)
                    .copied()
                    .unwrap_or(0.)
            };
            let slowest = done
                .iter()
                .zip(&frames)
                .filter_map(|(d, f)| d.map(|d| (d.0, f)))
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .map_or(String::new(), |(ms, f)| {
                    format!(", slowest {} {}×{} {ms:.0} ms", f.id, f.w, f.h)
                });
            let wall = q(&ready, 1.);
            eprintln!(
                "{scale}x on {} threads: first frame ready at {:.0} ms, half at {:.0}, all at {wall:.0} ms \
                 ({:.0} frames/s); a frame p50 {:.0} p95 {:.0} max {:.0} ms{slowest}; {:.0} MB of tiles; {failed} failed",
                pool().current_num_threads(),
                q(&ready, 0.),
                q(&ready, 0.5),
                ok.len() as f32 / (wall / 1000.).max(1e-3),
                q(&render, 0.5),
                q(&render, 0.95),
                q(&render, 1.),
                ok.iter().map(|d| d.2).sum::<usize>() as f32 / 1048576.,
            );
        }
    }

    #[test]
    fn tiles_cover_the_image_with_gutters_inside_it() {
        let (w, h) = (TILE + 7, 3);
        let px = vec![0xFF11_2233; (w * h) as usize];
        let tiles = cut(&px, w, h);
        assert_eq!(tiles.len(), 2);
        assert_eq!(
            tiles[0].outer,
            PxRect {
                x: 0,
                y: 0,
                w: TILE + 1,
                h: 3
            }
        );
        assert_eq!(
            tiles[1].inner,
            PxRect {
                x: TILE,
                y: 0,
                w: 7,
                h: 3
            }
        );
        assert_eq!(
            tiles[1].outer,
            PxRect {
                x: TILE - 1,
                y: 0,
                w: 8,
                h: 3
            }
        );
        assert_eq!(
            &tiles[0].image.as_bytes(0).unwrap()[..4],
            &[0x33, 0x22, 0x11, 0xFF]
        );
    }
}
