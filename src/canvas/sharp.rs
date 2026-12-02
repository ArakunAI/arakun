//! The sharp layer: tiles of a frame rendered at the zoom's own scale where its whole-frame
//! raster falls short, as map engines tile a map.
//!
//! A frame's raster (`raster::rasterize`) covers all of it, so a big frame is capped near
//! `raster::max_scale` (a 1440×4000 frame at 2x) while the camera zooms to 8 × the screen's
//! scale. Past that cap the canvas asks for fixed tiles of `TILE` device pixels at the zoom's
//! exact device scale (any value, not a power of two: drawn pixel for pixel, as Chrome draws
//! text at the zoom), only those meeting the viewport, nearest the middle first. lienzo lays the
//! frame out and records it once per (frame, version, scale) (`Recording`), and each tile
//! paints only its own pixels from it. Tiles stay in an LRU under `BUDGET` bytes, so panning
//! at a high zoom reuses them; a tile that leaves the viewport before its job starts is
//! dropped.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use gpui::RenderImage;

use crate::canvas::Frame;
use crate::canvas::raster::{self, PxRect, Tile};

/// A tile's side in device pixels, without its gutter: with it the image is 512 px square,
/// as the raster's tiles are.
pub const TILE: u32 = raster::TILE;
/// Pixels of the neighbouring tiles around each tile, so bilinear sampling at its edge reads
/// real content.
const GUTTER: u32 = 1;
/// Tile bytes kept in memory; past it the tiles used longest ago (not wanted now) go first.
pub const BUDGET: usize = 256 << 20;
/// Recorded frames kept for more tiles.
const RECORDINGS: usize = 6;
/// Sharp jobs (recordings and tiles) on the pool at once: each tile already spreads over it.
pub const JOBS: usize = 4;
/// The sharpest scale asked for (zoom 800 % on a 3x screen is 24).
const SCALE_MAX: f32 = 32.;

/// A device scale as a key: its exact `f32`, so tiles at one zoom never stand for another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Scale(u32);

impl Scale {
    pub fn of(scale: f32) -> Scale {
        Scale(scale.to_bits())
    }

    pub fn get(self) -> f32 {
        f32::from_bits(self.0)
    }
}

impl PartialOrd for Scale {
    fn partial_cmp(&self, o: &Scale) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Scale {
    fn cmp(&self, o: &Scale) -> std::cmp::Ordering {
        self.get().total_cmp(&o.get())
    }
}

/// The pixel size of `v` CSS px at `scale`, as lienzo sizes its output.
pub fn device_len(v: u32, scale: f32) -> u32 {
    lienzo::render2::device_size(v as i32, 1, scale).0.max(0) as u32
}

/// The scale to render tiles at when one canvas pixel covers `device_px` screen pixels:
/// exactly that (so a tile draws pixel for pixel), when the frame's raster (at
/// `raster_scale`, which can't go past `base_max`) is blurrier than that.
pub fn sharp_scale(device_px: f32, raster_scale: f32, base_max: f32) -> Option<Scale> {
    let want = device_px.min(SCALE_MAX);
    (want > base_max + 1e-3 && want > raster_scale + 1e-3).then_some(Scale::of(want))
}

/// The order to draw a frame's sharp tiles in when the ones at `scale` don't cover the
/// screen yet: the scales it `has` (smallest first) that stand in for them, under
/// `scale` itself, which comes last. Coarser ones first, then the sharper ones left
/// from a zoom out (sharpest last, at most 4× past `scale`), so the best of what's here
/// ends on top. Scales at or under the raster's are left out: the raster is that.
pub fn ladder(scale: Scale, raster_scale: f32, has: &[Scale]) -> Vec<Scale> {
    let mut out: Vec<Scale> = has
        .iter()
        .copied()
        .filter(|&s| s < scale && s.get() > raster_scale + 1e-3)
        .collect();
    out.extend(
        has.iter()
            .copied()
            .filter(|&s| s > scale && s.get() <= scale.get() * 4.),
    );
    out.push(scale);
    out
}

/// A frame's content as rendered: its id, HTML, size and the URL its relative links
/// resolve against. A live edit or a resize makes another key, so its old tiles are
/// never shown for the new content. Equal by the HTML's pointer, which the key keeps
/// alive.
#[derive(Clone)]
pub struct FrameKey {
    pub id: Arc<str>,
    html: Arc<str>,
    pub w: u32,
    pub h: u32,
    base_url: Option<Arc<str>>,
}

impl FrameKey {
    pub fn of(f: &Frame, base_url: Option<&str>) -> FrameKey {
        FrameKey {
            id: f.id.as_str().into(),
            html: f.html.clone(),
            w: f.w,
            h: f.h,
            base_url: f.base_url.as_deref().or(base_url).map(Into::into),
        }
    }
}

impl PartialEq for FrameKey {
    fn eq(&self, o: &FrameKey) -> bool {
        self.id == o.id
            && Arc::ptr_eq(&self.html, &o.html)
            && (self.w, self.h) == (o.w, o.h)
            && self.base_url == o.base_url
    }
}

impl Eq for FrameKey {}

impl Hash for FrameKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
        (Arc::as_ptr(&self.html) as *const u8 as usize).hash(state);
        (self.w, self.h).hash(state);
        self.base_url.hash(state);
    }
}

