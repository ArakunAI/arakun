//! `shot`: a frame or a local HTML file rendered to a PNG here with lienzo.

use std::path::{Path, PathBuf};

use lienzo::embed::SETTLED;
use serde_json::json;

use super::undrawn::{self, Undrawn};
use super::{
    Args, Ctx, Fail, For, Res, canvas_id, fetch_frame, need_size, num, one_pos, parse, size,
};
use crate::canvas::{client, raster};

/// This group's lines in `arakun canvas --help`, under "Read".
pub(super) const HELP: &str =
    "  shot <frame|file.html> [--scale 2] [--el <path> [--pad 16]] [-o out.png]
                                      render locally; prints path WxH size
  shot --page P --canvas C [--scale 0.5] [-o sheet.png]
                                      one contact sheet of the page's frames
";

/// Each command's help: its usage lines, then what it prints.
pub(super) const COMMAND_HELP: &[(&str, &str)] = &[(
    "shot",
    "arakun canvas shot <frame|file.html> [--scale S] [-o out.png] [--size WxH] [--canvas C]\n                   [--el <path> [--pad PX]] [--t SECONDS]\n  Renders with lienzo on this machine (no browser) and prints: path WxH size.\n  Scale 1 by default (2 for @2x); the PNG goes to $TMPDIR/arakun-canvas/.\n  A local .html renders at --size (default 1440x900), assets from the server:\n  check a frame before you send it. --el: only the element at that path (from\n  find), its border box and --pad px around it (default 16), inside the frame.\n  \
Animations are drawn finished; --t: that many seconds after the page loads.\n  \
A warning on stderr lists what is not drawn as asked, CSS lienzo does not\n  \
take or a font nobody brings: the first element, the CSS as written, and why.\n\
arakun canvas shot --page P --canvas C [--scale S] [-o sheet.png]\n  \
One contact sheet of every HTML frame on page P (id, name or number): frames\n  \
tiled top to bottom, left to right, each labeled with its frame id and name.\n  \
Scale 0.5 by default, a third of the bytes of a full-size PNG. Prints: path\n  \
WxH size, then one line per frame: id name. Scene frames are skipped.\n",
)];

/// `--scale` of a shot: a number from 0 to 8, 1 when not given.
pub(super) fn shot_scale(cmd: &'static str, a: &Args) -> Res<f32> {
    match a.val("--scale") {
        Some(s) => s
            .parse::<f32>()
            .ok()
            .filter(|s| s.is_finite() && *s > 0. && *s <= 8.)
            .ok_or_else(|| Fail::Usage(cmd, format!("--scale {s}: a number from 0 to 8"))),
        None => Ok(1.),
    }
}

/// `--t` of a shot in ms: seconds into the frame's animations, or the frame at rest.
pub(super) fn shot_time(a: &Args) -> Res<f64> {
    let Some(t) = a.val("--t") else {
        return Ok(SETTLED);
    };
    t.parse::<f64>()
        .ok()
        .filter(|t| t.is_finite() && *t >= 0.)
        .map(|t| t * 1000.)
        .ok_or_else(|| Fail::Usage("shot", format!("--t {t}: seconds into the animations")))
}

/// The largest render `shot` makes, in device pixels.
pub(super) const MAX_SHOT_PX: f64 = 80e6;

