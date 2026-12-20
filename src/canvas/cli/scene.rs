//! `scene`: frames that play a Rhai script of isometric shapes.

use std::path::{Path, PathBuf};

use serde_json::json;

use super::shot::{MAX_SHOT_PX, shot_scale};
use super::write::next_spot;
use super::{
    Args, Ctx, Fail, For, Res, applied, canvas_id, canvas_state, fetch_frame, find_page,
    frame_canvas, need_point, need_size, num, one_pos, parse, size, stdin_text,
};
use crate::canvas::client::{self, Op};

/// This group's lines in `arakun canvas --help`, under "Scenes".
pub(super) const HELP: &str =
    "  scene new <canvas> --name N --size WxH [--at x,y] [--page P] < scene.rhai
  scene put <frame> < scene.rhai      replace a scene frame's script
  scene cat <frame>                   its script to stdout
  scene shot <frame|file.rhai> [--t S] [--scale 2] [-o out.png]
                                      one moment to PNG; prints path WxH size
";

/// Each command's help: its usage lines, then what it prints.
pub(super) const COMMAND_HELP: &[(&str, &str)] = &[(
    "scene",
    "arakun canvas scene new <canvas> --name N --size WxH [--at x,y] [--page P] < scene.rhai\n\
arakun canvas scene put <frame> [--canvas C] < scene.rhai\n\
arakun canvas scene cat <frame> [--canvas C]\n\
arakun canvas scene shot <frame|file.rhai> [--t SECONDS] [--scale S] [-o out.png]\n\
                         [--size WxH] [--canvas C]\n\
  Scene frames play a Rhai script of isometric shapes in the frame, at the\n\
  display's rate in the app. new and put run the whole loop here first and refuse a\n\
  script that fails; new without stdin starts from a small template. new prints:\n\
  id page x,y wxh seq. shot draws the moment --t seconds into the loop (default 0)\n\
  at --scale (default 1) to $TMPDIR/arakun-canvas/ and prints: path WxH size; a\n\
  local .rhai draws at --size (default 800x600). `guide scene` has the format.\n",
)];

pub(super) fn scene<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let Some((sub, rest)) = args.split_first() else {
        return Err(Fail::Usage("scene", "new, put, cat or shot?".into()));
    };
    match sub.as_str() {
        "new" => scene_new(ctx, rest),
        "put" => scene_put(ctx, rest),
        "cat" => scene_cat(ctx, rest),
        "shot" => scene_shot(ctx, rest),
        _ => Err(Fail::Usage("scene", format!("no scene {sub}"))),
    }
}

/// Runs the whole loop of `source` here, so a script that fails never reaches a frame.
fn check_scene(source: &str) -> Res {
    crate::canvas::scene::Prepared::compile(source)
        .map(|_| ())
        .map_err(|e| Fail::Msg(format!("the scene does not run: {e}")))
}

fn scene_new<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("scene", args, &["--name", "--size", "--at", "--page"], &[])?;
    let canvas = one_pos("scene", &a, "canvas")?;
    let name = a
        .val("--name")
        .ok_or_else(|| Fail::Usage("scene", "--name is required".into()))?
        .to_string();
    let (w, h) =
        need_size("scene", &a)?.ok_or_else(|| Fail::Usage("scene", "--size is required".into()))?;
    let at = need_point("scene", &a)?;
    let source = stdin_text()?
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| crate::canvas::scene::TEMPLATE.to_string());
    check_scene(&source)?;
    let state = canvas_state(ctx, &canvas)?.value;
    let page = match a.val("--page") {
        Some(p) => find_page(&state, p)?.clone(),
        None => state
            .pages
            .first()
            .cloned()
            .ok_or_else(|| Fail::Msg(format!("{} has no pages", state.name)))?,
    };
    let (x, y) = at.unwrap_or_else(|| next_spot(&state, &page.id));
    let op = Op::CreateSceneFrame {
        page: Some(page.id.clone()),
        name,
        x,
        y,
        w,
        h,
        scene: source,
    };
    let r = ctx.client()?.apply(&state.id, &[op])?;
    if ctx.json {
        return ctx.json(&r.json);
    }
    let id = r
        .value
        .results
        .first()
        .and_then(|x| x.id.clone())
        .unwrap_or_default();
    ctx.print(&format!(
        "{id} page {} at {},{} {}x{} seq {}\n",
        page.id,
        num(x),
        num(y),
        num(w),
        num(h),
        r.value.seq
    ))
}

fn scene_put<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("scene", args, &["--canvas"], &[])?;
    let frame = one_pos("scene", &a, "frame")?;
    let scene = stdin_text()?
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            Fail::Usage(
                "scene",
                "pipe the script on stdin: scene put <frame> < scene.rhai".into(),
            )
        })?;
    check_scene(&scene)?;
    let canvas = frame_canvas(ctx, &frame, &a)?;
    let r = ctx
        .client()?
        .apply(&canvas, &[Op::SetScene { frame, scene }])?;
    applied(ctx, &r)
}

