//! Which frames' sources the Canvas tab fetches next. A canvas from the backend arrives as
//! an index without HTML; sources come in batches (one request for many frames, a couple
//! of requests at a time), the frames on screen first, then the ones just around it, so
//! opening a canvas of hundreds of frames costs a few requests, not one per frame.

/// Requests for sources in flight at once.
pub const CONCURRENT: usize = 2;
/// Frames per request, and the bytes a request asks for (the index knows each frame's
/// size). A frame bigger than that goes alone.
pub const BATCH_IDS: usize = 24;
pub const BATCH_BYTES: u64 = 2 << 20;

/// A frame that needs its source.
#[derive(Clone, Debug, PartialEq)]
pub struct Want {
    pub id: String,
    pub bytes: u64,
    /// From the screen's middle, in canvas pixels.
    pub dist: f32,
    pub on_screen: bool,
    /// Within a screen of the edge: fetched ahead, after everything on screen.
    pub near: bool,
}

/// The next request's frames: on screen nearest first, then near ones; nothing far away.
/// Fills up to `max_ids` and `max_bytes` (always at least one frame).
pub fn next_batch(mut wants: Vec<Want>, max_ids: usize, max_bytes: u64) -> Vec<String> {
    wants.retain(|w| w.on_screen || w.near);
    wants.sort_by(|a, b| {
        b.on_screen
            .cmp(&a.on_screen)
            .then(a.dist.total_cmp(&b.dist))
    });
    let mut out = Vec::new();
    let mut bytes = 0u64;
    for w in wants {
        if out.len() >= max_ids {
            break;
        }
        if !out.is_empty() && bytes + w.bytes > max_bytes {
            // a smaller one further down may still fit
            continue;
        }
        bytes += w.bytes;
        out.push(w.id);
    }
    out
}

/// Whether a frame at (`x`, `y`, `w`, `h`) on the canvas is on screen, near it, and how far
/// its middle is from the screen's middle (`cx`, `cy`); `vw`×`vh` is the screen in canvas
/// pixels.
pub fn place(
    (x, y, w, h): (f32, f32, f32, f32),
    (cx, cy): (f32, f32),
    (vw, vh): (f32, f32),
) -> (bool, bool, f32) {
    let (fx, fy) = (x + w / 2., y + h / 2.);
    let (dx, dy) = ((fx - cx).abs(), (fy - cy).abs());
    let on = dx < (vw + w) / 2. && dy < (vh + h) / 2.;
    let near = dx < (3. * vw + w) / 2. && dy < (3. * vh + h) / 2.;
    (on, near, (fx - cx).hypot(fy - cy))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn want(id: &str, bytes: u64, dist: f32, on: bool, near: bool) -> Want {
        Want {
            id: id.into(),
            bytes,
            dist,
            on_screen: on,
            near,
        }
    }

    #[test]
    fn on_screen_first_nearest_first_and_nothing_far() {
        let got = next_batch(
            vec![
                want("near", 10, 1., false, true),
                want("far", 10, 0.5, false, false),
                want("on-far", 10, 50., true, true),
                want("on-close", 10, 5., true, true),
            ],
            10,
            1 << 20,
        );
        assert_eq!(got, ["on-close", "on-far", "near"]);
    }

    #[test]
    fn a_batch_stops_at_its_size_and_count() {
        let wants: Vec<Want> = (0..10)
            .map(|i| want(&format!("f{i}"), 100, i as f32, true, true))
            .collect();
        assert_eq!(next_batch(wants.clone(), 3, 1 << 20).len(), 3);
        assert_eq!(next_batch(wants, 100, 450).len(), 4);
        // a big frame goes alone, and a small one further down still fits with others
        let got = next_batch(
            vec![
                want("big", 5000, 1., true, true),
                want("small", 10, 2., true, true),
            ],
            10,
            1000,
        );
        assert_eq!(got, ["big"]);
        let got = next_batch(
            vec![
                want("a", 600, 1., true, true),
                want("b", 600, 2., true, true),
                want("c", 100, 3., true, true),
            ],
            10,
            1000,
        );
        assert_eq!(got, ["a", "c"]);
    }

    #[test]
    fn a_canvas_of_hundreds_loads_in_few_requests() {
        // 300 frames of 40 KB in a grid; the screen shows about 12 of them
        let frames: Vec<(String, (f32, f32, f32, f32))> = (0..300)
            .map(|i| {
                (
                    format!("f{i}"),
                    (
                        (i % 20) as f32 * 1600.,
                        (i / 20) as f32 * 1100.,
                        1440.,
                        1024.,
                    ),
                )
            })
            .collect();
        let center = (3000., 1600.);
        let view = (6000., 3300.);
        let mut loaded = std::collections::HashSet::new();
        let mut requests = 0;
        loop {
            let wants: Vec<Want> = frames
                .iter()
                .filter(|(id, _)| !loaded.contains(id))
                .map(|(id, r)| {
                    let (on, near, dist) = place(*r, center, view);
                    want(id, 40_000, dist, on, near)
                })
                .collect();
            let batch = next_batch(wants, BATCH_IDS, BATCH_BYTES);
            if batch.is_empty() {
                break;
            }
            requests += 1;
            loaded.extend(batch);
        }
        let on_screen = frames
            .iter()
            .filter(|(_, r)| place(*r, center, view).0)
            .count();
        assert!(on_screen > 8, "{on_screen}");
        assert!(loaded.len() < 300, "far frames wait until they come near");
        assert!(requests <= loaded.len().div_ceil(BATCH_IDS), "{requests}");
    }

    #[test]
    fn places_frames_against_the_screen() {
        let (on, near, d) = place((0., 0., 100., 100.), (50., 50.), (200., 200.));
        assert!(on && near && d == 0.);
        let (on, near, _) = place((300., 0., 100., 100.), (50., 50.), (200., 200.));
        assert!(!on && near);
        let (on, near, _) = place((5000., 0., 100., 100.), (50., 50.), (200., 200.));
        assert!(!on && !near);
    }
}
