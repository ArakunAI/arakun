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
//! plays once, a loop count of n reaches the last frame n times, 0 loops forever).

use std::sync::Arc;

use crate::paint2::bitmap::{self, Decoded};

/// How many times an animated image plays (cc's requested repetitions).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Loops {
    Infinite,
    /// reaches the last frame this many times, then stays on it
    Times(u32),
}

/// An animated image: full-canvas frames and their durations in milliseconds.
pub struct AnimImage {
    pub frames: Vec<Decoded>,
    pub durations_ms: Vec<f64>,
    pub loops: Loops,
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

fn gif_frame_count(bytes: &[u8]) -> usize {
    let Ok(mut d) = gif::DecodeOptions::new().read_info(std::io::Cursor::new(bytes)) else {
        return 0;
    };
    let mut n = 0;
    while let Ok(Some(_)) = d.next_frame_info() {
        n += 1;
        if n > 1 {
            break;
        }
        // skip the frame's data
        let mut buf = vec![0; d.buffer_size()];
        if d.read_into_buffer(&mut buf).is_err() {
            break;
        }
    }
    n
}

/// The NETSCAPE2.0 loop count as Skia's GIF codec reports it through Blink.
fn gif_loops(bytes: &[u8]) -> Loops {
    match find(bytes, b"NETSCAPE2.0") {
        Some(i) => match bytes.get(i + 11..i + 15) {
            Some(&[3, 1, lo, hi]) => match u16::from_le_bytes([lo, hi]) {
                0 => Loops::Infinite,
                n => Loops::Times(n as u32),
            },
            _ => Loops::Times(1),
        },
        None => Loops::Times(1),
    }
}

/// Decodes every frame of an animated GIF, WebP or APNG.
pub fn decode(bytes: &[u8]) -> Option<AnimImage> {
    use image::AnimationDecoder;
    use std::io::Cursor;
    let to_loops = |l: image::metadata::LoopCount| match l {
        image::metadata::LoopCount::Infinite => Loops::Infinite,
        image::metadata::LoopCount::Finite(n) => Loops::Times(n.get()),
    };
    let (frames, loops) = if bytes.starts_with(b"GIF8") {
        let d = image::codecs::gif::GifDecoder::new(Cursor::new(bytes)).ok()?;
        (d.into_frames().collect_frames().ok()?, gif_loops(bytes))
    } else if bytes.starts_with(b"RIFF") {
        let d = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).ok()?;
        let loops = to_loops(d.loop_count());
        (d.into_frames().collect_frames().ok()?, loops)
    } else if bytes.starts_with(b"\x89PNG") {
        let d = image::codecs::png::PngDecoder::new(Cursor::new(bytes))
            .ok()?
            .apng()
            .ok()?;
        let loops = to_loops(d.loop_count());
        (d.into_frames().collect_frames().ok()?, loops)
    } else {
        return None;
    };
    if frames.is_empty() {
        return None;
    }
    let mut out = AnimImage {
        frames: Vec::new(),
        durations_ms: Vec::new(),
        loops,
    };
    for f in frames {
        let (n, d) = f.delay().numer_denom_ms();
        let ms = n as f64 / d.max(1) as f64;
        out.durations_ms.push(if ms <= 10. { 100. } else { ms });
        let buf = f.into_buffer();
        let opaque = buf.pixels().all(|p| p.0[3] == 255);
        out.frames.push(bitmap::from_rgba(
            buf.width(),
            buf.height(),
            buf.as_raw(),
            opaque,
        ));
    }
    Some(out)
}

impl AnimImage {
    /// The frame index shown at page time `t_ms` (the image first drawn at 0).
    pub fn frame_at(&self, t_ms: f64) -> usize {
        self.state_at(t_ms).0
    }

    /// The frame at `t_ms` and the time of the next frame change (None: it stays).
    pub fn state_at(&self, t_ms: f64) -> (usize, Option<f64>) {
        let n = self.frames.len();
        let dur: Vec<i64> = self
            .durations_ms
            .iter()
            .map(|d| (d * 1000.) as i64)
            .collect();
        if n < 2 {
            return (0, None);
        }
        // the last begin frame at or before t
        let now = ((t_ms * 1000.) as i64).div_euclid(TICK_US) * TICK_US;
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
        self.frames[self.frame_at(t_ms)].clone()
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

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RegionKind {
    /// `<img>` or CSS image of an SVG document with SMIL or CSS animations
    SvgImage,
    /// an inline `<svg>` with SMIL or CSS animations
    InlineSvg,
    /// an animated GIF, WebP or APNG
    Image,
    /// an HTML element with a CSS animation (its paint bounds over the animation)
    Element,
}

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
        let f = bitmap::from_rgba(1, 1, &[0, 0, 0, 255], true);
        AnimImage {
            frames: vec![f; d.len()],
            durations_ms: d.to_vec(),
            loops,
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
}