pub(super) fn shot<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse(
        "shot",
        args,
        &[
            "--scale", "--out", "--size", "--canvas", "--el", "--pad", "--page", "--t",
        ],
        &[],
    )?;
    if a.val("--page").is_some() {
        let scale = if a.val("--scale").is_some() {
            shot_scale("shot", &a)?
        } else {
            super::sheet::SHEET_SCALE
        };
        return super::sheet::shot_page(ctx, &a, scale);
    }
    let time_ms = shot_time(&a)?;
    let target = one_pos("shot", &a, "frame or .html file")?;
    let scale = shot_scale("shot", &a)?;
    let el = a
        .val("--el")
        .map(|p| {
            crate::canvas::query::parse_path(p).ok_or_else(|| {
                Fail::Usage("shot", format!("--el {p}: a path like 1.0.2, from find"))
            })
        })
        .transpose()?;
    let pad = match a.val("--pad") {
        Some(p) => p
            .parse::<f32>()
            .ok()
            .filter(|p| p.is_finite() && *p >= 0.)
            .ok_or_else(|| Fail::Usage("shot", format!("--pad {p}: px around the element")))?,
        None => 16.,
    };
    if a.val("--pad").is_some() && el.is_none() {
        return Err(Fail::Usage("shot", "--pad goes with --el".into()));
    }
    let local = Path::new(&target);
    let is_file = local.is_file()
        && local
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
    let (html, w, h, stem) = if is_file {
        let (w, h) = need_size("shot", &a)?.unwrap_or((1440., 900.));
        let html =
            std::fs::read_to_string(local).map_err(|e| Fail::Msg(format!("{target}: {e}")))?;
        let stem = local
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "page".into());
        (html, w, h, stem)
    } else {
        let canvas = match a.val("--canvas") {
            Some(c) => Some(canvas_id(ctx, c)?),
            None => None,
        };
        let f = fetch_frame(ctx, &target, canvas.as_deref(), For::Read)?.value;
        if f.info.kind == "scene" {
            return Err(Fail::Msg(format!(
                "{target} is a scene frame; use `arakun canvas scene shot {target}`"
            )));
        }
        (f.source, f.info.w, f.info.h, f.info.id)
    };
    let (w, h) = (w.ceil() as u32, h.ceil() as u32);
    let px = w as f64 * h as f64 * (scale as f64).powi(2);
    if px > MAX_SHOT_PX {
        return Err(Fail::Msg(format!(
            "{w}x{h} at scale {scale} is {:.0} Mpx; use a smaller --scale",
            px / 1e6
        )));
    }
    let out = match a.val("--out") {
        Some(o) => PathBuf::from(o),
        None => {
            let dir = std::env::temp_dir().join("arakun-canvas");
            std::fs::create_dir_all(&dir)
                .map_err(|e| Fail::Msg(format!("{}: {e}", dir.display())))?;
            let part = el
                .as_ref()
                .map(|p| format!("-{}", crate::canvas::query::fmt_path(p)))
                .unwrap_or_default();
            dir.join(format!("{stem}{part}@{}x.png", num(scale as f64)))
        }
    };
    // Relative asset paths (`/assets/<hash>.png`) load from the server, as in the app.
    // Read after the fetch: it may have moved to the server's former name.
    let base = format!("{}/", client::base_url());
    let t0 = std::time::Instant::now();
    let view = View {
        html: &html,
        w,
        h,
        scale,
        time_ms,
        el: el.as_deref().map(|path| (path, pad)),
    };
    let png = render(&view, &base, &out).map_err(Fail::Msg)?;
    if ctx.json {
        return ctx.json(&json!({
            "path": out.display().to_string(),
            "width": png.w,
            "height": png.h,
            "bytes": png.bytes,
            "ms": t0.elapsed().as_millis() as u64,
            "undrawn": png.undrawn.iter().map(Undrawn::json).collect::<Vec<_>>(),
        }));
    }
    undrawn::warn(&png.undrawn);
    ctx.print(&format!(
        "{} {}x{} {}\n",
        out.display(),
        png.w,
        png.h,
        size(png.bytes)
    ))
}

/// A frame to draw: its HTML in a `w`×`h` viewport, at a scale and a moment (ms into its
/// animations).
struct View<'a> {
    html: &'a str,
    w: u32,
    h: u32,
    scale: f32,
    time_ms: f64,
    /// The part around an element's border box, this many CSS px out on each side; the
    /// whole frame without one.
    el: Option<(&'a [u32], f32)>,
}

