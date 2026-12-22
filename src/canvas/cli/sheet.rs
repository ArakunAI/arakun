//! `arakun canvas shot --page`: every frame of a page rendered here and tiled into one
//! contact sheet PNG, each tile labeled with its frame id and name. One image costs an
//! agent one read where a PNG per frame cost one each, and at the default scale of 0.5
//! it is about a third of the bytes.

use std::path::{Path, PathBuf};

use rayon::prelude::*;
use serde_json::json;

use super::shot::{MAX_SHOT_PX, shot_time};
use super::{Args, Ctx, Fail, Res, canvas_id, client, find_page, num, size, undrawn};
use crate::canvas::raster;

/// What `shot --page` scales by without `--scale`.
pub(super) const SHEET_SCALE: f32 = 0.5;
/// The strip above each tile that holds its label, in sheet pixels at any scale.
const LABEL_H: u32 = 24;
/// Space between tiles and around the sheet.
const GAP: u32 = 16;
/// A tile is at least this wide, so a label of a narrow frame stays readable.
const MIN_CELL_W: u32 = 140;
const BACKGROUND: [u8; 4] = [0x14, 0x14, 0x14, 0xff];
const FAILED: [u8; 4] = [0x3a, 0x1a, 0x1a, 0xff];

/// One frame on the sheet: its label and its pixels (RGBA, `w`×`h`).
struct Tile {
    label: String,
    failed: bool,
    w: u32,
    h: u32,
    rgba: Vec<u8>,
    /// how many things in the frame lienzo does not draw
    undrawn: usize,
}

/// Where each cell goes, and the size of the sheet. A cell is a tile and its label strip.
/// Cells fill rows left to right and start a new row near the width of a square-ish
/// sheet, so a page of phones and a page of desktops both come out compact.
fn layout(cells: &[(u32, u32)]) -> (Vec<(u32, u32)>, u32, u32) {
    let area: f64 = cells.iter().map(|&(w, h)| w as f64 * h as f64).sum();
    let widest = cells.iter().map(|c| c.0).max().unwrap_or(0);
    let target = widest.max((area.sqrt() * 1.6) as u32);
    let mut at = Vec::with_capacity(cells.len());
    let (mut x, mut y, mut row_h, mut right) = (GAP, GAP, 0, GAP);
    for &(w, h) in cells {
        if x > GAP && x + w > target + GAP {
            x = GAP;
            y += row_h + GAP;
            row_h = 0;
        }
        at.push((x, y));
        x += w + GAP;
        row_h = row_h.max(h);
        right = right.max(x);
    }
    (at, right, y + row_h + GAP)
}

/// The sheet as RGBA bytes and its size.
fn compose(tiles: &[Tile], labels: &[Vec<u8>]) -> (u32, u32, Vec<u8>) {
    let cells: Vec<(u32, u32)> = tiles
        .iter()
        .map(|t| (t.w.max(MIN_CELL_W), t.h + LABEL_H))
        .collect();
    let (at, w, h) = layout(&cells);
    let mut sheet = BACKGROUND.repeat(w as usize * h as usize);
    let mut paste = |x: u32, y: u32, tw: u32, th: u32, rgba: &[u8]| {
        for row in 0..th {
            let from = (row * tw * 4) as usize;
            let to = (((y + row) * w + x) * 4) as usize;
            sheet[to..to + tw as usize * 4].copy_from_slice(&rgba[from..from + tw as usize * 4]);
        }
    };
    for ((tile, label), (x, y)) in tiles.iter().zip(labels).zip(at) {
        let cell_w = tile.w.max(MIN_CELL_W);
        paste(x, y, cell_w, LABEL_H, label);
        paste(x, y + LABEL_H, tile.w, tile.h, &tile.rgba);
    }
    (w, h, sheet)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// The label strip for `text`, `w` wide: light text on dark, cut at the edge.
fn label(text: &str, w: u32, failed: bool) -> Result<Vec<u8>, String> {
    let bg = if failed { "#3a1a1a" } else { "#262626" };
    let html = format!(
        "<body style=\"margin:0;background:{bg};color:#f2f2f2;font:600 13px/{LABEL_H}px \
         system-ui,sans-serif;padding:0 8px;white-space:nowrap;overflow:hidden\">{}</body>",
        escape(text)
    );
    let opts = lienzo::embed::Options::default();
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        lienzo::embed::render_html(&html, w, LABEL_H, &opts).rgba()
    }))
    .map_err(|_| "lienzo could not draw a label (it panicked)".to_string())
}

