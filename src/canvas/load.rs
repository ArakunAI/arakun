//! Where a canvas comes from: a JSON file (Doop's `get_canvas` shape, or a list of
//! frames), a folder with a `canvas.json` (a saved canvas:
//! every page, each frame's HTML in a file and its images saved beside it), a single
//! `.html`, or a Doop canvas URL read through Doop's MCP endpoint with an agent key.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde_json::{Value, json};

use super::{Document, Frame, Page};

/// Frames without a size of their own (a bare `.html`) get a desktop viewport.
const DEFAULT_SIZE: (u32, u32) = (1440, 1024);
/// Room between frames laid out in a grid, in canvas pixels.
const GRID_GAP: f32 = 160.;
const GRID_COLUMNS: usize = 6;
/// Where `arakun canvas <doop url>` finds the agent key when DOOP_KEY is unset.
const KEY_FILE: &str = ".config/arakun/doop_key";

/// Reads `source`: a path or a Doop URL (`https://doop.design/c/<id>`).
pub fn load(source: &str) -> Result<Document, String> {
    if source.starts_with("http://") || source.starts_with("https://") {
        return doop(source);
    }
    let path = PathBuf::from(source);
    let file = if path.is_dir() {
        path.join("canvas.json")
    } else {
        path.clone()
    };
    if file.extension().is_some_and(|x| x == "html" || x == "htm") {
        let html =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let name = file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut frame = Frame::new(
            name.clone(),
            name.clone(),
            0.,
            0.,
            DEFAULT_SIZE.0,
            DEFAULT_SIZE.1,
            html,
        );
        frame.base_url = file_url(&file);
        return Ok(Document {
            name: name.clone(),
            source: source.into(),
            pages: vec![Page {
                id: name.clone(),
                name,
                frames: vec![frame],
            }],
            base_url: None,
        });
    }
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    let value: Value =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    let dir = file.parent().unwrap_or(Path::new(".")).to_path_buf();
    let default_name = file
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    from_json(unwrap_mcp(value)?, Some(&dir), &default_name, source)
}

/// A saved MCP reply (`{"result":{"content":[{"text": "<json>"}]}}`) holds the canvas as text.
fn unwrap_mcp(v: Value) -> Result<Value, String> {
    match v["result"]["content"][0]["text"].as_str() {
        Some(text) => serde_json::from_str(text).map_err(|e| format!("the saved MCP reply: {e}")),
        None => Ok(v),
    }
}