/// The file `render` wrote.
struct Png {
    w: u32,
    h: u32,
    bytes: u64,
    undrawn: Vec<Undrawn>,
}

/// Draws `view` with assets from `base` into a PNG at `out`.
fn render(view: &View, base: &str, out: &Path) -> Result<Png, String> {
    // lienzo is young: a page it chokes on must end in an error, not a crash.
    let (rendered, undrawn) =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| draw(view, base)))
            .map_err(|_| "lienzo could not render this frame (it panicked)".to_string())??;
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    image::save_buffer_with_format(
        out,
        &rendered.rgba(),
        rendered.width,
        rendered.height,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .map_err(|e| format!("{}: {e}", out.display()))?;
    Ok(Png {
        w: rendered.width,
        h: rendered.height,
        bytes: std::fs::metadata(out).map(|m| m.len()).unwrap_or(0),
        undrawn,
    })
}

/// The pixels of `view`, and what lienzo left out of the frame.
fn draw(view: &View, base: &str) -> Result<(lienzo::embed::Rendered, Vec<Undrawn>), String> {
    let mut page = lienzo::embed::Page::new(view.html, &raster::options(Some(base), view.scale));
    let undrawn = undrawn::of(&page, view.w as f64, view.h as f64);
    let Some((path, pad)) = view.el else {
        return Ok((page.render(view.w, view.h, view.time_ms).0, undrawn));
    };
    let rec = page.record(view.w, view.h, view.time_ms, view.scale);
    let n = page.node_at_path(path).ok_or_else(|| {
        format!(
            "no element at {}; `arakun canvas find` prints paths",
            crate::canvas::query::fmt_path(path)
        )
    })?;
    let [x, y, bw, bh] = page
        .boxes(n)
        .ok_or("the element draws nothing (display: none)")?
        .border
        .bounds();
    let (s, (pw, ph)) = (rec.scale(), rec.size());
    let x0 = ((x - pad) * s).floor().clamp(0., pw as f32) as u32;
    let y0 = ((y - pad) * s).floor().clamp(0., ph as f32) as u32;
    let x1 = ((x + bw + pad) * s).ceil().clamp(0., pw as f32) as u32;
    let y1 = ((y + bh + pad) * s).ceil().clamp(0., ph as f32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return Err("the element is outside the frame".to_string());
    }
    Ok((rec.render_region([x0, y0, x1 - x0, y1 - y0]), undrawn))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};

    use crate::canvas::cli::command_help;
    use crate::canvas::cli::tests::s;
    use crate::canvas::client::Client;
    use serde_json::json;

    #[test]
    fn shot_renders_a_local_file() {
        let dir = std::env::temp_dir().join(format!("arakun-canvas-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let html = dir.join("p.html");
        std::fs::write(&html, "<body style='margin:0;background:#123456'><p>Hi</p>").unwrap();
        let out = dir.join("p.png");
        let mut ctx = Ctx {
            json: false,
            client: None,
            known: Default::default(),
            out: Vec::new(),
        };
        let args = s(&[
            html.to_str().unwrap(),
            "--size",
            "200x100",
            "--scale",
            "2",
            "-o",
            out.to_str().unwrap(),
        ]);
        shot(&mut ctx, &args).unwrap();
        let printed = String::from_utf8(ctx.out).unwrap();
        assert!(printed.contains(" 400x200 "), "{printed}");
        let img = image::open(&out).unwrap().to_rgba8();
        assert_eq!(img.dimensions(), (400, 200));
        assert_eq!(img.get_pixel(390, 190).0, [0x12, 0x34, 0x56, 0xff]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn shot_draws_animations_finished_and_says_what_is_not_drawn() {
        let dir = std::env::temp_dir().join(format!("arakun-canvas-rest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let html = dir.join("p.html");
        std::fs::write(
            &html,
            "<style>body{margin:0} @keyframes in{from{opacity:0}}
             p{margin:0;height:50px;background:#000;animation:in 1s both;zoom:2}</style><p>",
        )
        .unwrap();
        let out = dir.join("p.png");
        let taken = |t: &[&str]| {
            let mut ctx = Ctx {
                json: true,
                client: None,
                known: Default::default(),
                out: Vec::new(),
            };
            let mut args = s(&[html.to_str().unwrap(), "--size", "40x40"]);
            args.extend(s(&["-o", out.to_str().unwrap()]));
            args.extend(s(t));
            shot(&mut ctx, &args).unwrap();
            let printed: serde_json::Value = serde_json::from_slice(&ctx.out).unwrap();
            let img = image::open(&out).unwrap().to_rgba8();
            (img.get_pixel(5, 5).0[0], printed["undrawn"].clone())
        };
        let found = json!([{
            "path": "1.0", "element": "p", "count": 1,
            "css": "zoom: 2", "problem": "not supported",
        }]);
        assert_eq!(taken(&[]), (0, found.clone()));
        assert_eq!(taken(&["--t", "0"]), (255, found));
        let halfway = taken(&["--t", "0.5"]).0;
        assert!((1..255).contains(&halfway), "{halfway}");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A server that gives each connection the next answer, for commands that call it.
    fn serve(answers: Vec<String>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for body in answers {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut buf = [0u8; 8192];
                let mut req = Vec::new();
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => req.extend_from_slice(&buf[..n]),
                    }
                }
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        url
    }

    #[test]
    fn shot_page_tiles_the_frames_into_one_labeled_sheet() {
        let dir = std::env::temp_dir().join(format!("arakun-canvas-sheet-{}", std::process::id()));
        let out = dir.join("sheet.png");
        let url = serve(vec![
            r#"{"canvases":[{"id":"cv1","name":"Demo","frames":3,"pages":2,"bytes":1,"seq":1,"role":"owner"}]}"#.into(),
            json!({
                "id": "cv1", "name": "Demo", "seq": 3,
                "pages": [{"id": "p1", "name": "Home page"}, {"id": "p2", "name": "Other"}],
                "frames": [
                    {"id": "b2", "page": "p1", "name": "Phone <1>", "kind": "html", "x": 300, "y": 0, "w": 100, "h": 200, "z": 1, "locked": false, "bytes": 1, "rev": 1},
                    {"id": "a1", "page": "p1", "name": "Desktop", "kind": "html", "x": 0, "y": 0, "w": 400, "h": 200, "z": 0, "locked": false, "bytes": 1, "rev": 1},
                    {"id": "s3", "page": "p1", "name": "Anim", "kind": "scene", "x": 0, "y": 300, "w": 100, "h": 100, "z": 2, "locked": false, "bytes": 1, "rev": 1},
                    {"id": "o4", "page": "p2", "name": "Elsewhere", "kind": "html", "x": 0, "y": 0, "w": 100, "h": 100, "z": 0, "locked": false, "bytes": 1, "rev": 1}
                ],
                "components": [], "tokens": [], "themes": []
            })
            .to_string(),
            json!({"frames": [
                {"id": "a1", "rev": 1, "source": "<body style='margin:0;background:#ff0000'>"},
                {"id": "b2", "rev": 1, "source": "<body style='margin:0;background:#0000ff'>"}
            ]})
            .to_string(),
        ]);
        let mut ctx = Ctx {
            json: false,
            client: Some(Client::new(&url, "test-session".into())),
            known: Default::default(),
            out: Vec::new(),
        };
        let args = s(&[
            "--page",
            "home PAGE",
            "--canvas",
            "demo",
            "-o",
            out.to_str().unwrap(),
        ]);
        shot(&mut ctx, &args).unwrap();
        let printed = String::from_utf8(ctx.out).unwrap();
        let lines: Vec<_> = printed.lines().collect();
        // top to bottom, left to right; the scene and the other page's frame are left out
        assert_eq!(&lines[1..], ["a1 Desktop", "b2 Phone <1>"], "{printed}");
        let img = image::open(&out).unwrap().to_rgba8();
        assert!(lines[0].starts_with(&out.display().to_string()));
        assert!(lines[0].contains(&format!(" {}x{} ", img.width(), img.height())));
        // at 0.5: a 200x100 tile and a 50x100 one, plus margins and label strips
        assert!(
            img.width() < 400 && img.height() < 300,
            "{:?}",
            img.dimensions()
        );
        let has = |c: [u8; 4]| img.pixels().any(|p| p.0 == c);
        assert!(has([0xff, 0, 0, 0xff]), "the desktop tile is red");
        assert!(has([0, 0, 0xff, 0xff]), "the phone tile is blue");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn shot_page_needs_a_canvas_and_no_frame() {
        let run = |args: &[&str]| {
            let mut ctx = Ctx {
                json: false,
                client: None,
                known: Default::default(),
                out: Vec::new(),
            };
            shot(&mut ctx, &s(args))
        };
        assert!(matches!(
            run(&["--page", "1"]),
            Err(Fail::Usage("shot", m)) if m.contains("--canvas")
        ));
        assert!(matches!(
            run(&["f1", "--page", "1", "--canvas", "c"]),
            Err(Fail::Usage("shot", _))
        ));
        assert!(matches!(
            run(&["--page", "1", "--canvas", "c", "--el", "1.0"]),
            Err(Fail::Usage("shot", _))
        ));
        assert!(matches!(
            run(&["--page", "1", "--canvas", "c", "--scale", "9"]),
            Err(Fail::Usage("shot", _))
        ));
    }

    #[test]
    fn shot_help_describes_the_page_sheet() {
        let help = command_help("shot").unwrap();
        assert!(help.contains("--page P --canvas C"));
        assert!(HELP.contains("shot --page P --canvas C"));
    }

    #[test]
    fn shot_crops_to_an_element() {
        let dir = std::env::temp_dir().join(format!("arakun-canvas-el-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let html = dir.join("p.html");
        std::fs::write(
            &html,
            "<body style='margin:0;background:#fff'>\
             <div style='position:absolute;left:50px;top:20px;width:40px;height:30px;background:#f00'></div>\
             <div style='position:absolute;left:0;top:90px;width:10px;height:10px;background:#00f'></div>",
        )
        .unwrap();
        let out = dir.join("el.png");
        let run = |args: &[&str]| {
            let mut ctx = Ctx {
                json: false,
                client: None,
                known: Default::default(),
                out: Vec::new(),
            };
            shot(&mut ctx, &s(args)).map(|_| String::from_utf8(ctx.out).unwrap())
        };
        let (h, o) = (html.to_str().unwrap(), out.to_str().unwrap());
        let printed = run(&[
            h, "--size", "200x100", "--scale", "2", "--el", "1.0", "--pad", "5", "-o", o,
        ])
        .unwrap();
        // (40 + 2·5) × (30 + 2·5) at 2x
        assert!(printed.contains(" 100x80 "), "{printed}");
        let img = image::open(&out).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(50, 40).0, [0xff, 0, 0, 0xff]);
        assert_eq!(img.get_pixel(2, 2).0, [0xff, 0xff, 0xff, 0xff]);
        // the pad stops at the frame's edge
        let printed = run(&[h, "--size", "200x100", "--el", "1.1", "-o", o]).unwrap();
        assert!(printed.contains(" 26x26 "), "{printed}");
        assert!(
            matches!(run(&[h, "--el", "1.9", "-o", o]), Err(Fail::Msg(m)) if m.contains("no element"))
        );
        assert!(matches!(
            run(&[h, "--el", "x"]),
            Err(Fail::Usage("shot", _))
        ));
        assert!(matches!(
            run(&[h, "--pad", "4"]),
            Err(Fail::Usage("shot", _))
        ));
        let _ = std::fs::remove_dir_all(dir);
    }
}
