//! Exact renders: a frame rendered at exactly the screen's device pixels per canvas pixel
//! (the zoom times the window's scale factor, say 0.93 or 1.35) once the camera holds
//! still, and drawn pixel for pixel at a whole device pixel, as Chrome and Figma draw
//! text at the zoom.
//!
//! The raster's pyramid (`raster`) is rendered at powers of two, which the GPU resamples
//! to the zoom: fast while the camera moves, but at 0.95 every glyph is smeared over two
//! pixels. When the camera settles, the canvas asks for an exact render of each frame on
//! screen (and of the frames presenting keeps ready) and draws it in place of the
//! pyramid; it stays until the zoom changes and the camera has held still long enough to
//! drop what it no longer needs. Past `raster::max_scale` the sharp tiles (`sharp`)
//! render at the exact scale instead.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::RenderImage;

use crate::canvas::raster::{self, PxRect, Raster, Tile};
use crate::canvas::sharp::{FrameKey, Scale};

/// Exact renders kept in memory; past it the ones drawn longest ago go first.
pub const BUDGET: usize = 192 << 20;
/// Frames on screen given an exact render at once, nearest the middle first: far out, a
/// screen of small frames would keep the pool busy long after the camera stopped.
pub const FRAMES: usize = 24;
/// Frames whose longest side is shorter than this on screen (device px) keep the pyramid:
/// their text is too small to read either way.
const MIN_SIDE: f32 = 128.;

/// A rect on screen in logical px: left, top, right, bottom.
pub type ScreenRect = (f32, f32, f32, f32);

/// Whether a raster at `scale` draws a `w`×`h` frame pixel for pixel at `device` screen
/// pixels per canvas pixel: its size differs from the frame's by less than half a pixel.
pub fn matches(scale: f32, device: f32, w: u32, h: u32) -> bool {
    (scale - device).abs() * (w.max(h).max(1) as f32) < 0.5
}

/// The scale to render a `w`×`h` frame at exactly when the screen shows `device` pixels
/// per canvas pixel, or None when no exact render is needed: the pyramid already has a
/// level at that scale (`levels`) or renders one (a power of two from 1x up), the frame is
/// small on screen, or it is past `raster::max_scale` (the sharp tiles render at the exact
/// scale there).
pub fn exact_scale(device: f32, w: u32, h: u32, levels: &[f32]) -> Option<f32> {
    if device.is_nan() || device <= 0. || device * (w.max(h) as f32) < MIN_SIDE {
        return None;
    }
    if device > raster::max_scale(w, h) + 1e-3 {
        return None;
    }
    let pow2 = device >= 1. - 1e-4 && (device.log2() - device.log2().round()).abs() < 1e-4;
    if pow2 || levels.iter().any(|&s| matches(s, device, w, h)) {
        return None;
    }
    Some(device)
}

/// The whole device pixel a frame whose corner is at `x`,`y` on screen (logical px) is
/// drawn from, at scale factor `sf`. The pyramid's tiles snap each corner to the nearest
/// device pixel too, so swapping to the exact render moves nothing by half a pixel or more.
pub fn origin(x: f32, y: f32, sf: f32) -> (f32, f32) {
    ((x * sf).round(), (y * sf).round())
}

/// Where a tile of an exact render goes on screen (left, top, right, bottom, logical px)
/// when the frame is drawn from device pixel `origin`: one tile pixel per device pixel.
pub fn tile_rect(origin: (f32, f32), inner: PxRect, sf: f32) -> ScreenRect {
    let (ox, oy) = origin;
    (
        (ox + inner.x as f32) / sf,
        (oy + inner.y as f32) / sf,
        (ox + (inner.x + inner.w) as f32) / sf,
        (oy + (inner.y + inner.h) as f32) / sf,
    )
}

