//! `lienzo <in.html> <out.png> <width> <height> [--scale dsf] [--t ms] [--fonts dir] [--cache dir] [--base url]`
//!
//! Renders a page with the embed API (the layout2/paint2 pipeline, the pixels Arakun's
//! canvas gets). `width`×`height` is the viewport in CSS px; with `--scale 2` the
//! PNG is twice that, drawn at the device size as Chrome does at deviceScaleFactor 2.

use std::path::PathBuf;
use std::time::Instant;

use lienzo::embed::{self, Options};

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    if args.len() < 5 {
        anyhow::bail!(
            "usage: lienzo <in.html> <out.png> <width> <height> [--scale dsf] [--t ms] [--fonts dir] [--cache dir] [--base url]"
        );
    }
    let (input, output) = (&args[1], &args[2]);
    let width: u32 = args[3].parse()?;
    let height: u32 = args[4].parse()?;
    let mut opts = Options::default();
    if let Some(f) = flag("--fonts") {
        opts.fonts_dir = PathBuf::from(f);
    }
    if let Some(c) = flag("--cache") {
        opts.cache_dir = PathBuf::from(c);
    }
    opts.base_url = flag("--base");
    if let Some(s) = flag("--scale") {
        opts.scale = s.parse()?;
        anyhow::ensure!(
            opts.scale > 0. && opts.scale.is_finite(),
            "--scale must be a positive number"
        );
    }
    let time_ms: f64 = flag("--t").map_or(Ok(0.), |t| t.parse())?;
    let html = std::fs::read_to_string(input)?;
    let t0 = Instant::now();
    let r = embed::render_html_at(&html, width, height, &opts, time_ms);
    let t1 = Instant::now();
    let pix = lienzo::paint2::Pixmap {
        width: r.width as i32,
        height: r.height as i32,
        data: r.pixels,
    };
    lienzo::png::save(&pix, std::path::Path::new(output))?;
    eprintln!(
        "render {:?} · png {:?} · {}x{} px (scale {})",
        t1 - t0,
        t1.elapsed(),
        pix.width,
        pix.height,
        opts.scale
    );
    Ok(())
}
