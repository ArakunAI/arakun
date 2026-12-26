//! Time in a page: animated images (GIF, WebP, APNG) decoded to frames and played with
//! Blink/cc's timing, and what the canvas needs to know to repaint a page over time
//! (`Activity`: whether anything moves, its period, the next change, the dirty boxes).
//!
//! Frames come composited from the `image` decoders (GIF disposal: keep, restore to
//! transparent, restore previous; WebP/APNG blending), premultiplied as `bitmap` does.
//! Timing is DeferredImageDecoder::FrameDurationAtIndex (a duration of 10 ms or less
//! plays as 100 ms) and cc's ImageAnimationController::AnimationState::AdvanceFrame on
//! 60 Hz begin frames from the first one the image is drawn in (page time 0): a frame is
//! due on the tick at or before its desired time, catch-up advances until the next tick,
//! and the loop count stops the animation on the last frame (no NETSCAPE extension
//! plays once, a GIF loop count of n repeats n times after the first play, so it reaches
//! the last frame n + 1 times, 0 loops forever).

use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex, OnceLock};

use crate::paint2::bitmap::{self, Decoded};

/// How many times an animated image plays (cc's requested repetitions).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Loops {
    Infinite,
    /// reaches the last frame this many times, then stays on it
    Times(u32),
}

/// An animated image: its frames' durations in milliseconds and full-canvas pictures. The
/// first is decoded at once and the rest when a later one is asked for: a page shows its
/// first picture without waiting for them, and a still one never holds them. A small
/// animation then keeps them all; a large one decodes them again on every loop, just ahead
/// of the page, as they take gigabytes together.
pub struct AnimImage {
    pub durations_ms: Vec<f64>,
    pub loops: Loops,
    first: Decoded,
    bytes: Arc<[u8]>,
    /// its frames fit in `KEEP`
    small: bool,
    /// every frame of a small one, the first included
    all: OnceLock<Vec<Decoded>>,
    /// a large one's frames as they are decoded
    stream: Mutex<Option<Stream>>,
}

/// The most bytes of pixels an animation keeps decoded.
const KEEP: usize = 16 << 20;

/// What a large animation's thread sends.
enum Step {
    Frame(usize, image::Frame),
    /// The loop is over after this many whole frames; the next one starts.
    End(usize),
}

/// A large animation's frames in order, loop after loop, decoded on a thread that stays two
/// ahead and ends when this is dropped.
struct Stream {
    steps: Receiver<Step>,
    /// how many frames decode: fewer than the headers say in a damaged file
    whole: usize,
    shown: Option<(usize, Decoded)>,
}

impl Stream {
    fn start(bytes: Arc<[u8]>, whole: usize) -> Option<Stream> {
        // one waits here and one in the thread's hands
        let (tx, steps) = sync_channel(1);
        let run = move || {
            loop {
                let mut n = 0;
                for f in frames(&bytes).into_iter().flat_map(|(f, _)| f) {
                    let Ok(f) = f else { break };
                    if tx.send(Step::Frame(n, f)).is_err() {
                        return;
                    }
                    n += 1;
                }
                if tx.send(Step::End(n)).is_err() || n == 0 {
                    return;
                }
            }
        };
        std::thread::Builder::new()
            .name("lienzo-anim".into())
            .spawn(run)
            .ok()?;
        Some(Stream {
            steps,
            whole,
            shown: None,
        })
    }

    /// Frame `i`, or the last whole one of a damaged file; None: the first.
    fn frame(&mut self, i: usize) -> Option<Decoded> {
        let mut last: Option<(usize, image::Frame)> = None;
        loop {
            let i = i.min(self.whole.saturating_sub(1));
            if i == 0 {
                return None;
            }
            if let Some((k, d)) = &self.shown
                && *k == i
            {
                return Some(d.clone());
            }
            if let Some((k, f)) = last.take_if(|(k, _)| *k == i) {
                self.shown = Some((k, picture(f)));
                continue;
            }
            match self.steps.recv() {
                Ok(Step::Frame(k, f)) => last = Some((k, f)),
                Ok(Step::End(n)) => self.whole = self.whole.min(n),
                Err(_) => return self.shown.as_ref().map(|(_, d)| d.clone()),
            }
        }
    }
}

/// BeginFrameArgs::DefaultInterval, in microseconds.
const TICK_US: i64 = 16_666;

