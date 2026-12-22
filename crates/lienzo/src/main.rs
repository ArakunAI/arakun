//! `lienzo <in.html> <out.png> <width> <height> [--scale dsf] [--t ms|settled] [--fonts dir] [--cache dir] [--base url]`
//!
//! Renders a page with the embed API (the layout2/paint2 pipeline, the pixels Arakun's
//! canvas gets). `width`×`height` is the viewport in CSS px; with `--scale 2` the
//! PNG is twice that, drawn at the device size as Chrome does at deviceScaleFactor 2.

use std::path::PathBuf;
use std::time::Instant;

use lienzo::embed::{self, Options};

const USAGE: &str = "usage: lienzo <in.html> <out.png> <width> <height> [--scale dsf] [--t ms|settled] [--fonts dir] [--cache dir] [--base url]";

/// The latest document time `--t` takes: a day. Animated images step through every frame
/// up to it, so a time without a bound could run for hours.
const MAX_T_MS: f64 = 86_400_000.;

/// The command line: four positional arguments, then flags that each take a value.
struct Args {
    input: String,
    output: String,
    width: u32,
    height: u32,
    scale: Option<f32>,
    time_ms: f64,
    fonts: Option<PathBuf>,
    cache: Option<PathBuf>,
    base: Option<String>,
}

fn parse_args(args: &[String]) -> anyhow::Result<Args> {
    // a typo must fail, not render with other settings
    let [input, output, width, height, flags @ ..] = args else {
        anyhow::bail!(USAGE);
    };
    let mut a = Args {
        input: input.clone(),
        output: output.clone(),
        width: width.parse()?,
        height: height.parse()?,
        scale: None,
        time_ms: 0.,
        fonts: None,
        cache: None,
        base: None,
    };
    let mut it = flags.iter();
    while let Some(flag) = it.next() {
        let v = match flag.as_str() {
            "--scale" | "--t" | "--fonts" | "--cache" | "--base" => it
                .next()
                .ok_or_else(|| anyhow::anyhow!("{flag} needs a value\n{USAGE}"))?,
            _ => anyhow::bail!("unknown argument {flag:?}\n{USAGE}"),
        };
        match flag.as_str() {
            "--scale" => {
                let s: f32 = v.parse()?;
                anyhow::ensure!(s > 0. && s.is_finite(), "--scale must be a positive number");
                a.scale = Some(s);
            }
            "--t" if v == "settled" => a.time_ms = lienzo::anim::SETTLED,
            "--t" => {
                let t: f64 = v.parse()?;
                anyhow::ensure!(
                    t.is_finite() && (0. ..=MAX_T_MS).contains(&t),
                    "--t must be between 0 and {MAX_T_MS} ms"
                );
                a.time_ms = t;
            }
            "--fonts" => a.fonts = Some(PathBuf::from(v)),
            "--cache" => a.cache = Some(PathBuf::from(v)),
            _ => a.base = Some(v.clone()),
        }
    }
    Ok(a)
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a = parse_args(&args)?;
    let mut opts = Options::default();
    if let Some(f) = a.fonts {
        opts.fonts_dir = f;
    }
    if let Some(c) = a.cache {
        opts.cache_dir = c;
    }
    opts.base_url = a.base;
    if let Some(s) = a.scale {
        opts.scale = s;
    }
    let (width, height, time_ms) = (a.width, a.height, a.time_ms);
    let html = std::fs::read_to_string(&a.input)?;
    let t0 = Instant::now();
    let r = embed::render_html_at(&html, width, height, &opts, time_ms);
    let t1 = Instant::now();
    let pix = lienzo::paint2::Pixmap {
        width: r.width as i32,
        height: r.height as i32,
        data: r.pixels,
    };
    lienzo::png::save(&pix, std::path::Path::new(&a.output))?;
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

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> anyhow::Result<Args> {
        let v: Vec<String> = s.split_whitespace().map(str::to_string).collect();
        parse_args(&v)
    }

    #[test]
    fn flags_take_values() {
        let a = parse("in.html out.png 80 60 --scale 2 --t 250 --base https://x/").unwrap();
        assert_eq!((a.width, a.height, a.scale), (80, 60, Some(2.)));
        assert_eq!(a.time_ms, 250.);
        assert_eq!(a.base.as_deref(), Some("https://x/"));
    }

    #[test]
    fn typos_and_missing_values_fail() {
        assert!(parse("in.html out.png 80").is_err());
        assert!(parse("in.html out.png 80 60 --scal 2").is_err());
        assert!(parse("in.html out.png 80 60 extra").is_err());
        assert!(parse("in.html out.png 80 60 --scale").is_err());
        assert!(parse("in.html out.png 80 60 --scale 0").is_err());
    }

    #[test]
    fn times_are_bounded() {
        assert!(parse("in.html out.png 80 60 --t inf").is_err());
        assert!(parse("in.html out.png 80 60 --t NaN").is_err());
        assert!(parse("in.html out.png 80 60 --t -1").is_err());
        assert!(parse("in.html out.png 80 60 --t 1e15").is_err());
        assert!(parse("in.html out.png 80 60 --t 86400000").is_ok());
    }
}
