//! `open`: shows a canvas in the Canvas tab of the running app, at a page and a frame, so
//! an agent can put what it made in front of a person. It looks the names up here and
//! sends ids to the window as the `open-canvas` action, over the control socket.

use std::path::PathBuf;

use serde_json::json;

use super::{Ctx, Fail, For, Res, canvas_state, fetch_frame, find_page, parse};
use crate::canvas::client::CanvasState;
use crate::control::{ActionRequest, Reply, Request};

/// This group's lines in `arakun canvas --help`, under "Read".
pub(super) const HELP: &str = "  open <canvas> [--page P] [--frame F]
                                      show it in the app, the frame selected
";

/// Each command's help: its usage lines, then what it prints.
pub(super) const COMMAND_HELP: &[(&str, &str)] = &[(
    "open",
    "arakun canvas open <canvas> [--page P] [--frame F]
arakun canvas open --frame F
  Shows the canvas in the Canvas tab of the running Arakun and brings its window
  up: on page P (id, name or number), or the page frame F is on, with F zoomed
  to fit and selected. Prints: opened <canvas> [page <id>] [frame <id>].
  Fails when the app is not running; nothing else needs it.
",
)];

/// What the window is asked, and what it answers; tests stand in for it.
type Send<'a> = &'a dyn Fn(&Request) -> std::io::Result<Reply>;

pub(super) fn open<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    open_with(
        ctx,
        args,
        crate::control::app_running(),
        &crate::control::send,
    )
}

fn open_with<W: std::io::Write>(
    ctx: &mut Ctx<W>,
    args: &[String],
    running: bool,
    send: Send,
) -> Res {
    let a = parse("open", args, &["--page", "--frame"], &[])?;
    let frame = a.val("--frame").map(str::to_string);
    if a.pos.len() > 1 {
        return Err(Fail::Usage("open", "one canvas only".into()));
    }
    if a.pos.is_empty() && frame.is_none() {
        return Err(Fail::Usage("open", "which canvas?".into()));
    }
    // before the server is asked anything: without the window there is nothing to do
    if !running {
        return Err(Fail::Msg(NOT_RUNNING.into()));
    }
    let canvas = match (a.pos.first(), &frame) {
        (Some(c), _) => c.clone(),
        (None, Some(f)) => fetch_frame(ctx, f, None, For::Read)?.value.canvas,
        (None, None) => unreachable!("checked above"),
    };
    let state = canvas_state(ctx, &canvas)?.value;
    let page = target(&state, a.val("--page"), frame.as_deref())?;
    let req = request(&state.id, page.as_deref(), frame.as_deref());
    let reply = match send(&req) {
        Ok(reply) => reply,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Err(Fail::Msg(NOT_RUNNING.into()));
        }
        Err(e) => return Err(Fail::Msg(format!("could not reach the app: {e}"))),
    };
    if !reply.ok {
        return Err(Fail::Msg(refused(&reply)));
    }
    if ctx.json {
        return ctx.json(&json!({"canvas": state.id, "page": page, "frame": frame}));
    }
    let mut line = format!("opened {}", state.id);
    if let Some(p) = &page {
        line.push_str(&format!(" page {p}"));
    }
    if let Some(f) = &frame {
        line.push_str(&format!(" frame {f}"));
    }
    line.push('\n');
    ctx.print(&line)
}

const NOT_RUNNING: &str = "the Arakun app is not running; start it, then run this again";

/// The page to show, by id: `--page`, or the one the frame is on. A frame and a page it is
/// not on don't go together.
fn target(state: &CanvasState, page: Option<&str>, frame: Option<&str>) -> Res<Option<String>> {
    let page = page.map(|p| find_page(state, p)).transpose()?;
    let Some(frame) = frame else {
        return Ok(page.map(|p| p.id.clone()));
    };
    let Some(f) = state.frames.iter().find(|f| f.id == frame) else {
        return Err(Fail::Msg(format!(
            "no frame {frame} on {}; `arakun canvas show {}` lists them",
            state.name, state.id
        )));
    };
    match page {
        Some(p) if p.id != f.page => Err(Fail::Msg(format!(
            "frame {frame} is on page {}, not on {}",
            f.page, p.id
        ))),
        _ => Ok(Some(f.page.clone())),
    }
}