/// A frame recorded at a scale.
pub type RecKey = (FrameKey, Scale);

#[derive(Clone, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub frame: FrameKey,
    pub scale: Scale,
    pub tx: u32,
    pub ty: u32,
}

impl TileKey {
    fn rec(&self) -> RecKey {
        (self.frame.clone(), self.scale)
    }

    /// What the tile shows, in the frame's device pixels at its scale.
    pub fn rect(&self) -> PxRect {
        tile_rect(self.frame.w, self.frame.h, self.scale, self.tx, self.ty)
    }
}

/// Tile (`tx`, `ty`) of a `w`×`h` frame at `scale`, in device pixels, cut at the frame's edge.
pub fn tile_rect(w: u32, h: u32, scale: Scale, tx: u32, ty: u32) -> PxRect {
    let (dw, dh) = (device_len(w, scale.get()), device_len(h, scale.get()));
    let (x, y) = (tx * TILE, ty * TILE);
    PxRect {
        x,
        y,
        w: TILE.min(dw.saturating_sub(x)),
        h: TILE.min(dh.saturating_sub(y)),
    }
}

/// The tiles of a `w`×`h` frame at `scale` that meet `vis` (x0, y0, x1, y1 in the frame's
/// CSS px), row by row.
pub fn visible_tiles(w: u32, h: u32, scale: Scale, vis: (f32, f32, f32, f32)) -> Vec<(u32, u32)> {
    let s = scale.get();
    let (dw, dh) = (device_len(w, s), device_len(h, s));
    if dw == 0 || dh == 0 {
        return Vec::new();
    }
    let cell = |v: f32, max: u32| ((v * s).max(0.) as u32).min(max - 1) / TILE;
    let (x0, y0) = (cell(vis.0, dw), cell(vis.1, dh));
    let (x1, y1) = (cell(vis.2 - 1e-3, dw), cell(vis.3 - 1e-3, dh));
    if vis.2 <= vis.0 || vis.3 <= vis.1 {
        return Vec::new();
    }
    (y0..=y1)
        .flat_map(|ty| (x0..=x1).map(move |tx| (tx, ty)))
        .collect()
}

/// What to start on the pool.
pub enum Job {
    /// Lay the frame out and record it at the scale.
    Record(RecKey),
    /// Paint a tile from its recording; the flag is set when the tile is no longer wanted.
    Tile(TileKey, Arc<lienzo::embed::Recorded>, Arc<AtomicBool>),
}

struct Cached {
    tile: Tile,
    used: u64,
}

/// What `arakun canvas --stats` prints about the sharp layer since the last call.
#[derive(Default)]
pub struct Stats {
    pub tiles: u32,
    /// Milliseconds per tile painted, and per frame recorded.
    pub tile_ms: Vec<f32>,
    pub record_ms: Vec<f32>,
    /// Wanted tiles found in the cache, and those that had to render.
    pub hits: u32,
    pub misses: u32,
    pub cancelled: u32,
}