/// Whether `bytes` are an image with more than one frame (sniffed, not decoded).
pub fn is_animated(bytes: &[u8]) -> bool {
    if bytes.starts_with(b"GIF8") {
        // a second image descriptor after the first frame's data
        return gif_frame_count(bytes) > 1;
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return find(bytes, b"ANIM").is_some() && find(bytes, b"ANMF").is_some();
    }
    if bytes.starts_with(b"\x89PNG") {
        // acTL comes before IDAT
        let idat = find(bytes, b"IDAT").unwrap_or(bytes.len());
        return find(&bytes[..idat], b"acTL").is_some();
    }
    false
}

fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    h.windows(n.len()).position(|w| w == n)
}

/// How many images a GIF holds, counting to two: its blocks walked without decoding any
/// pixels (the header, the global color table, then extensions and image descriptors,
/// each with its data sub-blocks skipped).
fn gif_frame_count(bytes: &[u8]) -> usize {
    // the data sub-blocks from `i`: the index after their 0 terminator
    let skip_sub_blocks = |mut i: usize| -> Option<usize> {
        loop {
            let len = *bytes.get(i)? as usize;
            i += 1;
            if len == 0 {
                return Some(i);
            }
            i += len;
        }
    };
    let color_table = |flags: u8| {
        if flags & 0x80 != 0 {
            3 << ((flags & 7) + 1)
        } else {
            0
        }
    };
    let Some(&screen_flags) = bytes.get(10) else {
        return 0;
    };
    let mut i = 13 + color_table(screen_flags);
    let mut n = 0;
    while let Some(&b) = bytes.get(i) {
        match b {
            0x21 => match skip_sub_blocks(i + 2) {
                Some(next) => i = next,
                None => break,
            },
            0x2C => {
                n += 1;
                if n > 1 {
                    break;
                }
                let Some(&flags) = bytes.get(i + 9) else {
                    break;
                };
                // the descriptor, its color table, the LZW code size, then the data
                match skip_sub_blocks(i + 10 + color_table(flags) + 1) {
                    Some(next) => i = next,
                    None => break,
                }
            }
            _ => break,
        }
    }
    n
}

/// The NETSCAPE2.0 loop count as Skia's GIF codec reports it through Blink: n is the
/// number of repetitions after the first play, so the image plays n + 1 times.
fn gif_loops(bytes: &[u8]) -> Loops {
    match find(bytes, b"NETSCAPE2.0") {
        Some(i) => match bytes.get(i + 11..i + 15) {
            Some(&[3, 1, lo, hi]) => match u16::from_le_bytes([lo, hi]) {
                0 => Loops::Infinite,
                n => Loops::Times(n as u32 + 1),
            },
            _ => Loops::Times(1),
        },
        None => Loops::Times(1),
    }
}

/// The delay of each frame in milliseconds, as the decoders report it, from the file's
/// headers alone.
fn delays(bytes: &[u8]) -> Option<Vec<f64>> {
    let mut out = Vec::new();
    if bytes.starts_with(b"GIF8") {
        let mut o = gif::DecodeOptions::new();
        o.skip_frame_decoding(true);
        let mut d = o.read_info(bytes).ok()?;
        while let Ok(Some(f)) = d.next_frame_info() {
            out.push(f.delay as f64 * 10.);
        }
    } else if bytes.starts_with(b"RIFF") {
        // a chunk: its name, its size, its data padded to an even length
        let mut i = 12;
        while let Some(h) = bytes.get(i..i + 8) {
            let size = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) as usize;
            // ANMF: x, y, width and height, then the duration, 24 bits each
            if &h[..4] == b"ANMF"
                && let Some(&[a, b, c]) = bytes.get(i + 20..i + 23)
            {
                out.push(u32::from_le_bytes([a, b, c, 0]) as f64);
            }
            i = i.checked_add(8 + size + (size & 1))?;
        }
    } else {
        // a chunk: its size, its name, its data, a checksum
        let mut i = 8;
        while let Some(h) = bytes.get(i..i + 8) {
            let size = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as usize;
            // fcTL: sequence, width, height, x and y, then the delay as a fraction of seconds
            if &h[4..] == b"fcTL"
                && let Some(&[a, b, c, d]) = bytes.get(i + 28..i + 32)
            {
                let den = match u16::from_be_bytes([c, d]) {
                    0 => 100,
                    n => n,
                };
                out.push(u16::from_be_bytes([a, b]) as f64 * 1000. / den as f64);
            }
            i = i.checked_add(12 + size)?;
        }
    }
    Some(out)
}

