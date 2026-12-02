//! The artifacts of a server's environments. The Artifacts tab, its page
//! server and its exports read a folder on this computer, so the tab shows a
//! copy of the server's `artifacts/` folder, kept in the data folder. While
//! the tab is on screen it asks the server for the folder's files
//! (`list_artifacts`) every two seconds, fetches the ones that changed
//! (`read_artifact`) and removes the ones that are gone; the tab then
//! reloads the page as it does for a local one.
//!
//! A phone that opens one of those pages from a session gets it from the
//! server as one file (`artifact_page`): the copy is current only while the
//! tab is on screen.

use base64::Engine as _;
use sha2::Digest as _;

use super::*;
use crate::artifact::{self, DIR};
use crate::t;

/// Said in the tab when the server is too old to send its artifacts.
fn too_old() -> SharedString {
    t!("servers-artifacts-too-old")
}

/// The messages a server older than artifacts refuses.
const KINDS: [&str; 2] = ["list_artifacts", "read_artifact"];

/// Said to a phone when the server is too old to send a page as one file.
// l10n: to the phone, which shows it as is
const PAGE_TOO_OLD: &str = "this server cannot send artifact pages yet: update arakun-server on it";

/// A file of the folder by its size and time, as the server listed it.
type Stamp = (u64, u64);

/// A file asked for and not come by then is asked for again: the connection
/// may have dropped the answer.
const ASK_AGAIN: std::time::Duration = std::time::Duration::from_secs(30);

/// A phone waiting for a page: the environment it asked about, and the
/// number of its ask.
type PageAsk = (ClientId, PathBuf, Option<u64>);

/// The copies of servers' `artifacts/` folders, and the pages phones asked
/// servers for.
#[derive(Default)]
pub(super) struct Copies {
    /// By server and place.
    folders: HashMap<(String, String), Copy>,
    /// The phones waiting for a page, by server, place and page.
    pages: HashMap<(String, String, String), Vec<PageAsk>>,
}

#[derive(Default)]
struct Copy {
    /// The files written into the copy, as the server listed each.
    have: HashMap<String, Stamp>,
    /// The files asked for and not arrived, as listed when asked, and when.
    asked: HashMap<String, (Stamp, std::time::Instant)>,
}

/// Where the copy of `place`'s folder on `server` is kept: a folder of its
/// own, named by both, with the `artifacts/` folder in it.
fn copy_root(server: &str, place: &str) -> PathBuf {
    let digest = sha2::Sha256::digest(format!("{server}\0{place}").as_bytes());
    let name: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    crate::paths::store(crate::paths::SERVER_ARTIFACTS).join(name)
}

/// Whether `rel`, as a server names a file of the folder, stays in the copy:
/// plain names only, none hidden.
fn plain(rel: &str) -> bool {
    !rel.is_empty()
        && Path::new(rel).components().all(|c| match c {
            std::path::Component::Normal(n) => !n.to_string_lossy().starts_with('.'),
            _ => false,
        })
}

/// The file `rel` of the copy's folder `dir`.
fn in_copy(dir: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .fold(dir.to_path_buf(), |p, part| p.join(part))
}

impl Shell {
    /// The folder the Artifacts tab lists for environment `env_path`, and
    /// whether it is the copy of a server's.
    pub(in crate::shell) fn artifacts_root(&self, env_path: &Path) -> (PathBuf, bool) {
        match self.find_env(env_path).and_then(|e| e.remote.as_ref()) {
            Some(r) => (copy_root(&r.server, &r.place), true),
            None => (env_path.to_path_buf(), false),
        }
    }

    /// The file a chat of `env_path` named, where the Artifacts tab finds it:
    /// a server names its own path, which is in the copy here.
    pub(in crate::shell) fn artifact_in_tab(&self, env_path: &Path, file: &Path) -> PathBuf {
        let Some(r) = self.find_env(env_path).and_then(|e| e.remote.as_ref()) else {
            return file.to_path_buf();
        };
        match file.strip_prefix(&r.place) {
            Ok(rel) => copy_root(&r.server, &r.place).join(rel),
            Err(_) => file.to_path_buf(),
        }
    }