/// A canvas object (`{name, pages, frames: [...]}`) or a bare list of frames, which is
/// laid out in a grid. A frame's HTML is inline (`html`), in a file (`html_path`, or
/// `html` naming an existing `.html` file), or in `f_<id>.html` next to the JSON, the
/// way Doop exports are saved. Frames go to the page their `pageId` names, in the
/// order of `pages`; a frame on no known page goes to a last "Other" page. Without a
/// `dir` (a canvas read from Doop) only inline HTML counts: a reply must not be able
/// to name files on this machine and have them read into the canvas.
fn from_json(
    v: Value,
    dir: Option<&Path>,
    default_name: &str,
    source: &str,
) -> Result<Document, String> {
    let (name, list, placed) = match &v {
        Value::Array(list) => (default_name.to_string(), list.clone(), false),
        Value::Object(o) => {
            let list = o
                .get("frames")
                .and_then(Value::as_array)
                .cloned()
                .ok_or("no \"frames\" in the canvas JSON")?;
            let name = o
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(default_name)
                .to_string();
            (name, list, true)
        }
        _ => return Err("the canvas JSON is neither an object nor a list".into()),
    };
    let mut pages: Vec<Page> = v["pages"]
        .as_array()
        .map(|ps| {
            ps.iter()
                .filter_map(|p| {
                    let id = p["id"].as_str()?.to_string();
                    let name = p["name"].as_str().unwrap_or(&id).to_string();
                    Some(Page {
                        id,
                        name,
                        frames: Vec::new(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let paged = !pages.is_empty();
    if !paged {
        pages.push(Page {
            id: String::new(),
            name: name.clone(),
            frames: Vec::new(),
        });
    }
    let mut other = Vec::new();
    for (n, f) in list.iter().enumerate() {
        let id = str_of(f, &["id"]).unwrap_or_else(|| format!("frame{}", n + 1));
        let (html, html_file) = frame_html(f, &id, dir)?;
        let w = num_of(f, &["width", "w"]).map_or(DEFAULT_SIZE.0, |v| v.max(1.) as u32);
        let h = num_of(f, &["height", "h"]).map_or(DEFAULT_SIZE.1, |v| v.max(1.) as u32);
        let (x, y) = (
            num_of(f, &["x"]).unwrap_or(0.),
            num_of(f, &["y"]).unwrap_or(0.),
        );
        let label = str_of(f, &["name"]).unwrap_or_else(|| id.clone());
        let mut frame = Frame::new(id, label, x as f32, y as f32, w, h, html);
        frame.base_url = html_file.as_deref().and_then(file_url);
        match f["pageId"].as_str() {
            Some(p) if paged => match pages.iter_mut().find(|pg| pg.id == p) {
                Some(pg) => pg.frames.push(frame),
                None => other.push(frame),
            },
            _ => pages[0].frames.push(frame),
        }
    }
    if !other.is_empty() {
        pages.push(Page {
            id: "other".into(),
            name: "Other".into(),
            frames: other,
        });
    }
    if !placed {
        for p in &mut pages {
            grid(&mut p.frames);
        }
    }
    // Where relative URLs pointed when the frames were saved without rewriting them.
    let base_url = str_of(&v, &["baseUrl", "base_url"]);
    Ok(Document {
        name,
        source: source.into(),
        pages,
        base_url,
    })
}

/// `path` as the `file://` URL lienzo resolves a frame's relative URLs against.
fn file_url(path: &Path) -> Option<String> {
    let abs = std::path::absolute(path).ok()?;
    Some(lienzo::embed::file_url(&abs))
}

/// A frame's HTML, and the file it was read from when it was in one.
fn frame_html(
    f: &Value,
    id: &str,
    dir: Option<&Path>,
) -> Result<(String, Option<PathBuf>), String> {
    let Some(dir) = dir else {
        return str_of(f, &["html"])
            .map(|h| (h, None))
            .ok_or_else(|| format!("frame {id} has no HTML"));
    };
    let read = |p: PathBuf| {
        std::fs::read_to_string(&p)
            .map(|h| (h, Some(p.clone())))
            .map_err(|e| format!("{}: {e}", p.display()))
    };
    let at = |p: &str| {
        if Path::new(p).is_absolute() {
            PathBuf::from(p)
        } else {
            dir.join(p)
        }
    };
    if let Some(p) = str_of(f, &["html_path", "file"]) {
        return read(at(&p));
    }
    if let Some(h) = str_of(f, &["html"]) {
        // corpus.json style: `html` names the file
        if !h.contains('<') && h.ends_with(".html") {
            return read(at(&h));
        }
        return Ok((h, None));
    }
    let beside = dir.join(format!("f_{id}.html"));
    if beside.exists() {
        return read(beside);
    }
    Err(format!(
        "frame {id} has no HTML (no html, html_path or f_{id}.html)"
    ))
}

fn str_of(v: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|k| v[*k].as_str().map(str::to_string))
}

fn num_of(v: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|k| v[*k].as_f64())
}

/// Rows of `GRID_COLUMNS`, each row as tall as its tallest frame.
fn grid(frames: &mut [Frame]) {
    let mut y = 0.;
    for row in frames.chunks_mut(GRID_COLUMNS) {
        let mut x = 0.;
        let mut tall = 0f32;
        for f in row {
            f.x = x;
            f.y = y;
            x += f.w as f32 + GRID_GAP;
            tall = tall.max(f.h as f32);
        }
        y += tall + GRID_GAP;
    }
}

// ---------------------------------------------------------------------------
// Doop

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .user_agent("arakun")
            .build()
            .into()
    })
}

/// `https://<host>/c/<canvas id>[?…]` → (origin, canvas id).
fn parse_doop_url(url: &str) -> Option<(String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let (host, path) = rest.split_once('/')?;
    let id = path.strip_prefix("c/")?.split(['/', '?', '#']).next()?;
    (!id.is_empty()).then(|| (format!("{scheme}://{host}"), id.to_string()))
}

/// Doop instances the agent key may go to: the hosted ones, and any the user signed
/// in to in the Doop tab. Anything else could be a link made to collect the key.
/// Compared by canonical origin, so `doop.arakun.dev` and `doop.arakun.ai` are one.
fn trusted_origin(origin: &str, signed_in: &[String]) -> bool {
    use crate::cloud::canonical_origin;
    const HOSTED: [&str; 2] = [crate::doop::DEFAULT_HOST, "https://doop.arakun.ai"];
    let origin = canonical_origin(origin);
    HOSTED
        .into_iter()
        .chain(signed_in.iter().map(String::as_str))
        .any(|h| canonical_origin(h) == origin)
}

fn doop_key() -> Result<String, String> {
    if let Some(k) = std::env::var("DOOP_KEY")
        .ok()
        .filter(|k| !k.trim().is_empty())
    {
        return Ok(k.trim().to_string());
    }
    let file = std::env::var_os("HOME").map(|h| Path::new(&h).join(KEY_FILE));
    file.and_then(|f| std::fs::read_to_string(f).ok())
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty())
        .ok_or_else(|| format!("no Doop agent key: mint one in Doop's Settings and put it in DOOP_KEY or ~/{KEY_FILE}"))
}

/// One tool call on Doop's stateless MCP endpoint; the tool's text reply, parsed.
fn call(origin: &str, key: &str, tool: &str, args: Value) -> Result<Value, String> {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}});
    let request = ureq::http::Request::builder()
        .method("POST")
        .uri(format!("{origin}/mcp"))
        .header("Authorization", format!("Bearer {key}"))
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(body.to_string())
        .map_err(|e| e.to_string())?;
    let mut response = agent().run(request).map_err(|e| format!("{origin}: {e}"))?;
    let text = response
        .body_mut()
        .with_config()
        .limit(64 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| e.to_string())?;
    // A streamable-HTTP server may answer as server-sent events: the last data line is the reply.
    let text = match text
        .lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .next_back()
    {
        Some(data) => data.trim().to_string(),
        None => text,
    };
    let reply: Value = serde_json::from_str(&text).map_err(|e| format!("{tool}: {e}"))?;
    if let Some(msg) = reply["error"]["message"].as_str() {
        return Err(format!("Doop: {msg}"));
    }
    let content = reply["result"]["content"][0]["text"]
        .as_str()
        .ok_or_else(|| format!("{tool}: an empty reply"))?;
    if reply["result"]["isError"].as_bool() == Some(true) {
        return Err(format!("Doop: {content}"));
    }
    serde_json::from_str(content).map_err(|e| format!("{tool}: {e}"))
}