pub struct Sharp {
    tiles: HashMap<TileKey, Cached>,
    bytes: usize,
    /// `BUDGET`, smaller in tests.
    budget: usize,
    clock: u64,
    recordings: HashMap<RecKey, (Arc<lienzo::embed::Recorded>, u64)>,
    recording: HashSet<RecKey>,
    /// Frames lienzo could not record at a scale: not asked again.
    failed: HashSet<RecKey>,
    in_flight: HashMap<TileKey, Arc<AtomicBool>>,
    /// The tiles the viewport wants, nearest the middle first.
    wanted: Vec<TileKey>,
    /// Evicted tiles' images, for the atlas to drop.
    retired: Vec<Arc<RenderImage>>,
    pub stats: Stats,
}

impl Default for Sharp {
    fn default() -> Sharp {
        Sharp {
            tiles: HashMap::new(),
            bytes: 0,
            budget: BUDGET,
            clock: 0,
            recordings: HashMap::new(),
            recording: HashSet::new(),
            failed: HashSet::new(),
            in_flight: HashMap::new(),
            wanted: Vec::new(),
            retired: Vec::new(),
            stats: Stats::default(),
        }
    }
}

impl Sharp {
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn count(&self) -> usize {
        self.tiles.len()
    }

    /// The tile, if it is here (it counts as used now).
    pub fn get(&mut self, key: &TileKey) -> Option<&Tile> {
        self.clock += 1;
        let clock = self.clock;
        self.tiles.get_mut(key).map(|c| {
            c.used = clock;
            &c.tile
        })
    }

    /// The tile, if it is here, without counting it as used.
    pub fn peek(&self, key: &TileKey) -> Option<&Tile> {
        self.tiles.get(key).map(|c| &c.tile)
    }