/// What an exact render of a `w`×`h` frame at `scale`, drawn from device pixel `origin`,
/// covers whole on screen (left, top, right, bottom, logical px): lienzo's last column
/// and row cover the page only in part when `w`×`scale` isn't whole, the rest of them
/// its white canvas, so they are cut off (a dark frame would get a grey edge).
pub fn clip(origin: (f32, f32), w: u32, h: u32, scale: f32, sf: f32) -> ScreenRect {
    let whole = |v: u32| (v as f32 * scale + 1e-3).floor();
    let (ox, oy) = origin;
    (ox / sf, oy / sf, (ox + whole(w)) / sf, (oy + whole(h)) / sf)
}

/// The tiles of exact render `raster` with their screen rects, for a frame whose corner
/// is at `x`,`y` on screen.
pub fn placed(raster: &Raster, x: f32, y: f32, sf: f32) -> Vec<(&Tile, ScreenRect)> {
    let o = origin(x, y, sf);
    raster.levels[0]
        .tiles
        .iter()
        .map(|t| (t, tile_rect(o, t.inner, sf)))
        .collect()
}

struct Entry {
    scale: f32,
    raster: Arc<Raster>,
    used: u64,
}

/// The exact renders, one per frame content: the one for the zoom it was rendered at.
pub struct Exact {
    entries: HashMap<FrameKey, Entry>,
    /// The frames rendering, and at what scale (one render per frame at a time).
    in_flight: HashMap<FrameKey, Scale>,
    /// Renders lienzo could not make: not asked again.
    failed: HashSet<(FrameKey, Scale)>,
    bytes: usize,
    /// `BUDGET`, smaller in tests.
    budget: usize,
    clock: u64,
    /// Dropped renders' tile images, for the atlas to drop.
    retired: Vec<Arc<RenderImage>>,
    /// Renders landed, and their milliseconds, since the last `--stats`.
    pub rendered: Vec<f32>,
}

impl Default for Exact {
    fn default() -> Exact {
        Exact {
            entries: HashMap::new(),
            in_flight: HashMap::new(),
            failed: HashSet::new(),
            bytes: 0,
            budget: BUDGET,
            clock: 0,
            retired: Vec::new(),
            rendered: Vec::new(),
        }
    }
}

impl Exact {
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn count(&self) -> usize {
        self.entries.len()
    }

    /// The exact render of `frame` that draws it pixel for pixel at `device`, if there is
    /// one (it counts as used now).
    pub fn get(&mut self, frame: &FrameKey, device: f32) -> Option<Arc<Raster>> {
        self.clock += 1;
        let clock = self.clock;
        let e = self.entries.get_mut(frame)?;
        if !matches(e.scale, device, frame.w, frame.h) {
            return None;
        }
        e.used = clock;
        Some(e.raster.clone())
    }

    /// The scale of `frame`'s exact render, if it has one.
    pub fn scale_of(&self, frame: &FrameKey) -> Option<f32> {
        self.entries.get(frame).map(|e| e.scale)
    }

    /// Whether `frame` should start rendering at `scale`: it has no render that matches,
    /// none is in flight, and lienzo didn't fail at it before.
    pub fn wants(&self, frame: &FrameKey, scale: f32) -> bool {
        let has = self
            .entries
            .get(frame)
            .is_some_and(|e| matches(e.scale, scale, frame.w, frame.h));
        !has && !self.in_flight.contains_key(frame)
            && !self.failed.contains(&(frame.clone(), Scale::of(scale)))
    }

    pub fn busy(&self, frame: &FrameKey) -> bool {
        self.in_flight.contains_key(frame)
    }

    pub fn start(&mut self, frame: FrameKey, scale: f32) {
        self.in_flight.insert(frame, Scale::of(scale));
    }

    /// A render ended: its raster, or None when lienzo failed. `live`: its frame still
    /// shows that content. Replaces the frame's render before it.
    pub fn landed(&mut self, frame: FrameKey, scale: f32, raster: Option<Raster>, live: bool) {
        self.in_flight.remove(&frame);
        let Some(raster) = raster else {
            self.failed.insert((frame, Scale::of(scale)));
            return;
        };
        self.rendered.push(raster.render_ms + raster.tile_ms);
        if !live {
            self.retire(&raster);
            return;
        }
        self.clock += 1;
        self.bytes += raster.bytes();
        let entry = Entry {
            scale,
            raster: Arc::new(raster),
            used: self.clock,
        };
        if let Some(old) = self.entries.insert(frame, entry) {
            self.bytes -= old.raster.bytes();
            self.retire(&old.raster);
        }
        self.evict();
    }