/// Every page of a Doop canvas, each frame's HTML read with `get_frame` (components
/// written out in full: lienzo has no `<doop-use>`).
fn doop(url: &str) -> Result<Document, String> {
    let (origin, id) =
        parse_doop_url(url).ok_or("a Doop canvas URL looks like https://doop.design/c/<id>")?;
    let signed_in: Vec<String> = crate::doop::sessions()
        .into_iter()
        .map(|s| s.host)
        .collect();
    if !trusted_origin(&origin, &signed_in) {
        return Err(format!(
            "{origin} is not a Doop instance this machine knows: sign in to it in the Doop tab first"
        ));
    }
    let key = doop_key()?;
    let mut canvas = call(&origin, &key, "get_canvas", json!({"canvas_id": id}))?;
    let frames = canvas["frames"].as_array().cloned().unwrap_or_default();
    let mut with_html = Vec::new();
    for f in frames {
        let fid = f["id"].as_str().unwrap_or_default().to_string();
        let full = call(
            &origin,
            &key,
            "get_frame",
            json!({"frame_id": fid, "expand_components": true}),
        )?;
        let mut f = f;
        f["html"] = full["html"].clone();
        with_html.push(f);
    }
    canvas["frames"] = Value::Array(with_html);
    let mut out = from_json(canvas, None, &id, url)?;
    out.base_url = Some(format!("{origin}/c/{id}"));
    Ok(out)
}