    /// The scales `frame` has tiles at, smallest first.
    pub fn scales(&self, frame: &FrameKey) -> Vec<Scale> {
        let mut out: Vec<Scale> = self
            .tiles
            .keys()
            .filter(|k| k.frame == *frame)
            .map(|k| k.scale)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Sets the tiles the viewport wants, nearest first: tiles in flight that left it are
    /// cancelled. Returns false when nothing changed.
    pub fn want(&mut self, mut wanted: Vec<TileKey>) -> bool {
        // what the budget holds with room to spare, so wanted tiles never evict each other
        let tile_bytes = ((TILE + 2 * GUTTER) * (TILE + 2 * GUTTER) * 4) as usize;
        wanted.truncate((self.budget / tile_bytes * 3 / 4).max(1));
        if wanted == self.wanted {
            return false;
        }
        let set: HashSet<&TileKey> = wanted.iter().collect();
        for (k, cancel) in &self.in_flight {
            if !set.contains(k) && !cancel.swap(true, Ordering::Relaxed) {
                self.stats.cancelled += 1;
            }
        }
        let old: HashSet<&TileKey> = self.wanted.iter().collect();
        self.clock += 1;
        for k in wanted.iter().filter(|k| !old.contains(k)) {
            match self.tiles.get_mut(k) {
                Some(c) => {
                    c.used = self.clock;
                    self.stats.hits += 1;
                }
                None => self.stats.misses += 1,
            }
        }
        self.wanted = wanted;
        true
    }

    /// The jobs to start with `free` slots: the wanted tiles missing, nearest first, each
    /// once its frame is recorded (one recording job per frame and scale).
    pub fn next_jobs(&mut self) -> Vec<Job> {
        let mut free = JOBS.saturating_sub(self.in_flight.len() + self.recording.len());
        let mut jobs = Vec::new();
        self.clock += 1;
        let mut i = 0;
        while free > 0 && i < self.wanted.len() {
            let k = &self.wanted[i];
            i += 1;
            if self.tiles.contains_key(k) || self.in_flight.contains_key(k) {
                continue;
            }
            let rk = k.rec();
            if self.failed.contains(&rk) || self.recording.contains(&rk) {
                continue;
            }
            match self.recordings.get_mut(&rk) {
                Some((rec, used)) => {
                    *used = self.clock;
                    let cancel = Arc::new(AtomicBool::new(false));
                    self.in_flight.insert(k.clone(), cancel.clone());
                    jobs.push(Job::Tile(k.clone(), rec.clone(), cancel));
                }
                None => {
                    self.recording.insert(rk.clone());
                    jobs.push(Job::Record(rk));
                }
            }
            free -= 1;
        }
        jobs
    }

    /// A recording landed (None: lienzo failed on it).
    pub fn recorded(&mut self, key: RecKey, rec: Option<Arc<lienzo::embed::Recorded>>, ms: f32) {
        self.recording.remove(&key);
        let Some(rec) = rec else {
            self.failed.insert(key);
            return;
        };
        self.stats.record_ms.push(ms);
        self.clock += 1;
        self.recordings.insert(key, (rec, self.clock));
        while self.recordings.len() > RECORDINGS {
            let Some(oldest) = self
                .recordings
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.recordings.remove(&oldest);
        }
    }

    /// A tile job ended: its tile, or None when it was cancelled or failed. `live`: its
    /// frame still shows that content (not edited or gone while it painted). Returns
    /// whether a tile the viewport wants arrived.
    pub fn landed(&mut self, key: TileKey, tile: Option<Tile>, ms: f32, live: bool) -> bool {
        self.in_flight.remove(&key);
        let Some(tile) = tile else { return false };
        self.stats.tiles += 1;
        self.stats.tile_ms.push(ms);
        if !live {
            self.retired.push(tile.image);
            return false;
        }
        self.clock += 1;
        self.bytes += tile.bytes();
        if let Some(old) = self.tiles.insert(
            key.clone(),
            Cached {
                tile,
                used: self.clock,
            },
        ) {
            self.bytes -= old.tile.bytes();
            self.retired.push(old.tile.image);
        }
        self.evict();
        self.wanted.contains(&key)
    }

    /// Past the budget: tiles not wanted, used longest ago first, then the wanted ones
    /// farthest from the middle.
    fn evict(&mut self) {
        if self.bytes <= self.budget {
            return;
        }
        let rank: HashMap<&TileKey, usize> = self
            .wanted
            .iter()
            .enumerate()
            .map(|(i, k)| (k, i))
            .collect();
        // (wanted, then when used or how far from the middle)
        let mut order: Vec<(bool, u64, TileKey)> = self
            .tiles
            .iter()
            .map(|(k, c)| match rank.get(k) {
                Some(&r) => (true, (usize::MAX - r) as u64, k.clone()),
                None => (false, c.used, k.clone()),
            })
            .collect();
        order.sort_by_key(|a| (a.0, a.1));
        for (_, _, k) in order {
            if self.bytes <= self.budget * 9 / 10 {
                break;
            }
            self.remove(&k);
        }
    }

    fn remove(&mut self, k: &TileKey) {
        if let Some(c) = self.tiles.remove(k) {
            self.bytes -= c.tile.bytes();
            self.retired.push(c.tile.image);
        }
    }

    /// Drops what frames no longer show: tiles and recordings of content that changed or
    /// left (`live` says which frame keys still stand).
    pub fn retain(&mut self, live: impl Fn(&FrameKey) -> bool) {
        let gone: Vec<TileKey> = self
            .tiles
            .keys()
            .filter(|k| !live(&k.frame))
            .cloned()
            .collect();
        for k in gone {
            self.remove(&k);
        }
        self.recordings.retain(|(f, _), _| live(f));
        self.failed.retain(|(f, _)| live(f));
        self.wanted.retain(|k| live(&k.frame));
        for (k, cancel) in &self.in_flight {
            if !live(&k.frame) {
                cancel.store(true, Ordering::Relaxed);
            }
        }
    }

    /// The camera zoomed out on `frame`: its tiles sharper than `scale` (None: it needs
    /// none) and their recordings go.
    pub fn drop_above(&mut self, frame: &FrameKey, scale: Option<Scale>) {
        self.drop_where(frame, |s| scale.is_none_or(|k| s > k));
    }

    /// The tiles of `frame` at `scale` all cover the screen: every other scale (a zoom
    /// before, coarser or sharper) and its recording goes.
    pub fn drop_others(&mut self, frame: &FrameKey, scale: Scale) {
        self.drop_where(frame, |s| s != scale);
    }

    fn drop_where(&mut self, frame: &FrameKey, gone: impl Fn(Scale) -> bool) {
        let keys: Vec<TileKey> = self
            .tiles
            .keys()
            .filter(|k| k.frame == *frame && gone(k.scale))
            .cloned()
            .collect();
        for k in keys {
            self.remove(&k);
        }
        self.recordings.retain(|(f, s), _| f != frame || !gone(*s));
    }

    /// Everything, for another canvas (the atlas is cleared with it).
    pub fn clear(&mut self) {
        for cancel in self.in_flight.values() {
            cancel.store(true, Ordering::Relaxed);
        }
        *self = Sharp {
            stats: std::mem::take(&mut self.stats),
            budget: self.budget,
            ..Sharp::default()
        };
    }

    pub fn take_retired(&mut self) -> Vec<Arc<RenderImage>> {
        std::mem::take(&mut self.retired)
    }

    /// The `--stats` line; starts a new sample.
    pub fn take_stats(&mut self) -> String {
        let mut st = std::mem::take(&mut self.stats);
        for v in [&mut st.tile_ms, &mut st.record_ms] {
            v.sort_by(f32::total_cmp);
        }
        let q = |v: &[f32], p: f32| {
            if v.is_empty() {
                0.
            } else {
                v[((v.len() - 1) as f32 * p).round() as usize]
            }
        };
        format!(
            // l10n: timings for `arakun canvas` and the benchmarks.
            "sharp tiles: {n} rendered, p50 {t50:.1} p90 {t90:.1} max {tmax:.1} ms a tile; {nr} recordings, p50 {r50:.0} ms; \
             cache {cached} tiles, {mb:.0} MB; hits {hits}, misses {misses}, cancelled {cancelled}",
            n = st.tiles,
            t50 = q(&st.tile_ms, 0.5),
            t90 = q(&st.tile_ms, 0.9),
            tmax = q(&st.tile_ms, 1.),
            nr = st.record_ms.len(),
            r50 = q(&st.record_ms, 0.5),
            cached = self.count(),
            mb = self.bytes() as f32 / 1048576.,
            hits = st.hits,
            misses = st.misses,
            cancelled = st.cancelled,
        )
    }
}

/// Lays out and records a frame at `scale` and page time `t_ms`. Runs on `raster::pool()`.
pub fn record(key: &RecKey, t_ms: f64) -> lienzo::embed::Recorded {
    let (f, scale) = key;
    let mut page = lienzo::embed::Page::new(
        &f.html,
        &raster::options(f.base_url.as_deref(), scale.get()),
    );
    page.record(f.w, f.h, t_ms, scale.get())
}

/// Paints tile `key` from its recording, with its gutter. Runs on `raster::pool()`.
pub fn paint(key: &TileKey, rec: &lienzo::embed::Recorded) -> Tile {
    let inner = key.rect();
    let (dw, dh) = rec.size();
    let x0 = inner.x.saturating_sub(GUTTER);
    let y0 = inner.y.saturating_sub(GUTTER);
    let x1 = (inner.x + inner.w + GUTTER).min(dw);
    let y1 = (inner.y + inner.h + GUTTER).min(dh);
    let r = rec.render_region([x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)]);
    let outer = PxRect {
        x: r.origin[0],
        y: r.origin[1],
        w: r.width,
        h: r.height,
    };
    // 0xAARRGGBB little-endian is B, G, R, A: what GPUI's atlas holds
    let bytes: Vec<u8> = r.pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
    let buffer = image::RgbaImage::from_raw(outer.w.max(1), outer.h.max(1), bytes)
        .unwrap_or_else(|| image::RgbaImage::new(1, 1));
    Tile {
        inner,
        outer,
        image: Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])),
    }
}