/// The composited frames of an animated GIF, WebP or APNG, each decoded as it is asked
/// for, and how often they play.
fn frames(bytes: &[u8]) -> Option<(image::Frames<'_>, Loops)> {
    use image::AnimationDecoder;
    use std::io::Cursor;
    let to_loops = |l: image::metadata::LoopCount| match l {
        image::metadata::LoopCount::Infinite => Loops::Infinite,
        image::metadata::LoopCount::Finite(n) => Loops::Times(n.get()),
    };
    Some(if bytes.starts_with(b"GIF8") {
        let d = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).ok()?;
        (d.into_frames(), gif_loops(bytes))
    } else if bytes.starts_with(b"RIFF") {
        let d = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).ok()?;
        let loops = to_loops(d.loop_count());
        (d.into_frames(), loops)
    } else if bytes.starts_with(b"\x89PNG") {
        let d = image::codecs::png::PngDecoder::new(Cursor::new(bytes))
            .ok()?
            .apng()
            .ok()?;
        let loops = to_loops(d.loop_count());
        (d.into_frames(), loops)
    } else {
        return None;
    })
}

fn picture(f: image::Frame) -> Decoded {
    let buf = f.into_buffer();
    let opaque = buf.pixels().all(|p| p.0[3] == 255);
    bitmap::from_rgba(buf.width(), buf.height(), buf.as_raw(), opaque)
}

/// Reads an animated GIF, WebP or APNG and decodes its first frame.
pub fn decode(bytes: &[u8]) -> Option<AnimImage> {
    let (mut frames, loops) = frames(bytes)?;
    let first = picture(frames.next()?.ok()?);
    let durations_ms: Vec<f64> = delays(bytes)?
        .into_iter()
        .map(|ms| if ms <= 10. { 100. } else { ms })
        .collect();
    let small = first.bitmap.px.len() * 4 * durations_ms.len() <= KEEP;
    Some(AnimImage {
        durations_ms,
        loops,
        first,
        bytes: bytes.into(),
        small,
        all: OnceLock::new(),
        stream: Mutex::new(None),
    })
}

impl AnimImage {
    /// The frame index shown at page time `t_ms` (the image first drawn at 0).
    pub fn frame_at(&self, t_ms: f64) -> usize {
        self.state_at(t_ms).0
    }

    /// The frame at `t_ms` and the time of the next frame change (None: it stays).
    pub fn state_at(&self, t_ms: f64) -> (usize, Option<f64>) {
        let n = self.durations_ms.len();
        let dur: Vec<i64> = self
            .durations_ms
            .iter()
            .map(|d| (d * 1000.) as i64)
            .collect();
        if n < 2 {
            return (0, None);
        }
        if t_ms.is_infinite() {
            let last = matches!(self.loops, Loops::Times(_));
            return (if last { n - 1 } else { 0 }, None);
        }
        // the last begin frame at or before t
        // (rounded, so the time this gives for the next change is not a microsecond short)
        let now = ((t_ms * 1000.).round() as i64).div_euclid(TICK_US) * TICK_US;
        // SnappedTickTimeFromFrameTime: the tick at or before the desired time
        let snap = |d: i64| d.div_euclid(TICK_US) * TICK_US;
        let should_animate = |reps: u32, _pending: usize| match self.loops {
            Loops::Infinite => true,
            Loops::Times(r) => reps < r,
        };
        let (mut pending, mut reps) = (0usize, 0u32);
        // next_desired_frame_time, next_desired_tick_time, and the begin frame that
        // processes them
        let mut desired = dur[0];
        let mut due = snap(desired);
        let mut frame = due;
        loop {
            if !should_animate(reps, pending) {
                return (pending, None);
            }
            if frame > now {
                return (pending, Some(frame as f64 / 1000.));
            }
            // AdvanceAnimationState from the due tick until the tick after this frame
            let end = frame + TICK_US;
            let mut elapsed = due;
            while elapsed < end && should_animate(reps, pending) {
                let next = (pending + 1) % n;
                elapsed += dur[next];
                pending = next;
                desired += dur[next];
                if pending == n - 1 {
                    reps += 1;
                }
            }
            due = snap(desired);
            frame = due.max(end);
        }
    }