    /// Asks the server of the environment on screen for its folder's files,
    /// when that is where the Artifacts tab looks.
    pub(in crate::shell) fn server_artifacts_sync(&mut self, cx: &mut Context<Self>) {
        let Some(remote) = self.env().remote.clone() else {
            return;
        };
        let note = match self.connected(&remote.server) {
            Some(client) => {
                client.send(&json!({ "type": "list_artifacts", "place": remote.place }));
                return;
            }
            None => t!("servers-artifacts-away", machine = &*remote.machine).to_string(),
        };
        self.views
            .artifacts
            .update(cx, |v, cx| v.set_note(Some(note), cx));
    }

    /// Asks the server of environment `env_path` for its page `name` as
    /// one file, for phone `client`'s ask `id`. False when it is not a
    /// connected server's: then the copy here is all there is.
    pub(in crate::shell) fn servers_artifact_page(
        &mut self,
        env_path: &Path,
        name: &str,
        client: ClientId,
        id: Option<u64>,
    ) -> bool {
        let Some(remote) = self.find_env(env_path).and_then(|e| e.remote.clone()) else {
            return false;
        };
        let Some(conn) = self.connected(&remote.server) else {
            return false;
        };
        conn.send(&json!({ "type": "artifact_page", "place": remote.place, "name": name }));
        if let Some(link) = &mut self.servers {
            let key = (remote.server, remote.place, name.to_string());
            let waiting = link.artifacts.pages.entry(key).or_default();
            // Its last ask is the one it waits for.
            waiting.retain(|(c, p, _)| !(*c == client && p == env_path));
            waiting.push((client, env_path.to_path_buf(), id));
        }
        true
    }

    /// A message about artifacts from `server`, or false when `msg` is not one.
    pub(super) fn server_artifacts_message(
        &mut self,
        server: &str,
        msg: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let kind = msg["type"].as_str().unwrap_or("");
        if kind == "error" && older_server_refused(&text(msg, "message"), &["artifact_page"]) {
            self.server_artifact_pages_failed(server, PAGE_TOO_OLD);
            return true;
        }
        if kind == "error" && older_server_refused(&text(msg, "message"), &KINDS) {
            let place = self.env().remote.as_ref().filter(|r| r.server == server);
            if let Some(r) = place {
                let root = copy_root(&r.server, &r.place);
                self.note_on_copy(&root, Some(too_old().to_string()), cx);
            }
            return true;
        }
        match kind {
            "artifacts" => self.server_artifacts_listed(server, msg, cx),
            "artifact_file" => self.server_artifact_arrived(server, msg, cx),
            "artifact_page" => self.server_artifact_page_arrived(server, msg),
            _ => return false,
        }
        true
    }

    /// A page phones asked `server` for came: it goes to each, named by the
    /// environment it asked about.
    fn server_artifact_page_arrived(&mut self, server: &str, msg: &Value) {
        let key = (server.to_string(), text(msg, "place"), text(msg, "name"));
        let Some(link) = &mut self.servers else {
            return;
        };
        let waiting = link.artifacts.pages.remove(&key).unwrap_or_default();
        for (client, env_path, id) in waiting {
            let mut reply = msg.clone();
            reply["place"] = json!(env_path);
            reply["id"] = json!(id);
            self.phone_send(client, reply.to_string());
        }
    }

    /// The pages phones asked `server` for are not coming: each phone is
    /// told `why`.
    pub(super) fn server_artifact_pages_failed(&mut self, server: &str, why: &str) {
        let Some(link) = &mut self.servers else {
            return;
        };
        let mut failed = Vec::new();
        link.artifacts.pages.retain(|(s, _, name), waiting| {
            if s != server {
                return true;
            }
            failed.extend(waiting.drain(..).map(|(c, p, id)| (c, p, id, name.clone())));
            false
        });
        for (client, env_path, id, name) in failed {
            let msg = json!({
                "type": "artifact_page", "place": env_path, "name": name, "id": id, "error": why,
            });
            self.phone_send(client, msg.to_string());
        }
    }

    /// Tells the Artifacts tab `note` when it shows the copy at `root`.
    fn note_on_copy(&mut self, root: &Path, note: Option<String>, cx: &mut Context<Self>) {
        self.views.artifacts.update(cx, |v, cx| {
            if v.server_copy() == Some(root) {
                v.set_note(note, cx);
            }
        });
    }