/// `paint` timed, unless `cancel` was set before it started.
pub fn paint_timed(
    key: &TileKey,
    rec: &lienzo::embed::Recorded,
    cancel: &AtomicBool,
) -> Option<(Tile, f32)> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let t = Instant::now();
    let tile = paint(key, rec);
    Some((tile, t.elapsed().as_secs_f32() * 1000.))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(id: &str, html: &str, w: u32, h: u32) -> Frame {
        Frame {
            id: id.into(),
            name: id.into(),
            x: 0.,
            y: 0.,
            w,
            h,
            html: html.into(),
            base_url: None,
            loaded: true,
            scene: false,
            locked: false,
        }
    }

    fn sc(s: f32) -> Scale {
        Scale::of(s)
    }

    fn key(f: &FrameKey, scale: u32, tx: u32, ty: u32) -> TileKey {
        TileKey {
            frame: f.clone(),
            scale: sc(scale as f32),
            tx,
            ty,
        }
    }

    fn fake_tile(px: u32) -> Tile {
        let buffer = image::RgbaImage::new(px, px);
        Tile {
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
            image: Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])),
        }
    }

    #[test]
    fn tiles_are_asked_for_only_past_the_rasters_cap() {
        // a 1440×4000 frame is capped at 2x
        let cap = raster::max_scale(1440, 4000);
        assert_eq!(cap, 2.);
        // 100 % on a 2x screen: the raster is enough
        assert_eq!(sharp_scale(2., 2., cap), None);
        // 300 % on a 2x screen: tiles at exactly 6x, drawn pixel for pixel
        assert_eq!(sharp_scale(6., 2., cap), Some(sc(6.)));
        // 270 % on a 1x screen: 2.7, not the next power of two
        assert_eq!(sharp_scale(2.7, 2., cap), Some(sc(2.7)));
        assert_eq!(sharp_scale(16., 2., cap), Some(sc(16.)));
        // a small frame renders sharp enough by itself
        assert_eq!(sharp_scale(7., 8., raster::max_scale(120, 80)), None);
        // still rendering at 1x, but 2x is within the cap: the raster renders again instead
        assert_eq!(sharp_scale(2., 1., cap), None);
        assert_eq!(sharp_scale(100., 2., cap), Some(sc(32.)));
    }

    #[test]
    fn the_ladder_keeps_what_was_drawn_under_the_wanted_scale() {
        let l = |s: f32, r: f32, has: &[f32]| -> Vec<f32> {
            let has: Vec<Scale> = has.iter().map(|&s| sc(s)).collect();
            ladder(sc(s), r, &has).into_iter().map(Scale::get).collect()
        };
        // zooming out from 32 to 8: the sharper tiles stay under the wanted ones
        assert_eq!(l(8., 4., &[16., 32., 64.]), vec![16., 32., 8.]);
        // zooming in fast from 8 to 32: the 8 and 16 tiles stand in
        assert_eq!(l(32., 4., &[8., 16.]), vec![8., 16., 32.]);
        // the raster's own scale and far sharper tiles are not drawn
        assert_eq!(l(16., 4., &[4., 8., 128.]), vec![8., 16.]);
        assert_eq!(l(16., 8., &[]), vec![16.]);
        // exact scales between powers of two order the same way
        assert_eq!(l(3.3, 2., &[2.7, 4.1]), vec![2.7, 4.1, 3.3]);
    }

    #[test]
    fn visible_tiles_cover_the_viewport_and_stop_at_the_frame() {
        // 1440×4000 at 8x is 11520×32000 device px: 23×63 tiles of 510
        let all = visible_tiles(1440, 4000, sc(8.), (0., 0., 1440., 4000.));
        assert_eq!(all.len(), 23 * 63);
        // a 100×60 CSS px view at (300, 1000) at 8x: x 2400..3200, y 8000..8480
        let v = visible_tiles(1440, 4000, sc(8.), (300., 1000., 400., 1060.));
        assert_eq!(
            v,
            vec![(4, 15), (5, 15), (6, 15), (4, 16), (5, 16), (6, 16)]
        );
        assert!(visible_tiles(1440, 4000, sc(8.), (10., 10., 10., 20.)).is_empty());
        // the last tile is cut at the frame's edge
        let r = tile_rect(1440, 4000, sc(8.), 22, 62);
        assert_eq!(
            (r.x, r.w, r.y, r.h),
            (22 * 510, 11520 - 22 * 510, 62 * 510, 32000 - 62 * 510)
        );
        // at an exact scale the frame is lienzo's size, rounded up: 1440 × 2.7 = 3888
        let r = tile_rect(1440, 4000, sc(2.7), 7, 0);
        assert_eq!((r.x, r.w), (7 * 510, 3888 - 7 * 510));
        assert_eq!(
            visible_tiles(1440, 4000, sc(2.7), (0., 0., 1440., 1.)).len(),
            8
        );
    }

    #[test]
    fn frame_keys_follow_the_content() {
        let f = frame("a", "<p>x</p>", 100, 100);
        let k = FrameKey::of(&f, None);
        assert!(k == FrameKey::of(&f.clone(), None));
        // an edit makes new HTML, even when the text is the same
        let edited = frame("a", "<p>x</p>", 100, 100);
        assert!(k != FrameKey::of(&edited, None));
        let resized = Frame {
            w: 120,
            ..f.clone()
        };
        assert!(k != FrameKey::of(&resized, None));
        // the same HTML resolving its images against another file is another render
        assert!(k != FrameKey::of(&f, Some("file:///elsewhere/a.html")));
    }

    #[test]
    fn jobs_record_once_then_paint_nearest_first_and_cancel_what_left() {
        let mut s = Sharp::default();
        let f = FrameKey::of(&frame("a", "<p>x</p>", 1440, 4000), None);
        let wanted: Vec<TileKey> = (0..6).map(|i| key(&f, 8, i, 0)).collect();
        assert!(s.want(wanted.clone()));
        assert!(!s.want(wanted.clone()));
        assert_eq!((s.stats.hits, s.stats.misses), (0, 6));
        // one recording for every tile of the frame at that scale
        let jobs = s.next_jobs();
        assert!(matches!(jobs.as_slice(), [Job::Record(_)]));
        assert!(s.next_jobs().is_empty());
        let rec = Arc::new(
            lienzo::embed::Page::new("<p>x</p>", &raster::options(None, 8.))
                .record(1440, 4000, 0., 8.),
        );
        s.recorded((f.clone(), sc(8.)), Some(rec), 5.);
        let jobs = s.next_jobs();
        let keys: Vec<(u32, Arc<AtomicBool>)> = jobs
            .into_iter()
            .map(|j| match j {
                Job::Tile(k, _, c) => (k.tx, c),
                Job::Record(_) => panic!("recorded already"),
            })
            .collect();
        assert_eq!(
            keys.iter().map(|k| k.0).collect::<Vec<_>>(),
            vec![0, 1, 2, 3]
        );
        // the camera moved: tiles 0 and 1 left before they painted
        assert!(s.want((2..8).map(|i| key(&f, 8, i, 0)).collect()));
        assert!(keys[0].1.load(Ordering::Relaxed) && keys[1].1.load(Ordering::Relaxed));
        assert!(!keys[2].1.load(Ordering::Relaxed));
        assert!(!s.landed(key(&f, 8, 0, 0), None, 0., true));
        assert!(s.landed(key(&f, 8, 2, 0), Some(fake_tile(4)), 3., true));
        assert!(s.get(&key(&f, 8, 2, 0)).is_some());
        // away and back over tile 2: a hit, nothing to render again
        assert!(s.want(vec![key(&f, 8, 40, 9)]));
        let hits = s.stats.hits;
        assert!(s.want(vec![key(&f, 8, 2, 0)]));
        assert_eq!(s.stats.hits, hits + 1);
        assert!(s.next_jobs().is_empty());
    }

    #[test]
    fn edits_and_zooming_out_drop_tiles_and_the_budget_evicts_the_oldest() {
        let mut s = Sharp::default();
        let f = FrameKey::of(&frame("a", "<p>x</p>", 1440, 4000), None);
        let g = FrameKey::of(&frame("b", "<p>y</p>", 1440, 4000), None);
        s.want(vec![key(&f, 8, 0, 0), key(&f, 16, 0, 0), key(&g, 8, 0, 0)]);
        for k in [key(&f, 8, 0, 0), key(&f, 16, 0, 0), key(&g, 8, 0, 0)] {
            s.landed(k, Some(fake_tile(4)), 1., true);
        }
        assert_eq!(s.count(), 3);
        s.drop_above(&f, Some(sc(8.)));
        assert!(s.get(&key(&f, 16, 0, 0)).is_none() && s.get(&key(&f, 8, 0, 0)).is_some());
        // frame a was edited: only b's tile stays, and a tile of the old content that
        // lands late is dropped
        s.retain(|k| *k == g);
        assert_eq!(s.count(), 1);
        assert!(!s.landed(key(&f, 8, 1, 0), Some(fake_tile(4)), 1., false));
        assert_eq!(s.count(), 1);
        assert_eq!(s.bytes(), 4 * 4 * 4);
        assert_eq!(s.take_retired().len(), 3);
        // a budget of six 512 px tiles: the viewport gets four; tiles that left it go,
        // used longest ago first, and the wanted ones stay
        let t = 512 * 512 * 4;
        s.budget = 6 * t;
        let wanted: Vec<TileKey> = (0..4).map(|i| key(&g, 16, i, 0)).collect();
        assert!(s.want((0..9).map(|i| key(&g, 16, i, 0)).collect()));
        assert!(s.wanted == wanted, "no more than the budget holds");
        for k in &wanted {
            s.landed(k.clone(), Some(fake_tile(512)), 1., true);
        }
        let old: Vec<TileKey> = (0..12).map(|i| key(&g, 16, i, 9)).collect();
        for k in &old {
            s.landed(k.clone(), Some(fake_tile(512)), 1., true);
        }
        assert!(s.bytes() <= s.budget);
        assert!(wanted.iter().all(|k| s.tiles.contains_key(k)));
        assert!(!s.tiles.contains_key(&old[0]) && s.tiles.contains_key(&old[11]));
        // b's 8x tile, not wanted and the oldest, went first
        assert!(!s.tiles.contains_key(&key(&g, 8, 0, 0)));
    }

    /// `CANVAS_SHARP=<exported folder> cargo test … -- --ignored sharp_timing`: records the
    /// tallest frame at 8x and paints the tiles of a 1440×900 screen at 400 % on a 2x screen.
    #[test]
    #[ignore]
    fn sharp_timing() {
        let Ok(dir) = std::env::var("CANVAS_SHARP") else {
            return;
        };
        let doc = crate::canvas::load::load(&dir).expect("the export loads");
        let f = doc
            .pages
            .iter()
            .flat_map(|p| &p.frames)
            .filter(|f| !f.scene)
            .max_by_key(|f| f.h)
            .expect("a frame");
        let fk = FrameKey::of(f, doc.base_url.as_deref());
        let t = Instant::now();
        let rec = record(&(fk.clone(), sc(8.)), 0.);
        let record_ms = t.elapsed().as_secs_f32() * 1000.;
        // a 1440×900 screen at 400 % shows 360×225 CSS px; in the frame's middle
        let (cx, cy) = (f.w as f32 / 2., f.h as f32 / 2.);
        let tiles = visible_tiles(
            f.w,
            f.h,
            sc(8.),
            (cx - 180., cy - 112., cx + 180., cy + 113.),
        );
        let t = Instant::now();
        for &(tx, ty) in &tiles {
            paint(&key(&fk, 8, tx, ty), &rec);
        }
        let ms = t.elapsed().as_secs_f32() * 1000.;
        eprintln!(
            "{} {}×{}: record at 8x {record_ms:.0} ms; {} tiles in {ms:.0} ms ({:.1} ms a tile)",
            f.name,
            f.w,
            f.h,
            tiles.len(),
            ms / tiles.len() as f32
        );
    }

    #[test]
    fn a_tile_paints_the_frame_at_its_scale_with_a_gutter() {
        let html = "<body style='margin:0;background:#08f'>";
        let f = FrameKey::of(&frame("a", html, 200, 100), None);
        let k = key(&f, 8, 1, 1);
        let rec = record(&(f.clone(), sc(8.)), 0.);
        let t = paint(&k, &rec);
        assert_eq!(
            t.inner,
            PxRect {
                x: 510,
                y: 510,
                w: 510,
                h: 290
            }
        );
        assert_eq!(
            t.outer,
            PxRect {
                x: 509,
                y: 509,
                w: 512,
                h: 291
            }
        );
        let px = t.image.as_bytes(0).unwrap();
        assert_eq!(&px[..4], &[0xFF, 0x88, 0x00, 0xFF]);
    }
}
