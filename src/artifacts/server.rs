//! The loopback servers the Artifacts tab shows pages from. An artifact is a
//! page with files beside it, so it is served over HTTP: from `file://` a page
//! cannot fetch its own data or load a module.
//!
//! Every `artifacts/` folder gets a port of its own, and so do the artifacts
//! that ship with Arakun: `http://127.0.0.1:<port>/<file>`. Each also has the
//! kit at `/_kit/kit.js`. A browser keeps
//! pages of different ports apart, so a page of one project cannot read the
//! artifacts, or the saved state, of another.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{kit, starters};

/// Pages of a few tabs, each with a handful of files.
const CONNECTIONS: crate::accept::Limits = crate::accept::Limits {
    total: 64,
    per_peer: 64,
};
/// A request that takes longer is not a browser's.
const READ_WAIT: Duration = Duration::from_secs(5);
const MAX_HEADER: usize = 16 * 1024;
/// More than a page's file should weigh; a larger one is not read into memory.
const MAX_FILE: u64 = 64 * 1024 * 1024;

/// What one port serves.
#[derive(Clone, PartialEq)]
enum Source {
    /// The files of an `artifacts/` folder.
    Folder(PathBuf),
    /// The artifacts that ship with Arakun.
    Starters,
}

/// The port of each source served so far. A source keeps its port while the
/// app runs: a few folders, one idle thread each.
static SERVED: Mutex<Vec<(Source, u16)>> = Mutex::new(Vec::new());

/// The port `source` is served at, listening from the first time it is asked.
fn port_of(source: Source) -> Result<u16, String> {
    let mut served = SERVED.lock().unwrap();
    if let Some((_, port)) = served.iter().find(|(s, _)| *s == source) {
        return Ok(*port);
    }
    let port = listen(source.clone()).map_err(|e| format!("could not serve artifacts: {e}"))?;
    served.push((source, port));
    Ok(port)
}

/// The address of `rel`, a file of the `artifacts/` folder `dir`.
pub fn url(dir: &Path, rel: &str) -> Result<String, String> {
    let dir = dir
        .canonicalize()
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    let port = port_of(Source::Folder(dir))?;
    let path: Vec<String> = rel.split('/').map(encode).collect();
    Ok(format!("http://127.0.0.1:{port}/{}", path.join("/")))
}

/// The address of a starter that ships with Arakun.
pub fn starter_url(file: &str) -> Result<String, String> {
    let port = port_of(Source::Starters)?;
    Ok(format!("http://127.0.0.1:{port}/{}", encode(file)))
}

fn listen(source: Source) -> std::io::Result<u16> {
    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
    let port = listener.local_addr()?.port();
    let source = Arc::new(source);
    std::thread::Builder::new()
        .name("arakun-artifacts".into())
        .spawn(move || {
            crate::accept::serve(
                listener.incoming(),
                CONNECTIONS,
                "arakun-artifacts-conn",
                || false,
                |stream| {
                    let source = source.clone();
                    move || answer(stream, port, &source)
                },
            );
        })?;
    Ok(port)
}

struct Reply {
    status: u16,
    content_type: &'static str,
    body: Vec<u8>,
}

impl Reply {
    fn text(status: u16, body: &str) -> Self {
        Reply {
            status,
            content_type: "text/plain; charset=utf-8",
            body: body.as_bytes().to_vec(),
        }
    }
}

fn answer(mut stream: TcpStream, port: u16, source: &Source) {
    let _ = stream.set_read_timeout(Some(READ_WAIT));
    let _ = stream.set_write_timeout(Some(READ_WAIT));
    let Some(head) = read_head(&stream) else {
        return;
    };
    let reply = match parse(&head) {
        Some(req) => respond_to(&req, port, source),
        None => Reply::text(400, "bad request"),
    };
    let head_only = head.starts_with("HEAD ");
    let _ = write_reply(&mut stream, &reply, head_only);
}

fn read_head(stream: &TcpStream) -> Option<String> {
    let mut reader = BufReader::new(stream.take(MAX_HEADER as u64));
    let mut head = String::new();
    loop {
        let before = head.len();
        if reader.read_line(&mut head).ok()? == 0 {
            return None;
        }
        if head.len() - before <= 2 {
            return Some(head);
        }
    }
}

struct Request<'a> {
    method: &'a str,
    path: &'a str,
    host: &'a str,
}

