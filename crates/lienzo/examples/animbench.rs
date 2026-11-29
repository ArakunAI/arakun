//! Per-frame cost of animating a page: full frames vs repainting the dirty regions.
//! Usage: animbench <in.html> <w> <h> [frames] [step_ms]
//! Checks that a dirty-tile repaint equals the full frame and that nothing outside the
//! reported regions changes between consecutive frames.
use lienzo::render2::{DiskCache, prepare, render_frame, render_update};
use std::path::Path;
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (w, h): (i32, i32) = (a[2].parse().unwrap(), a[3].parse().unwrap());
    let frames: usize = a.get(4).map_or(30, |v| v.parse().unwrap());
    let step: f64 = a.get(5).map_or(33.3, |v| v.parse().unwrap());
    let html = std::fs::read_to_string(&a[1]).unwrap();
    let fonts = Path::new(env!("CARGO_MANIFEST_DIR")).join("fonts");
    let cache = std::env::temp_dir().join("lienzo-bench");
    let res = DiskCache {
        dir: cache.clone(),
        http: false,
    };
    let t0 = Instant::now();
    let mut page = prepare(&html, &fonts, &cache);
    let first = render_frame(&mut page, w, h, &res, 0.);
    println!(
        "first frame (prepare + cold caches): {:?}  {:?}",
        t0.elapsed(),
        first.activity.regions.len()
    );
    let mut prev = first;
    let (mut full_ms, mut dirty_ms, mut dirty_px, mut bad_outside, mut bad_inside) =
        (0., 0., 0u64, 0u64, 0u64);
    let mut stages = [0f64; 4];
    let (mut drec, mut dras) = (0., 0.);
    for i in 1..=frames {
        let t = i as f64 * step;
        let s = Instant::now();
        let full = render_frame(&mut page, w, h, &res, t);
        full_ms += s.elapsed().as_secs_f64() * 1e3;
        let tm = full.timings;
        for (k, d) in [tm.style, tm.layout, tm.record, tm.raster]
            .iter()
            .enumerate()
        {
            stages[k] += d.as_secs_f64() * 1e3;
        }
        // the dirty box: both frames' regions
        let rs: Vec<[i32; 4]> = prev
            .activity
            .regions
            .iter()
            .chain(&full.activity.regions)
            .map(|r| r.rect)
            .collect();
        let prev_rs: Vec<[i32; 4]> = prev.activity.regions.iter().map(|r| r.rect).collect();
        if rs.is_empty() {
            continue;
        }
        let u = rs
            .iter()
            .fold([i32::MAX, i32::MAX, i32::MIN, i32::MIN], |a, r| {
                [
                    a[0].min(r[0]),
                    a[1].min(r[1]),
                    a[2].max(r[2]),
                    a[3].max(r[3]),
                ]
            });
        let _ = u;
        dirty_px += rs
            .iter()
            .map(|r| ((r[2] - r[0]) * (r[3] - r[1])) as u64)
            .sum::<u64>()
            / 2;
        let base = prev.pixmap.clone();
        let s = Instant::now();
        let part = render_update(&mut page, w, h, &res, t, base, &prev_rs);
        dirty_ms += s.elapsed().as_secs_f64() * 1e3;
        drec += part.timings.record.as_secs_f64() * 1e3;
        dras += part.timings.raster.as_secs_f64() * 1e3;
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                let inside = rs
                    .iter()
                    .any(|r| x >= r[0] && x < r[2] && y >= r[1] && y < r[3]);
                if !inside && full.pixmap.data[i] != prev.pixmap.data[i] {
                    bad_outside += 1;
                }
                if part.pixmap.data[i] != full.pixmap.data[i] {
                    bad_inside += 1;
                }
            }
        }
        prev = full;
    }
    let n = frames as f64;
    println!(
        "{} frames every {step} ms at {w}x{h}: full {:.1} ms/frame (style {:.1} layout {:.1} record {:.1} raster {:.1}); dirty-tile repaint {:.1} ms/frame (record {:.1} raster {:.1}) over {:.0} px avg ({:.1}% of the page); pixels changed outside the regions: {bad_outside}; dirty repaint ≠ full frame: {bad_inside}",
        frames,
        full_ms / n,
        stages[0] / n,
        stages[1] / n,
        stages[2] / n,
        stages[3] / n,
        dirty_ms / n,
        drec / n,
        dras / n,
        dirty_px as f64 / n,
        100. * dirty_px as f64 / n / (w * h) as f64
    );
    println!(
        "activity: animated {} period {:?} next {:?} regions {:?}",
        prev.activity.animated,
        prev.activity.period_ms,
        prev.activity.next_change_ms,
        prev.activity
            .regions
            .iter()
            .map(|r| (r.rect, r.kind))
            .collect::<Vec<_>>()
    );
}