/// A scene frame with its script; an HTML frame is an error that says what to use.
fn scene_frame<W: std::io::Write>(
    ctx: &mut Ctx<W>,
    frame: &str,
    a: &Args,
) -> Res<client::Answer<client::Frame>> {
    let canvas = match a.val("--canvas") {
        Some(c) => Some(canvas_id(ctx, c)?),
        None => None,
    };
    let f = fetch_frame(ctx, frame, canvas.as_deref(), For::Read)?;
    if f.value.info.kind != "scene" {
        return Err(Fail::Msg(format!(
            "{frame} is an {} frame; `arakun canvas cat` and `shot` take it",
            f.value.info.kind
        )));
    }
    Ok(f)
}

fn scene_cat<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse("scene", args, &["--canvas"], &[])?;
    let frame = one_pos("scene", &a, "frame")?;
    let f = scene_frame(ctx, &frame, &a)?;
    if ctx.json {
        return ctx.json(&f.json);
    }
    ctx.print(&f.value.source)
}

fn scene_shot<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let a = parse(
        "scene",
        args,
        &["--t", "--scale", "--out", "--size", "--canvas"],
        &[],
    )?;
    let target = one_pos("scene", &a, "frame or .rhai file")?;
    let scale = shot_scale("scene", &a)?;
    let secs = match a.val("--t") {
        Some(t) => t
            .parse::<f32>()
            .ok()
            .filter(|t| t.is_finite())
            .ok_or_else(|| Fail::Usage("scene", format!("--t {t}: seconds into the loop")))?,
        None => 0.,
    };
    let local = Path::new(&target);
    let is_file = local.is_file()
        && local
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("rhai"));
    let (source, w, h, stem) = if is_file {
        let (w, h) = need_size("scene", &a)?.unwrap_or((800., 600.));
        let source =
            std::fs::read_to_string(local).map_err(|e| Fail::Msg(format!("{target}: {e}")))?;
        let stem = local
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "scene".into());
        (source, w, h, stem)
    } else {
        let f = scene_frame(ctx, &target, &a)?.value;
        (f.source, f.info.w, f.info.h, f.info.id)
    };
    let px = w * h * (scale as f64).powi(2);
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
            dir.join(format!(
                "{stem}-t{}@{}x.png",
                num(secs as f64),
                num(scale as f64)
            ))
        }
    };
    let t0 = std::time::Instant::now();
    let pixmap = std::panic::catch_unwind(|| {
        crate::canvas::scene::shot(&source, w as f32, h as f32, scale, secs)
    })
    .map_err(|_| Fail::Msg("the scene engine stopped on this script".into()))?
    .map_err(|e| Fail::Msg(format!("the scene does not run: {e}")))?;
    if let Some(dir) = out.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| Fail::Msg(format!("{}: {e}", dir.display())))?;
    }
    pixmap
        .save_png(&out)
        .map_err(|e| Fail::Msg(format!("{}: {e}", out.display())))?;
    let bytes = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    let (pw, ph) = (pixmap.width(), pixmap.height());
    if ctx.json {
        return ctx.json(&json!({
            "path": out.display().to_string(),
            "width": pw,
            "height": ph,
            "bytes": bytes,
            "t": secs,
            "ms": t0.elapsed().as_millis() as u64,
        }));
    }
    ctx.print(&format!("{} {pw}x{ph} {}\n", out.display(), size(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::cli::tests::s;

    #[test]
    fn scene_shot_draws_a_local_script_without_a_session() {
        let dir =
            std::env::temp_dir().join(format!("arakun-scene-shot-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rhai = dir.join("s.rhai");
        std::fs::write(&rhai, crate::canvas::scene::TEMPLATE).unwrap();
        let out = dir.join("s.png");
        let mut ctx = Ctx {
            json: false,
            client: None,
            known: Default::default(),
            out: Vec::new(),
        };
        let args = s(&[
            "shot",
            rhai.to_str().unwrap(),
            "--size",
            "300x200",
            "--t",
            "1.5",
            "--scale",
            "2",
            "-o",
            out.to_str().unwrap(),
        ]);
        scene(&mut ctx, &args).unwrap();
        let printed = String::from_utf8(ctx.out).unwrap();
        assert!(printed.contains(" 600x400 "), "{printed}");
        assert_eq!(
            image::open(&out).unwrap().to_rgba8().dimensions(),
            (600, 400)
        );
        assert!(ctx.client.is_none());
        // a broken script is an error that names the line, not a crash
        std::fs::write(&rhai, "let n = [];\nn.push(slab(1));\nn").unwrap();
        let mut ctx = Ctx {
            json: false,
            client: None,
            known: Default::default(),
            out: Vec::new(),
        };
        let e = scene(&mut ctx, &s(&["shot", rhai.to_str().unwrap()])).unwrap_err();
        assert!(matches!(&e, Fail::Msg(m) if m.contains("line 2")), "{e:?}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn scene_needs_a_subcommand_and_checks_scripts() {
        let mut ctx = Ctx {
            json: false,
            client: None,
            known: Default::default(),
            out: Vec::new(),
        };
        assert!(matches!(
            scene(&mut ctx, &s(&[])),
            Err(Fail::Usage("scene", _))
        ));
        assert!(matches!(
            scene(&mut ctx, &s(&["play", "f1"])),
            Err(Fail::Usage("scene", _))
        ));
        assert!(check_scene(crate::canvas::scene::TEMPLATE).is_ok());
        assert!(check_scene("[]").is_err());
    }
}