fn parse(head: &str) -> Option<Request<'_>> {
    let mut lines = head.lines();
    let mut first = lines.next()?.split(' ');
    let (method, target) = (first.next()?, first.next()?);
    let path = target.split(['?', '#']).next()?;
    let host = lines
        .filter_map(|l| l.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("host"))
        .map_or("", |(_, value)| value.trim());
    Some(Request { method, path, host })
}

fn respond_to(req: &Request, port: u16, source: &Source) -> Reply {
    // A page on another site that points a name of its own at 127.0.0.1 would
    // otherwise read the project's artifacts as that site.
    if req.host != format!("127.0.0.1:{port}") && req.host != format!("localhost:{port}") {
        return Reply::text(403, "forbidden");
    }
    if !matches!(req.method, "GET" | "HEAD") {
        return Reply::text(405, "method not allowed");
    }
    let Some(path) = decode(req.path) else {
        return Reply::text(400, "bad request");
    };
    // The kit is the same for every page, so every port has it.
    if path == kit::PATH {
        return Reply {
            status: 200,
            content_type: content_type(kit::PATH),
            body: kit::SOURCE.as_bytes().to_vec(),
        };
    }
    let file = path.strip_prefix('/').unwrap_or(&path);
    match source {
        Source::Folder(root) => file_reply(root, file),
        Source::Starters => match starters::find(file).filter(|s| s.file == file) {
            Some(s) => Reply {
                status: 200,
                content_type: content_type(file),
                body: s.source.as_bytes().to_vec(),
            },
            None => Reply::text(404, "not found"),
        },
    }
}

/// `file` of `root`, when `super::inside` lets it through.
fn file_reply(root: &Path, file: &str) -> Reply {
    let Some(path) = super::inside(root, file) else {
        return Reply::text(404, "not found");
    };
    match std::fs::metadata(&path) {
        Ok(m) if m.len() <= MAX_FILE => {}
        _ => return Reply::text(404, "not found"),
    }
    match std::fs::read(&path) {
        Ok(body) => Reply {
            status: 200,
            content_type: content_type(file),
            body,
        },
        Err(_) => Reply::text(404, "not found"),
    }
}

fn write_reply(stream: &mut TcpStream, reply: &Reply, head_only: bool) -> std::io::Result<()> {
    let reason = match reply.status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Error",
    };
    // No CORS header: only the page itself may read its files. `no-store`, so a
    // saved file shows on the next load.
    write!(
        stream,
        "HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n",
        reply.status,
        reply.content_type,
        reply.body.len()
    )?;
    if !head_only {
        stream.write_all(&reply.body)?;
    }
    stream.flush()
}

pub fn content_type(file: &str) -> &'static str {
    let ext = file.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "csv" => "text/csv; charset=utf-8",
        "txt" | "md" => "text/plain; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "wasm" => "application/wasm",
        "glb" => "model/gltf-binary",
        "gltf" => "model/gltf+json",
        _ => "application/octet-stream",
    }
}