    /// Drops the renders `keep` (frame, scale) no longer wants: the camera held still at
    /// another zoom, or the frame left the screen.
    pub fn keep_only(&mut self, keep: impl Fn(&FrameKey, f32) -> bool) {
        let gone: Vec<FrameKey> = self
            .entries
            .iter()
            .filter(|(k, e)| !keep(k, e.scale))
            .map(|(k, _)| k.clone())
            .collect();
        for k in gone {
            self.remove(&k);
        }
    }

    /// Drops what frames no longer show: renders of content that changed or left.
    pub fn retain(&mut self, live: impl Fn(&FrameKey) -> bool) {
        self.keep_only(|k, _| live(k));
        self.failed.retain(|(k, _)| live(k));
    }

    /// Everything, for another canvas (the atlas is cleared with it). Renders in flight
    /// land as not live.
    pub fn clear(&mut self) {
        *self = Exact {
            budget: self.budget,
            rendered: std::mem::take(&mut self.rendered),
            ..Exact::default()
        };
    }

    pub fn take_retired(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.retired)
    }

    fn remove(&mut self, k: &FrameKey) {
        if let Some(e) = self.entries.remove(k) {
            self.bytes -= e.raster.bytes();
            self.retire(&e.raster);
        }
    }

    fn retire(&mut self, raster: &Raster) {
        self.retired.extend(
            raster
                .levels
                .iter()
                .flat_map(|l| &l.tiles)
                .map(|t| t.image.clone()),
        );
    }

    /// Past the budget: the renders drawn longest ago go first.
    fn evict(&mut self) {
        while self.bytes > self.budget {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, e)| e.used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.remove(&oldest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Frame;
    use crate::canvas::raster::Level;

    fn frame(id: &str, w: u32, h: u32) -> FrameKey {
        FrameKey::of(
            &Frame {
                id: id.into(),
                name: id.into(),
                x: 0.,
                y: 0.,
                w,
                h,
                html: "<p>x</p>".into(),
                base_url: None,
                loaded: true,
                scene: false,
                locked: false,
            },
            None,
        )
    }

    fn fake(scale: f32, px: u32) -> Raster {
        let tile = Tile {
            inner: PxRect {
                x: 0,
                y: 0,
                w: px,
                h: px,
            },
            outer: PxRect {
                x: 0,
                y: 0,
                w: px,
                h: px,
            },
            image: Arc::new(RenderImage::new(vec![image::Frame::new(
                image::RgbaImage::new(px, px),
            )])),
        };
        Raster {
            levels: vec![Level {
                scale,
                tiles: vec![tile],
            }],
            scale,
            render_ms: 0.,
            tile_ms: 0.,
        }
    }

    #[test]
    fn an_exact_render_is_asked_for_between_the_pyramids_scales() {
        // 1280×1100 fitted to a 1080 px tall stage on a 1x screen: 0.98, between 1x and ½x
        assert_eq!(exact_scale(0.98, 1280, 1100, &[1., 0.5]), Some(0.98));
        assert_eq!(exact_scale(1.35, 1280, 1100, &[2., 1., 0.5]), Some(1.35));
        // the pyramid has it: 100 %, or 50 % on a 1x screen
        assert_eq!(exact_scale(1., 1280, 1100, &[1., 0.5]), None);
        assert_eq!(exact_scale(0.5, 1280, 1100, &[1., 0.5]), None);
        // within half a pixel of a level is that level
        assert_eq!(exact_scale(1.0003, 1280, 1100, &[1.]), None);
        // a power of two from 1x up is what the pyramid renders next
        assert_eq!(exact_scale(2., 1280, 1100, &[1.]), None);
        // ½x of a frame too small to have a ½x level: rendered exactly
        assert_eq!(exact_scale(0.5, 400, 300, &[1.]), Some(0.5));
        // tiny on screen: not worth a render
        assert_eq!(exact_scale(0.05, 1280, 1100, &[1.]), None);
        // past the raster's cap the sharp tiles render at the exact scale
        assert_eq!(exact_scale(3., 1440, 4000, &[2.]), None);
    }

    #[test]
    fn an_exact_render_draws_pixel_for_pixel_from_a_whole_device_pixel() {
        // a frame's corner half a pixel off on a 1x screen and on a 1.25x one
        for sf in [1., 1.25, 1.5, 2.] {
            let (x, y) = (320.37, 7.5);
            let o = origin(x, y, sf);
            assert_eq!(o, ((x * sf).round(), (y * sf).round()));
            assert!(((o.0 / sf) - x).abs() * sf <= 0.5 && ((o.1 / sf) - y).abs() * sf <= 0.5);
            let inner = PxRect {
                x: 510,
                y: 1020,
                w: 510,
                h: 77,
            };
            let r = tile_rect(o, inner, sf);
            // every edge on a whole device pixel, and the tile's size in device pixels
            for v in [r.0, r.1, r.2, r.3] {
                let d = v * sf;
                assert!((d - d.round()).abs() < 1e-3, "{d} at {sf}");
            }
            assert!(((r.2 - r.0) * sf - 510.).abs() < 1e-3);
            assert!(((r.3 - r.1) * sf - 77.).abs() < 1e-3);
        }
        // 1280 × 0.98 is 1254.4: lienzo's 1255th column is part white, so it's cut
        assert_eq!(
            clip((332., 0.), 1280, 1100, 0.98, 1.),
            (332., 0., 332. + 1254., 1078.)
        );
        assert_eq!(clip((10., 20.), 100, 50, 2., 2.), (5., 10., 105., 60.));
        assert!(matches(0.98, 0.98, 1280, 1100));
        // a zoom of 0.98 against a render at 0.97: 12.8 px off over the frame
        assert!(!matches(0.97, 0.98, 1280, 1100));
    }

    #[test]
    fn renders_are_kept_for_their_zoom_and_dropped_after_it() {
        let mut e = Exact::default();
        let a = frame("a", 1280, 1100);
        let b = frame("b", 1280, 1100);
        assert!(e.wants(&a, 0.98));
        e.start(a.clone(), 0.98);
        assert!(!e.wants(&a, 0.98) && e.busy(&a));
        e.landed(a.clone(), 0.98, Some(fake(0.98, 8)), true);
        assert!(e.get(&a, 0.98).is_some());
        // another zoom: not drawn, but kept until the camera settles there
        assert!(e.get(&a, 0.9).is_none());
        assert!(e.wants(&a, 0.9));
        assert_eq!(e.scale_of(&a), Some(0.98));
        e.keep_only(|k, s| *k == a && matches(s, 0.9, k.w, k.h));
        assert_eq!(e.count(), 0);
        assert_eq!(e.take_retired().len(), 1);
        // a render of content that changed while it rendered is dropped
        e.start(b.clone(), 0.98);
        e.landed(b.clone(), 0.98, Some(fake(0.98, 8)), false);
        assert_eq!((e.count(), e.take_retired().len()), (0, 1));
        // a failure isn't asked for again at that scale
        e.start(b.clone(), 0.7);
        e.landed(b.clone(), 0.7, None, true);
        assert!(!e.wants(&b, 0.7) && e.wants(&b, 0.6));
        // the budget drops the render drawn longest ago
        e.budget = 2 * 16 * 16 * 4;
        for (k, s) in [(&a, 0.9), (&b, 0.9)] {
            e.landed(k.clone(), s, Some(fake(s, 16)), true);
        }
        assert!(e.get(&a, 0.9).is_some());
        let c = frame("c", 1280, 1100);
        e.landed(c.clone(), 0.9, Some(fake(0.9, 16)), true);
        assert!(e.bytes() <= e.budget && e.count() == 2);
        assert!(e.get(&b, 0.9).is_none() && e.get(&a, 0.9).is_some());
    }
}