    /// The decoded frame at `t_ms`.
    pub fn at(&self, t_ms: f64) -> Decoded {
        let i = self.frame_at(t_ms);
        if i == 0 {
            return self.first.clone();
        }
        if !self.small {
            let mut stream = self.stream.lock().unwrap_or_else(|e| e.into_inner());
            if stream.is_none() {
                *stream = Stream::start(self.bytes.clone(), self.durations_ms.len());
            }
            let shown = stream.as_mut().and_then(|s| s.frame(i));
            return shown.unwrap_or_else(|| self.first.clone());
        }
        let all = self.all.get_or_init(|| {
            frames(&self.bytes)
                .into_iter()
                .flat_map(|(f, _)| f.map_while(Result::ok))
                .map(picture)
                .collect()
        });
        // a damaged file stays on the last frame that decodes
        all.get(i).or(all.last()).unwrap_or(&self.first).clone()
    }

    /// The length of one loop in milliseconds.
    pub fn period_ms(&self) -> f64 {
        self.durations_ms.iter().sum()
    }
}

/// Animated images by URL, decoded once per page.
pub type AnimCache = std::collections::HashMap<String, Option<Arc<AnimImage>>>;

/// Something in the page that changes over time, in page pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    /// the device-space box its pixels can change in (clipped to the viewport)
    pub rect: [i32; 4],
    pub kind: RegionKind,
}