/// The `open-canvas` action for the window, by ids.
fn request(canvas: &str, page: Option<&str>, frame: Option<&str>) -> Request {
    let mut args = vec![("canvas".to_string(), canvas.to_string())];
    if let Some(p) = page {
        args.push(("page".into(), p.into()));
    }
    if let Some(f) = frame {
        args.push(("frame".into(), f.into()));
    }
    Request {
        cmd: "action".into(),
        args: Vec::new(),
        cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/")),
        side: false,
        action: Some(ActionRequest {
            name: "open-canvas".into(),
            args,
            env: None,
        }),
        sandboxed: false,
    }
}

/// Why the window did not open it, in words that say what to do.
fn refused(reply: &Reply) -> String {
    // a window from before `open-canvas` took arguments
    if reply.code.as_deref() == Some("bad-argument") && reply.message.contains("takes no --") {
        return "the running Arakun is older than this command; run arakun restart to start \
                the new one"
            .into();
    }
    if reply.message.is_empty() {
        return "the app did not open it".into();
    }
    reply.message.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::cli::tests::{s, state};

    fn ctx() -> Ctx<Vec<u8>> {
        Ctx {
            json: false,
            client: None,
            known: Default::default(),
            out: Vec::new(),
        }
    }

    #[test]
    fn a_frame_picks_its_page() {
        let st = state();
        assert_eq!(target(&st, None, None).unwrap(), None);
        assert_eq!(
            target(&st, Some("onboarding"), None).unwrap().as_deref(),
            Some("p2")
        );
        assert_eq!(
            target(&st, None, Some("f3")).unwrap().as_deref(),
            Some("p2")
        );
        assert_eq!(
            target(&st, Some("2"), Some("f3")).unwrap().as_deref(),
            Some("p2")
        );
        for (page, frame, says) in [
            (None, Some("f9"), "no frame f9 on Demo App"),
            (Some("1"), Some("f3"), "frame f3 is on page p2, not on p1"),
            (Some("9"), None, "no page 9"),
        ] {
            match target(&st, page, frame) {
                Err(Fail::Msg(m)) => assert!(m.starts_with(says), "{m}"),
                other => panic!("{page:?} {frame:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn the_window_is_asked_by_ids() {
        let req = request("cv1", Some("p2"), Some("f3"));
        assert_eq!(req.cmd, "action");
        let action = req.action.unwrap();
        assert_eq!(action.name, "open-canvas");
        assert_eq!(
            action.args,
            [
                ("canvas".to_string(), "cv1".to_string()),
                ("page".into(), "p2".into()),
                ("frame".into(), "f3".into()),
            ]
        );
        let def = crate::actions::find("open-canvas").unwrap();
        for (name, _) in &action.args {
            assert!(def.args.iter().any(|a| a.name == name), "{name}");
        }
        assert_eq!(request("cv1", None, None).action.unwrap().args.len(), 1);
    }

    #[test]
    fn without_the_app_it_says_so_before_asking_the_server() {
        let never = |_: &Request| -> std::io::Result<Reply> { panic!("sent") };
        let mut c = ctx();
        match open_with(&mut c, &s(&["Demo App", "--frame", "f3"]), false, &never) {
            Err(Fail::Msg(m)) => assert_eq!(m, NOT_RUNNING),
            other => panic!("{other:?}"),
        }
        assert!(c.client.is_none());
        for (args, says) in [
            (&[][..], "which canvas?"),
            (&["a", "b"], "one canvas only"),
            (&["a", "--zoom", "2"], "unknown flag --zoom"),
        ] {
            match open_with(&mut ctx(), &s(args), true, &never) {
                Err(Fail::Usage("open", m)) => assert_eq!(m, says),
                other => panic!("{args:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn an_old_window_is_told_apart() {
        let old = Reply {
            ok: false,
            message: "open-canvas takes no --canvas".into(),
            code: Some("bad-argument".into()),
            data: None,
        };
        assert!(refused(&old).contains("arakun restart"));
        let sandboxed = Reply {
            ok: false,
            message: "open-canvas needs a person's approval".into(),
            code: Some("needs-approval".into()),
            data: None,
        };
        assert_eq!(refused(&sandboxed), sandboxed.message);
    }
}