/// The file `render_sheet` wrote.
struct Sheet {
    w: u32,
    h: u32,
    bytes: u64,
    /// The frames that are not drawn as they ask, as `id (how many things)`.
    undrawn: Vec<String>,
}

/// `<page>` of `canvas`, every HTML frame rendered at `scale` and `time_ms` into its
/// animations, as one PNG at `out`.
fn render_sheet(
    frames: &[(&client::FrameInfo, String)],
    scale: f32,
    time_ms: f64,
    base: &str,
    out: &Path,
) -> Result<Sheet, String> {
    let tiles: Vec<Tile> = frames
        .par_iter()
        .map(|(f, html)| {
            let (w, h) = (f.w.ceil() as u32, f.h.ceil() as u32);
            let label = format!("{} {}", f.id, f.name);
            // lienzo is young: a frame it chokes on is a dark tile, not a lost sheet.
            let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut page = lienzo::embed::Page::new(html, &raster::options(Some(base), scale));
                let undrawn = undrawn::of(&page, f.w, f.h).len();
                (page.render(w, h, time_ms).0, undrawn)
            }));
            match drawn {
                Ok((r, undrawn)) => Tile {
                    label,
                    failed: false,
                    w: r.width,
                    h: r.height,
                    rgba: r.rgba(),
                    undrawn,
                },
                Err(_) => {
                    let (tw, th) = (
                        (w as f32 * scale).ceil().max(1.) as u32,
                        (h as f32 * scale).ceil().max(1.) as u32,
                    );
                    Tile {
                        label: format!("{label} [render failed]"),
                        failed: true,
                        w: tw,
                        h: th,
                        rgba: FAILED.repeat(tw as usize * th as usize),
                        undrawn: 0,
                    }
                }
            }
        })
        .collect();
    let labels = tiles
        .iter()
        .map(|t| label(&t.label, t.w.max(MIN_CELL_W), t.failed))
        .collect::<Result<Vec<_>, _>>()?;
    let (w, h, rgba) = compose(&tiles, &labels);
    if w as f64 * h as f64 > MAX_SHOT_PX {
        return Err(format!("the sheet would be {w}x{h}; use a smaller --scale"));
    }
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    image::save_buffer_with_format(
        out,
        &rgba,
        w,
        h,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(Sheet {
        w,
        h,
        bytes: std::fs::metadata(out).map(|m| m.len()).unwrap_or(0),
        undrawn: tiles
            .iter()
            .zip(frames)
            .filter(|(t, _)| t.undrawn > 0)
            .map(|(t, (f, _))| format!("{} ({})", f.id, t.undrawn))
            .collect(),
    })
}