/// The rects to repaint between two times with these regions: all but the images that show
/// the same frame at the same place.
pub fn changed(before: &[Region], after: &[Region]) -> Vec<[i32; 4]> {
    let of = |regions: &[Region], others: &[Region]| -> Vec<[i32; 4]> {
        regions
            .iter()
            .filter(|r| !matches!(r.kind, RegionKind::Image(_)) || !others.contains(r))
            .map(|r| r.rect)
            .collect()
    };
    let mut rects = of(before, after);
    rects.extend(of(after, before));
    rects
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RegionKind {
    /// `<img>` or CSS image of an SVG document with SMIL or CSS animations
    SvgImage,
    /// an inline `<svg>` with SMIL or CSS animations
    InlineSvg,
    /// an animated GIF, WebP or APNG: a hash of its URL and the frame it shows
    Image(u64),
    /// an HTML element with a CSS animation (its paint bounds over the animation)
    Element,
}

/// The document time of a page at rest: every animation that ends has ended, and those
/// that loop forever do nothing (what a still picture of the page should show).
pub const SETTLED: f64 = f64::INFINITY;

/// What the canvas needs to repaint a page over time.
#[derive(Clone, Debug, Default)]
pub struct Activity {
    /// whether anything in the page changes after time 0
    pub animated: bool,
    /// the time after which the page repeats (the LCM of the periods, to 1 ms), when every
    /// animation loops forever and the periods are known; None otherwise
    pub period_ms: Option<f64>,
    /// the earliest time after which pixels change: the frame's own time when something
    /// changes continuously (CSS/SMIL interpolation), a later one when only discrete
    /// frames (GIFs) are pending; None when nothing changes any more
    pub next_change_ms: Option<f64>,
    /// the regions whose pixels can change, in page pixels
    pub regions: Vec<Region>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anim(d: &[f64], loops: Loops) -> AnimImage {
        AnimImage {
            durations_ms: d.to_vec(),
            loops,
            first: bitmap::from_rgba(1, 1, &[0, 0, 0, 255], true),
            bytes: Arc::new([]),
            small: true,
            all: OnceLock::new(),
            stream: Mutex::new(None),
        }
    }

    #[test]
    fn frames_follow_cc_ticks() {
        let a = anim(&[100., 100., 100.], Loops::Infinite);
        assert_eq!(a.frame_at(0.), 0);
        assert_eq!(a.frame_at(99.), 0);
        // due at 100 ms: the tick at 99.996 ms shows it
        assert_eq!(a.frame_at(100.), 1);
        assert_eq!(a.frame_at(250.), 2);
        assert_eq!(a.frame_at(310.), 0);
        assert_eq!(a.frame_at(30_000. + 150.), (30_150. / 100.) as usize % 3);
        let once = anim(&[100., 100.], Loops::Times(1));
        assert_eq!(once.frame_at(5000.), 1);
        assert_eq!(once.state_at(5000.).1, None);
        // 20 ms frames on 16.7 ms ticks
        let fast = anim(&[20.; 50], Loops::Infinite);
        // frame 13 is due at 260 ms, on the tick at 249.99 ms
        assert_eq!(fast.frame_at(250.), 13);
        assert_eq!(fast.frame_at(249.), 12);
    }

    /// A GIF of `frames` 1×1 images, with a NETSCAPE2.0 loop count when given.
    fn gif(frames: usize, loops: Option<u16>) -> Vec<u8> {
        let mut g = b"GIF89a".to_vec();
        // 1×1 screen with a 2-color global table
        g.extend([1, 0, 1, 0, 0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
        if let Some(n) = loops {
            g.extend([0x21, 0xFF, 11]);
            g.extend(b"NETSCAPE2.0");
            g.extend([3, 1]);
            g.extend(n.to_le_bytes());
            g.push(0);
        }
        for _ in 0..frames {
            // graphic control: 100 ms
            g.extend([0x21, 0xF9, 4, 0, 10, 0, 0, 0]);
            // descriptor with a 2-color local table, then LZW data for one pixel
            g.extend([0x2C, 0, 0, 0, 0, 1, 0, 1, 0, 0x80, 0, 0, 0, 255, 0, 0]);
            g.extend([2, 2, 0x44, 0x01, 0]);
        }
        g.push(0x3B);
        g
    }

    #[test]
    fn gifs_are_sniffed_by_their_blocks() {
        assert!(!is_animated(&gif(1, None)));
        assert!(is_animated(&gif(2, None)));
        assert!(is_animated(&gif(3, Some(0))));
        // cut short: not animated, and no panic
        let g = gif(2, None);
        for n in 0..g.len() {
            let _ = is_animated(&g[..n]);
        }
        assert!(!is_animated(&g[..g.len() - 22]));
    }

    #[test]
    fn a_gif_loop_count_repeats_after_the_first_play() {
        assert_eq!(gif_loops(&gif(2, None)), Loops::Times(1));
        assert_eq!(gif_loops(&gif(2, Some(0))), Loops::Infinite);
        assert_eq!(gif_loops(&gif(2, Some(2))), Loops::Times(3));
        let a = decode(&gif(2, Some(1))).unwrap();
        assert_eq!(a.loops, Loops::Times(2));
        // two plays of two 100 ms frames: still moving in the second
        assert_eq!(a.frame_at(250.), 0);
        assert_eq!(a.state_at(5000.), (1, None));
    }

    /// An animation of 2×2 one-color frames in the PNG or WebP layout, from real encoders'
    /// output: each frame is the still image's own data under an animation header.
    fn wrap(webp: bool, delays: &[(u16, u16)]) -> Vec<u8> {
        let still = |i: usize| {
            let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([i as u8 * 60, 0, 0, 255]));
            let mut out = std::io::Cursor::new(Vec::new());
            let f = if webp {
                image::ImageFormat::WebP
            } else {
                image::ImageFormat::Png
            };
            img.write_to(&mut out, f).unwrap();
            out.into_inner()
        };
        let mut out = Vec::new();
        if webp {
            let chunk = |out: &mut Vec<u8>, name: &[u8], data: &[u8]| {
                out.extend(name);
                out.extend((data.len() as u32).to_le_bytes());
                out.extend(data);
                out.resize(out.len() + (data.len() & 1), 0);
            };
            chunk(&mut out, b"VP8X", &[0x12, 0, 0, 0, 1, 0, 0, 1, 0, 0]);
            chunk(&mut out, b"ANIM", &[0; 6]);
            for (i, d) in delays.iter().enumerate() {
                let mut data = vec![0, 0, 0, 0, 0, 0, 1, 0, 0, 1, 0, 0];
                data.extend(&(d.0 as u32).to_le_bytes()[..3]);
                data.push(0);
                data.extend(&still(i)[12..]);
                chunk(&mut out, b"ANMF", &data);
            }
            let mut file = b"RIFF".to_vec();
            file.extend((out.len() as u32 + 4).to_le_bytes());
            file.extend(b"WEBP");
            file.extend(out);
            return file;
        }
        let mut enc = png::Encoder::new(&mut out, 2, 2);
        enc.set_color(png::ColorType::Rgba);
        enc.set_animated(delays.len() as u32, 0).unwrap();
        let mut w = enc.write_header().unwrap();
        for (i, d) in delays.iter().enumerate() {
            w.set_frame_delay(d.0, d.1).unwrap();
            w.write_image_data(&[i as u8 * 60, 0, 0, 255].repeat(4))
                .unwrap();
        }
        w.finish().unwrap();
        out
    }

    #[test]
    fn headers_give_the_decoders_delays() {
        let files = [
            gif(3, Some(0)),
            wrap(true, &[(40, 0), (70, 0), (5, 0)]),
            wrap(false, &[(1, 25), (3, 0), (2, 3)]),
        ];
        for (k, file) in files.iter().enumerate() {
            assert!(is_animated(file), "{k}");
            let decoded: Vec<f64> = frames(file)
                .unwrap()
                .0
                .map(|f| {
                    let (n, d) = f.unwrap().delay().numer_denom_ms();
                    n as f64 / d as f64
                })
                .collect();
            assert_eq!(decoded.len(), 3, "{k}");
            assert_eq!(delays(file).unwrap(), decoded, "{k}");
        }
    }

    #[test]
    fn later_frames_are_decoded_when_first_asked_for() {
        let a = decode(&wrap(true, &[(100, 0), (100, 0), (100, 0)])).unwrap();
        let red = |t: f64| a.at(t).bitmap.px[0] >> 16 & 0xFF;
        assert_eq!(red(0.), 0);
        assert!(a.all.get().is_none());
        assert_eq!((red(150.), red(250.), red(310.)), (60, 120, 0));
        assert_eq!(a.all.get().unwrap().len(), 3);
    }

    #[test]
    fn the_time_of_the_next_change_shows_the_next_frame() {
        let a = anim(&[70., 30., 40.], Loops::Infinite);
        let (mut frame, mut next) = a.state_at(0.);
        for _ in 0..500 {
            let (f, n) = a.state_at(next.unwrap());
            assert_ne!(f, frame, "{next:?}");
            (frame, next) = (f, n);
        }
    }

    #[test]
    fn only_images_that_show_the_same_frame_are_left_alone() {
        let at = |x: i32, kind: RegionKind| Region {
            rect: [x, 0, x + 9, 9],
            kind,
        };
        let before = [
            at(0, RegionKind::Image(1)),
            at(10, RegionKind::Image(2)),
            at(20, RegionKind::Element),
            at(30, RegionKind::Image(3)),
        ];
        let after = [
            at(0, RegionKind::Image(1)),
            at(10, RegionKind::Image(4)),
            at(20, RegionKind::Element),
        ];
        let mut lefts: Vec<i32> = changed(&before, &after).iter().map(|r| r[0]).collect();
        lefts.sort_unstable();
        lefts.dedup();
        assert_eq!(lefts, [10, 20, 30]);
    }

    #[test]
    fn a_large_animation_shows_the_same_frames_and_keeps_none() {
        let files = [
            gif(3, Some(0)),
            wrap(true, &[(100, 0), (100, 0), (100, 0)]),
            wrap(false, &[(1, 10), (1, 10), (1, 10)]),
        ];
        for file in &files {
            let kept = decode(file).unwrap();
            assert!(kept.small);
            let large = AnimImage {
                small: false,
                ..decode(file).unwrap()
            };
            // forward, over the end of the loop, a skipped frame, back, and the same again
            for t in [0., 110., 210., 310., 410., 610., 910., 120., 120., 0., 220.] {
                assert_eq!(large.at(t).bitmap.px, kept.at(t).bitmap.px, "{t}");
            }
            assert!(large.all.get().is_none());
            // dropping it ends its thread: nothing takes the frames any more
            let bytes = Arc::downgrade(&large.bytes);
            drop(large);
            let since = std::time::Instant::now();
            while bytes.strong_count() > 0 {
                assert!(since.elapsed().as_secs() < 10, "the thread goes on");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }

    #[test]
    fn a_file_cut_short_stays_on_its_last_whole_frame() {
        let files = [
            gif(3, Some(0)),
            wrap(true, &[(100, 0), (100, 0), (100, 0)]),
            wrap(false, &[(1, 10), (1, 10), (1, 10)]),
        ];
        for (k, file) in files.iter().enumerate() {
            for n in 0..file.len() {
                if decode(&file[..n]).is_none() {
                    continue;
                }
                let whole: Vec<Decoded> = frames(&file[..n])
                    .unwrap()
                    .0
                    .map_while(Result::ok)
                    .map(picture)
                    .collect();
                // kept whole, then decoded as it plays
                for small in [true, false] {
                    let a = AnimImage {
                        small,
                        ..decode(&file[..n]).unwrap()
                    };
                    let mut t = 0.;
                    for (i, d) in a.durations_ms.iter().enumerate() {
                        let want = &whole[i.min(whole.len() - 1)];
                        assert_eq!(
                            a.at(t + 1.).bitmap.px,
                            want.bitmap.px,
                            "{k} {n} {i} {small}"
                        );
                        t += d;
                    }
                    a.at(1e6);
                }
            }
        }
    }
}
