//! The loopback server the Artifacts tab shows pages from. An artifact is a
//! page with files beside it, so it is served over HTTP: from `file://` a page
//! cannot fetch its own data or load a module.
//!
//! `http://127.0.0.1:<port>/p/<n>/<file>` is a file of the `n`th `artifacts/`
//! folder shown so far, and `/s/<file>` a starter that ships with Arakun.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use super::starters;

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

struct Server {
    port: u16,
    /// The `artifacts/` folders served, by their place in the URL.
    roots: Arc<Mutex<Vec<PathBuf>>>,
}

/// The one server of this app, started when the first page is asked for.
fn server() -> Result<&'static Server, String> {
    static SERVER: OnceLock<Result<Server, String>> = OnceLock::new();
    SERVER
        .get_or_init(|| Server::start().map_err(|e| format!("could not serve artifacts: {e}")))
        .as_ref()
        .map_err(Clone::clone)
}

/// The address of `rel`, a file of the `artifacts/` folder `dir`.
pub fn url(dir: &Path, rel: &str) -> Result<String, String> {
    let dir = dir
        .canonicalize()
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    let server = server()?;
    let mut roots = server.roots.lock().unwrap();
    let n = match roots.iter().position(|r| *r == dir) {
        Some(n) => n,
        None => {
            roots.push(dir);
            roots.len() - 1
        }
    };
    let path: Vec<String> = rel.split('/').map(encode).collect();
    Ok(format!(
        "http://127.0.0.1:{}/p/{n}/{}",
        server.port,
        path.join("/")
    ))
}

/// The address of a starter that ships with Arakun.
pub fn starter_url(file: &str) -> Result<String, String> {
    Ok(format!(
        "http://127.0.0.1:{}/s/{}",
        server()?.port,
        encode(file)
    ))
}

impl Server {
    fn start() -> std::io::Result<Server> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        let port = listener.local_addr()?.port();
        let roots: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
        let served = roots.clone();
        std::thread::Builder::new()
            .name("arakun-artifacts".into())
            .spawn(move || {
                crate::accept::serve(
                    listener.incoming(),
                    CONNECTIONS,
                    "arakun-artifacts-conn",
                    || false,
                    |stream| {
                        let roots = served.clone();
                        move || answer(stream, port, &roots)
                    },
                );
            })?;
        Ok(Server { port, roots })
    }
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

fn answer(mut stream: TcpStream, port: u16, roots: &Mutex<Vec<PathBuf>>) {
    let _ = stream.set_read_timeout(Some(READ_WAIT));
    let _ = stream.set_write_timeout(Some(READ_WAIT));
    let Some(head) = read_head(&stream) else {
        return;
    };
    let reply = match parse(&head) {
        Some(req) => respond_to(&req, port, &roots.lock().unwrap().clone()),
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

fn respond_to(req: &Request, port: u16, roots: &[PathBuf]) -> Reply {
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
    let mut parts = path.trim_start_matches('/').splitn(2, '/');
    match (parts.next(), parts.next()) {
        (Some("s"), Some(file)) => match starters::find(file) {
            Some(s) => Reply {
                status: 200,
                content_type: content_type(file),
                body: s.source.as_bytes().to_vec(),
            },
            None => Reply::text(404, "not found"),
        },
        (Some("p"), Some(rest)) => {
            let Some((n, file)) = rest.split_once('/') else {
                return Reply::text(404, "not found");
            };
            match n.parse::<usize>().ok().and_then(|n| roots.get(n)) {
                Some(root) => file_reply(root, file),
                None => Reply::text(404, "not found"),
            }
        }
        _ => Reply::text(404, "not found"),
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

    fn get(path: &str, host: &str, roots: &[PathBuf]) -> Reply {
        let req = Request {
            method: "GET",
            path,
            host,
        };
        respond_to(&req, 4000, roots)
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
        let roots = [root];
        let page = get("/p/0/a%20b.html", "127.0.0.1:4000", &roots);
        assert_eq!(page.status, 200);
        assert_eq!(page.content_type, "text/html; charset=utf-8");
        assert_eq!(page.body, b"<title>A</title>");
        let data = get("/p/0/data/x.json", "localhost:4000", &roots);
        assert_eq!((data.status, data.content_type), (200, "application/json"));
    }

    #[test]
    fn nothing_outside_the_folder() {
        let (_tmp, root) = folder();
        let roots = [root];
        for path in [
            "/p/0/../outside.txt",
            "/p/0/%2e%2e/outside.txt",
            "/p/0/data/../../outside.txt",
            "/p/0//etc/passwd",
            "/p/0/.env",
            "/p/0/",
            "/p/1/a%20b.html",
            "/p/x/a%20b.html",
            "/",
            "/p/0/a%zzb.html",
        ] {
            assert_ne!(get(path, "127.0.0.1:4000", &roots).status, 200, "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn no_link_out_of_the_folder() {
        let (tmp, root) = folder();
        std::os::unix::fs::symlink(tmp.path().join("outside.txt"), root.join("link.txt")).unwrap();
        let roots = [root];
        assert_eq!(get("/p/0/link.txt", "127.0.0.1:4000", &roots).status, 404);
    }

    #[test]
    fn only_its_own_host_and_reads() {
        let (_tmp, root) = folder();
        let roots = [root];
        for host in ["evil.example:4000", "127.0.0.1:4001", "127.0.0.1", ""] {
            assert_eq!(get("/p/0/a%20b.html", host, &roots).status, 403, "{host}");
        }
        let post = Request {
            method: "POST",
            path: "/p/0/a%20b.html",
            host: "127.0.0.1:4000",
        };
        assert_eq!(respond_to(&post, 4000, &roots).status, 405);
    }

    #[test]
    fn parses_the_request_head() {
        let req =
            parse("GET /p/0/a.html?look=paper HTTP/1.1\r\nhOsT: 127.0.0.1:9\r\n\r\n").unwrap();
        assert_eq!(
            (req.method, req.path, req.host),
            ("GET", "/p/0/a.html", "127.0.0.1:9")
        );
        assert!(parse("\r\n").is_none());
    }

    #[test]
    fn serves_over_a_socket() {
        let (_tmp, root) = folder();
        let address = url(&root, "a b.html").unwrap();
        let rest = address.strip_prefix("http://").unwrap();
        let (host, path) = rest.split_once('/').unwrap();
        let mut stream = TcpStream::connect(host).unwrap();
        write!(stream, "GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 200 OK\r\n"), "{reply}");
        assert!(reply.ends_with("<title>A</title>"), "{reply}");
        // The same folder keeps its place.
        assert_eq!(url(&root, "a b.html").unwrap(), address);
        assert!(url(&root, "data/x.json").unwrap().ends_with("/data/x.json"));
    }

    #[test]
    fn encode_and_decode_agree() {
        let name = "a b+ñ%.html";
        assert_eq!(decode(&encode(name)).as_deref(), Some(name));
    }
}