/// A name safe for a file.
fn slug(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// `shot --page P --canvas C`: the contact sheet of the page.
pub(super) fn shot_page<W: std::io::Write>(ctx: &mut Ctx<W>, a: &Args, scale: f32) -> Res {
    let page = a.val("--page").expect("the caller checked");
    let time_ms = shot_time(a)?;
    let Some(canvas) = a.val("--canvas") else {
        return Err(Fail::Usage("shot", "--page needs --canvas C".into()));
    };
    if !a.pos.is_empty() {
        return Err(Fail::Usage(
            "shot",
            "--page renders every frame of the page; leave out the frame".into(),
        ));
    }
    for flag in ["--el", "--pad", "--size"] {
        if a.val(flag).is_some() {
            return Err(Fail::Usage("shot", format!("--page does not take {flag}")));
        }
    }
    let canvas = canvas_id(ctx, canvas)?;
    let state = ctx.client()?.canvas(&canvas)?.value;
    let page = find_page(&state, page)?;
    let mut on_page: Vec<&client::FrameInfo> =
        state.frames.iter().filter(|f| f.page == page.id).collect();
    let scenes = on_page.iter().filter(|f| f.kind == "scene").count();
    on_page.retain(|f| f.kind != "scene");
    if scenes > 0 {
        eprintln!("skipped {scenes} scene frame(s); `arakun canvas scene shot <frame>` draws one");
    }
    if on_page.is_empty() {
        return Err(Fail::Msg(format!("page {} has no HTML frames", page.name)));
    }
    // Top to bottom, then left to right: the order a person reads the page in.
    on_page.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    for f in &on_page {
        let px = f.w * f.h * (scale as f64).powi(2);
        if px > MAX_SHOT_PX {
            return Err(Fail::Msg(format!(
                "{} is {}x{} at scale {scale}: {:.0} Mpx; use a smaller --scale",
                f.id,
                f.w,
                f.h,
                px / 1e6
            )));
        }
    }
    let ids: Vec<String> = on_page.iter().map(|f| f.id.clone()).collect();
    let sources = ctx.client()?.frame_sources(&canvas, &ids)?;
    let mut frames = Vec::new();
    for f in &on_page {
        match sources.iter().find(|s| s.id == f.id) {
            Some(s) => frames.push((*f, s.source.clone())),
            None => eprintln!("{} {} has no source on the server; left out", f.id, f.name),
        }
    }
    if frames.is_empty() {
        return Err(Fail::Msg("the server returned no frame sources".into()));
    }
    let out = match a.val("--out") {
        Some(o) => PathBuf::from(o),
        None => {
            let dir = std::env::temp_dir().join("arakun-canvas");
            std::fs::create_dir_all(&dir)
                .map_err(|e| Fail::Msg(format!("{}: {e}", dir.display())))?;
            dir.join(format!(
                "{}-{}-sheet@{}x.png",
                slug(&canvas),
                slug(&page.id),
                num(scale as f64)
            ))
        }
    };
    let base = format!("{}/", client::base_url());
    let t0 = std::time::Instant::now();
    let sheet = render_sheet(&frames, scale, time_ms, &base, &out).map_err(Fail::Msg)?;
    let Sheet { w, h, bytes, .. } = sheet;
    if !sheet.undrawn.is_empty() {
        eprintln!(
            "warning: not drawn as asked: {}; `arakun canvas shot <frame>` lists what",
            sheet.undrawn.join(", ")
        );
    }
    if ctx.json {
        let list: Vec<_> = frames
            .iter()
            .map(|(f, _)| json!({"id": f.id, "name": f.name, "w": f.w, "h": f.h}))
            .collect();
        return ctx.json(&json!({
            "path": out.display().to_string(),
            "width": w,
            "height": h,
            "bytes": bytes,
            "ms": t0.elapsed().as_millis() as u64,
            "frames": list,
        }));
    }
    let mut text = format!("{} {w}x{h} {}\n", out.display(), size(bytes));
    for (f, _) in &frames {
        text.push_str(&format!("{} {}\n", f.id, f.name));
    }
    ctx.print(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_wrap_into_rows_and_never_overlap() {
        let cells = [(720, 450), (195, 422), (720, 450), (195, 422), (720, 450)];
        let (at, w, h) = layout(&cells);
        assert_eq!(at.len(), 5);
        for (i, (&(x, y), &(cw, ch))) in at.iter().zip(&cells).enumerate() {
            assert!(x + cw + GAP <= w && y + ch + GAP <= h, "{i} outside");
            for (j, (&(x2, y2), &(cw2, ch2))) in at.iter().zip(&cells).enumerate().skip(i + 1) {
                let apart = x + cw <= x2 || x2 + cw2 <= x || y + ch <= y2 || y2 + ch2 <= y;
                assert!(apart, "{i} and {j} overlap");
            }
        }
        // more than one row, but not a single column
        assert!(at.iter().any(|p| p.1 > GAP));
        assert!(at.iter().any(|p| p.0 > GAP));
    }

    #[test]
    fn one_cell_is_one_margin_around() {
        assert_eq!(
            layout(&[(100, 50)]),
            (vec![(GAP, GAP)], 100 + 2 * GAP, 50 + 2 * GAP)
        );
    }

    #[test]
    fn labels_are_escaped() {
        assert_eq!(escape("<b> & Co"), "&lt;b&gt; &amp; Co");
    }

    #[test]
    fn composes_tiles_below_their_labels() {
        let tile = |c: u8| Tile {
            label: "x".into(),
            failed: false,
            w: 150,
            h: 10,
            rgba: vec![c; 150 * 10 * 4],
            undrawn: 0,
        };
        let strip = |c: u8| vec![c; (150 * LABEL_H * 4) as usize];
        let tiles = [tile(7)];
        let (w, h, px) = compose(&tiles, &[strip(9)]);
        assert_eq!((w, h), (150 + 2 * GAP, GAP + LABEL_H + 10 + GAP));
        let at = |x: u32, y: u32| px[((y * w + x) * 4) as usize];
        assert_eq!(at(GAP, GAP), 9);
        assert_eq!(at(GAP, GAP + LABEL_H), 7);
        assert_eq!(at(0, 0), BACKGROUND[0]);
    }
}