/// Percent-encodes what a path segment may not hold as it is.
fn encode(name: &str) -> String {
    let mut out = String::new();
    for b in name.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A request path with its percent-escapes read; `None` when they are not
/// valid, or spell something that is not text.
fn decode(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = path.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let text = String::from_utf8(out).ok()?;
    (!text.contains('\0')).then_some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(path: &str, host: &str, source: &Source) -> Reply {
        let req = Request {
            method: "GET",
            path,
            host,
        };
        respond_to(&req, 4000, source)
    }

    fn folder() -> (crate::artifacts::Scratch, PathBuf) {
        let tmp = crate::artifacts::scratch();
        let root = tmp.path().join("artifacts");
        std::fs::create_dir_all(root.join("data")).unwrap();
        std::fs::write(root.join("a b.html"), "<title>A</title>").unwrap();
        std::fs::write(root.join("data/x.json"), "{}").unwrap();
        std::fs::write(root.join(".env"), "SECRET").unwrap();
        std::fs::write(tmp.path().join("outside.txt"), "outside").unwrap();
        let root = root.canonicalize().unwrap();
        (tmp, root)
    }

    #[test]
    fn serves_files_of_the_folder() {
        let (_tmp, root) = folder();
        let source = Source::Folder(root);
        let page = get("/a%20b.html", "127.0.0.1:4000", &source);
        assert_eq!(page.status, 200);
        assert_eq!(page.content_type, "text/html; charset=utf-8");
        assert_eq!(page.body, b"<title>A</title>");
        let data = get("/data/x.json", "localhost:4000", &source);
        assert_eq!((data.status, data.content_type), (200, "application/json"));
    }

    #[test]
    fn nothing_outside_the_folder() {
        let (_tmp, root) = folder();
        let source = Source::Folder(root);
        for path in [
            "/../outside.txt",
            "/%2e%2e/outside.txt",
            "/data/../../outside.txt",
            "//etc/passwd",
            "/.env",
            "/",
            "/data",
            "/missing.html",
            "/a%zzb.html",
        ] {
            assert_ne!(get(path, "127.0.0.1:4000", &source).status, 200, "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn no_link_out_of_the_folder() {
        let (tmp, root) = folder();
        std::os::unix::fs::symlink(tmp.path().join("outside.txt"), root.join("link.txt")).unwrap();
        let source = Source::Folder(root);
        assert_eq!(get("/link.txt", "127.0.0.1:4000", &source).status, 404);
    }

    #[test]
    fn only_its_own_host_and_reads() {
        let (_tmp, root) = folder();
        let source = Source::Folder(root);
        for host in ["evil.example:4000", "127.0.0.1:4001", "127.0.0.1", ""] {
            assert_eq!(get("/a%20b.html", host, &source).status, 403, "{host}");
        }
        let post = Request {
            method: "POST",
            path: "/a%20b.html",
            host: "127.0.0.1:4000",
        };
        assert_eq!(respond_to(&post, 4000, &source).status, 405);
    }

    #[test]
    fn starters_are_served_by_their_file_name() {
        let file = starters::ALL[0].file;
        let page = get(&format!("/{file}"), "127.0.0.1:4000", &Source::Starters);
        assert_eq!(page.status, 200);
        assert_eq!(page.body, starters::ALL[0].source.as_bytes());
        assert_eq!(
            get("/nope.html", "127.0.0.1:4000", &Source::Starters).status,
            404
        );
    }

    #[test]
    fn every_port_has_the_kit() {
        let (_tmp, root) = folder();
        for source in [Source::Folder(root), Source::Starters] {
            let reply = get("/_kit/kit.js", "127.0.0.1:4000", &source);
            assert_eq!(reply.status, 200);
            assert_eq!(reply.content_type, "text/javascript; charset=utf-8");
            assert_eq!(reply.body.len(), kit::SOURCE.len());
        }
    }

    #[test]
    fn parses_the_request_head() {
        let req = parse("GET /a.html?look=paper HTTP/1.1\r\nhOsT: 127.0.0.1:9\r\n\r\n").unwrap();
        assert_eq!(
            (req.method, req.path, req.host),
            ("GET", "/a.html", "127.0.0.1:9")
        );
        assert!(parse("\r\n").is_none());
    }

    fn fetch(address: &str) -> String {
        let rest = address.strip_prefix("http://").unwrap();
        let (host, path) = rest.split_once('/').unwrap();
        let mut stream = TcpStream::connect(host).unwrap();
        write!(stream, "GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        reply
    }

    #[test]
    fn serves_over_a_socket() {
        let (_tmp, root) = folder();
        let address = url(&root, "a b.html").unwrap();
        let reply = fetch(&address);
        assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"), "{reply}");
        assert!(reply.ends_with("<title>A</title>"), "{reply}");
        // The same folder keeps its port.
        assert_eq!(url(&root, "a b.html").unwrap(), address);
        assert!(url(&root, "data/x.json").unwrap().ends_with("/data/x.json"));
    }

    #[test]
    fn each_folder_has_an_origin_of_its_own() {
        let (_one, first) = folder();
        let (_two, second) = folder();
        std::fs::write(second.join("only-here.html"), "second").unwrap();
        let a = url(&first, "a b.html").unwrap();
        let b = url(&second, "only-here.html").unwrap();
        let origin = |u: &str| u.rsplit_once('/').unwrap().0.to_string();
        assert_ne!(origin(&a), origin(&b));
        assert_ne!(origin(&a), origin(&starter_url("hello.html").unwrap()));
        // The first folder's port does not serve the second folder's file.
        let stray = format!("{}/only-here.html", origin(&a));
        assert!(fetch(&stray).starts_with("HTTP/1.1 404 "), "{stray}");
        assert!(fetch(&b).ends_with("second"));
    }

    #[test]
    fn encode_and_decode_agree() {
        let name = "a b+ñ%.html";
        assert_eq!(decode(&encode(name)).as_deref(), Some(name));
    }
}