    /// The server listed its folder: what is gone goes from the copy, and
    /// what is new or changed is asked for.
    fn server_artifacts_listed(&mut self, server: &str, msg: &Value, cx: &mut Context<Self>) {
        let place = text(msg, "place");
        let root = copy_root(server, &place);
        if let Some(e) = msg["error"].as_str() {
            self.note_on_copy(&root, Some(e.to_string()), cx);
            return;
        }
        let listed: HashMap<String, Stamp> = msg["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| {
                let path = f["path"].as_str().filter(|p| plain(p))?;
                let stamp = (f["size"].as_u64()?, f["modified"].as_u64().unwrap_or(0));
                Some((path.to_string(), stamp))
            })
            .collect();
        let dir = root.join(DIR);
        // Also what an earlier run of the app copied.
        for gone in artifact::files(&root)
            .into_iter()
            .filter(|f| !listed.contains_key(&f.path))
        {
            let _ = std::fs::remove_file(in_copy(&dir, &gone.path));
        }
        let Some(link) = &mut self.servers else {
            return;
        };
        let copy = link
            .artifacts
            .folders
            .entry((server.to_string(), place.clone()))
            .or_default();
        copy.have.retain(|p, _| listed.contains_key(p));
        let mut too_large = Vec::new();
        let mut ask = Vec::new();
        for (path, stamp) in &listed {
            if stamp.0 > artifact::MAX_SENT {
                too_large.push(path.clone());
                continue;
            }
            let file = in_copy(&dir, path);
            let current = copy.have.get(path) == Some(stamp) && file.is_file();
            let waiting = copy
                .asked
                .get(path)
                .is_some_and(|(s, at)| s == stamp && at.elapsed() < ASK_AGAIN);
            if current || waiting {
                continue;
            }
            copy.asked
                .insert(path.clone(), (*stamp, std::time::Instant::now()));
            ask.push(path.clone());
        }
        if let Some(client) = self.connected(server) {
            for path in ask {
                client.send(&json!({ "type": "read_artifact", "place": place, "path": path }));
            }
        }
        too_large.sort();
        let note = (!too_large.is_empty()).then(|| {
            t!(
                "servers-artifacts-too-large",
                size = artifact::MAX_SENT / (1024 * 1024),
                files = too_large.join(", ")
            )
            .to_string()
        });
        self.note_on_copy(&root, note, cx);
    }

    /// A file of a server's folder came: it is written into the copy, where
    /// the Artifacts tab sees it change.
    fn server_artifact_arrived(&mut self, server: &str, msg: &Value, cx: &mut Context<Self>) {
        let (place, path) = (text(msg, "place"), text(msg, "path"));
        let Some(link) = &mut self.servers else {
            return;
        };
        let Some(copy) = link
            .artifacts
            .folders
            .get_mut(&(server.to_string(), place.clone()))
        else {
            return;
        };
        let Some((stamp, _)) = copy.asked.remove(&path) else {
            return;
        };
        // Kept as it was listed also when it failed: it is asked for again
        // once it changes, not every two seconds.
        copy.have.insert(path.clone(), stamp);
        // One it could not send (too large by now, a link out of the folder)
        // is missing from the page, as a missing file is.
        let Some(data) = msg["data"].as_str().filter(|_| plain(&path)) else {
            return;
        };
        let file = in_copy(&copy_root(server, &place).join(DIR), &path);
        let data = data.to_string();
        cx.background_executor()
            .spawn(async move {
                // Not written, the page misses it until the file changes again.
                if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(data) {
                    if let Some(parent) = file.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = crate::durable::write(&file, &bytes);
                }
            })
            .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_names_reach_the_copy() {
        assert!(plain("flow.html"));
        assert!(plain("data/x.json"));
        for rel in ["", "../x", "/etc/passwd", ".env", "data/.git/config"] {
            assert!(!plain(rel), "{rel}");
        }
    }

    #[test]
    fn each_folder_of_each_server_has_a_copy_of_its_own() {
        let a = copy_root("s1", "/srv/notes");
        assert_eq!(a, copy_root("s1", "/srv/notes"));
        assert_ne!(a, copy_root("s2", "/srv/notes"));
        assert_ne!(a, copy_root("s1", "/srv/notes2"));
        assert_eq!(
            in_copy(Path::new("/c/artifacts"), "data/x.json"),
            Path::new("/c/artifacts/data/x.json")
        );
    }
}