impl Frame {
    pub fn new(id: String, name: String, x: f32, y: f32, w: u32, h: u32, html: String) -> Frame {
        Frame {
            id,
            name,
            x,
            y,
            w,
            h,
            html: Arc::from(html),
            base_url: None,
            loaded: true,
            scene: false,
            locked: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doop_urls() {
        assert_eq!(
            parse_doop_url("https://doop.arakun.dev/c/Ab3dEf9hJk?frame=x"),
            Some(("https://doop.arakun.dev".into(), "Ab3dEf9hJk".into()))
        );
        assert_eq!(parse_doop_url("https://doop.arakun.dev/"), None);
    }

    #[test]
    fn the_agent_key_goes_only_to_known_doop_instances() {
        let signed_in = ["https://doop.acme.dev/".to_string()];
        assert!(trusted_origin("https://doop.design", &signed_in));
        assert!(trusted_origin("https://doop.arakun.dev", &signed_in));
        assert!(trusted_origin("https://doop.acme.dev", &signed_in));
        assert!(!trusted_origin("https://evil.example", &signed_in));
        assert!(!trusted_origin("http://doop.design", &signed_in));
        assert!(!trusted_origin(
            "https://doop.design.evil.example",
            &signed_in
        ));
    }

    #[test]
    fn doop_under_arakun_dev_and_arakun_ai_is_one_instance() {
        assert!(trusted_origin("https://doop.arakun.ai", &[]));
        assert!(trusted_origin("https://DOOP.arakun.dev:443", &[]));
        assert!(!trusted_origin("https://doop.arakun.dev.evil.com", &[]));
        assert!(!trusted_origin("https://evil@doop.arakun.dev", &[]));
        assert!(!trusted_origin("https://abcdefghij234567.arakun.ai", &[]));
        assert!(!trusted_origin("http://doop.arakun.ai", &[]));
    }

    #[test]
    fn a_doop_reply_cannot_name_local_files() {
        let v = json!({"name": "C", "frames": [
            {"id": "a", "html_path": "/etc/passwd", "html": "<p>a</p>"},
        ]});
        let d = from_json(v, None, "x", "x").unwrap();
        assert_eq!(&*d.pages[0].frames[0].html, "<p>a</p>");
        let v = json!({"name": "C", "frames": [{"id": "a", "html": "secret.html"}]});
        let d = from_json(v, None, "x", "x").unwrap();
        assert_eq!(&*d.pages[0].frames[0].html, "secret.html");
        let v = json!({"name": "C", "frames": [{"id": "a", "file": "/etc/passwd"}]});
        assert!(from_json(v, None, "x", "x").is_err());
    }

    #[test]
    fn a_list_of_frames_is_laid_out_in_a_grid() {
        let v = json!([
            {"id": "a", "html": "<p>a</p>", "w": 100, "h": 50},
            {"id": "b", "html": "<p>b</p>", "w": 200, "h": 80},
        ]);
        let d = from_json(v, Some(Path::new(".")), "x", "x").unwrap();
        let c = &d.pages[0];
        assert_eq!(
            (c.frames[1].x, c.frames[1].y, c.frames[1].w),
            (100. + GRID_GAP, 0., 200)
        );
    }

    #[test]
    fn doop_canvases_keep_their_layout_and_every_page() {
        let v = json!({"name": "C", "pages": [{"id": "p1", "name": "One"}, {"id": "p2", "name": "Two"}], "frames": [
            {"id": "a", "pageId": "p1", "x": 10, "y": 20, "width": 300, "height": 400, "html": "<p>a</p>"},
            {"id": "b", "pageId": "p2", "x": 0, "y": 0, "width": 300, "height": 400, "html": "<p>b</p>"},
            {"id": "c", "pageId": "p2", "x": 400, "y": 0, "width": 300, "height": 400, "html": "<p>c</p>"},
            {"id": "d", "pageId": "gone", "html": "<p>d</p>"},
        ]});
        let d = from_json(v, Some(Path::new(".")), "x", "x").unwrap();
        let pages: Vec<_> = d
            .pages
            .iter()
            .map(|p| (p.name.as_str(), p.frames.len()))
            .collect();
        assert_eq!(pages, [("One", 1), ("Two", 2), ("Other", 1)]);
        let a = &d.pages[0].frames[0];
        assert_eq!((a.x, a.y, a.w, a.h), (10., 20., 300, 400));
        assert_eq!(d.frame_count(), 4);
    }

    #[test]
    fn an_exported_folder_draws_its_images_from_its_own_folder() {
        let dir = std::env::temp_dir().join(format!("canvas-load-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("frames")).unwrap();
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        let red = image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]));
        red.save(dir.join("assets").join("x.png")).unwrap();
        let html = "<body style='margin:0'><img src='../assets/x.png' style='display:block;width:10px;height:10px'>";
        std::fs::write(dir.join("frames").join("a.html"), html).unwrap();
        let json = json!({"name": "E", "pages": [{"id": "p", "name": "P"}], "frames": [
            {"id": "a", "pageId": "p", "x": 0, "y": 0, "width": 10, "height": 10, "html_path": "frames/a.html"},
        ]});
        std::fs::write(dir.join("canvas.json"), json.to_string()).unwrap();
        let d = load(dir.to_str().unwrap()).unwrap();
        let f = &d.pages[0].frames[0];
        let base = f.base_url.clone().unwrap();
        assert!(
            base.starts_with("file:///") && base.ends_with("/frames/a.html"),
            "{base}"
        );
        assert!(!base.contains('\\'), "{base}");
        let opts = crate::canvas::raster::options(Some(&base), 1.);
        let page = lienzo::embed::render_html(&f.html, 10, 10, &opts);
        // 0xAARRGGBB: the image's red, not the white page
        assert_eq!(page.pixels[5 * 10 + 5], 0xFFFF0000, "{base}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
