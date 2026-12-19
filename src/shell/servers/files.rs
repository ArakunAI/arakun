//! The files of a server's environments: the Explorer lists its folders, file
//! tabs show its files and `@` completes its paths, all read over there
//! (`server/files.rs`) and sent over the paired connection.
//!
//! Everything is named to the server relative to the environment's folder.
//! Here a file goes by the environment's path joined with that, as a local
//! one does, so the tree and the tabs need nothing of their own.

use super::*;
use crate::explorer::{self, FileKind};
use crate::model::Document;
use crate::t;

/// The messages a server older than file browsing refuses.
const FILE_KINDS: [&str; 3] = ["list_dir", "read_file", "list_files"];

/// The message a server older than sending images refuses; its text files
/// still open.
const IMAGE_KINDS: [&str; 1] = ["read_image"];

/// The message a server older than listing skills refuses; `/` then offers
/// what this computer mirrors there.
const SKILL_KINDS: [&str; 1] = ["list_skills"];

/// Said where the files would be when the server is too old to send them.
fn too_old() -> SharedString {
    t!("servers-files-too-old")
}

/// Said where the files would be while the server is away.
fn away(machine: &str) -> String {
    t!("servers-files-away", machine = machine).to_string()
}

/// `rel`, as the server names it, under `env_path`: one part at a time, so it
/// is the same path the Explorer built from the names it listed.
fn under(env_path: &Path, rel: &str) -> PathBuf {
    rel.split('/')
        .filter(|p| !p.is_empty())
        .fold(env_path.to_path_buf(), |path, part| path.join(part))
}

/// Whether a file of a server's environment opens as text: the server sends
/// text only, so a picture or a workbook does not, unless it is text too.
fn opens_as_text(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    explorer::file_kind(path) == FileKind::Text
        || matches!(ext.as_deref(), Some("svg" | "csv" | "tsv"))
}

/// What to ask a server for to show `path` in a tab: its image, its text, or
/// nothing, when this app cannot show what the server would send.
fn request_for(path: &Path) -> Option<&'static str> {
    if is_image(path) {
        Some("read_image")
    } else if opens_as_text(path) {
        Some("read_file")
    } else {
        None
    }
}

/// Whether a server sends `path` as an image this app shows.
fn is_image(path: &Path) -> bool {
    crate::agent::attach::mime_type(path).is_some()
}

/// Whether `path` is this app's copy of a server's image, as a session shows
/// it: it opens from here, as the server has no file by that path.
fn is_local_copy(path: &Path) -> bool {
    path.starts_with(super::images_dir())
}

/// Whether a file tab waits on the server's image of `path`.
fn waits_for_image(tab: &crate::model::Tab) -> bool {
    matches!(tab.doc, Some(Document::Loading))
        && matches!(&tab.kind, TabKind::File { path } if is_image(path))
}

impl Shell {
    /// Asks the server for folders `dirs` of its environment `env_path`. While
    /// it is away the Explorer says so, and it is asked again once it is back.
    pub(in crate::shell) fn server_list_dirs(&mut self, env_path: &Path, dirs: Vec<PathBuf>) {
        let Some(remote) = self.find_env(env_path).and_then(|e| e.remote.clone()) else {
            return;
        };
        let sent = match self.connected(&remote.server) {
            Some(client) => {
                for dir in &dirs {
                    if let Some(rel) = explorer::relative(env_path, dir) {
                        client.send(&json!({
                            "type": "list_dir", "place": remote.place, "dir": rel,
                        }));
                    }
                }
                true
            }
            None => false,
        };
        let Some(env) = self.find_env_mut(env_path) else {
            return;
        };
        let ex = &mut env.explorer;
        if sent {
            ex.loading.extend(dirs);
        } else {
            ex.loading.clear();
            ex.failed = Some(away(&remote.machine).into());
        }
    }

    /// Asks the server for the text or the image of file `path` of its
    /// environment `env_path`, for the tab that shows it. A copy of a
    /// session's image is already here, and shows at once.
    pub(in crate::shell) fn server_read_file(
        &mut self,
        env_path: &Path,
        path: &Path,
        cx: &mut Context<Self>,
    ) {
        let Some(remote) = self.find_env(env_path).and_then(|e| e.remote.clone()) else {
            return;
        };
        let doc = if is_local_copy(path) {
            Document::Image(path.to_path_buf())
        } else if let Some(ask) = request_for(path) {
            if let Some(client) = self.connected(&remote.server)
                && let Some(rel) = explorer::relative(env_path, path)
            {
                client.send(&json!({ "type": ask, "place": remote.place, "path": rel }));
                Document::Loading
            } else {
                Document::Failed(away(&remote.machine).into())
            }
        } else {
            Document::Failed(t!("servers-files-text-only"))
        };
        let kind = TabKind::File {
            path: path.to_path_buf(),
        };
        if let Some(tab) = self.doc_tab_mut(env_path, &kind) {
            tab.doc = Some(doc);
            cx.notify();
        }
    }

    /// Asks the server for the files `@` completes in its environment
    /// `env_path`. False when it cannot be asked now.
    pub(in crate::shell) fn server_list_files(&self, env_path: &Path) -> bool {
        let Some(remote) = self.find_env(env_path).and_then(|e| e.remote.as_ref()) else {
            return false;
        };
        let Some(client) = self.connected(&remote.server) else {
            return false;
        };
        client.send(&json!({ "type": "list_files", "place": remote.place }));
        true
    }

    /// Asks the server for the skills `/` completes in its environment
    /// `env_path`. False when it cannot be asked now.
    pub(in crate::shell) fn server_list_skills(&self, env_path: &Path) -> bool {
        let Some(remote) = self.find_env(env_path).and_then(|e| e.remote.as_ref()) else {
            return false;
        };
        let Some(client) = self.connected(&remote.server) else {
            return false;
        };
        client.send(&json!({ "type": "list_skills", "place": remote.place }));
        true
    }

    /// `server` can't list skills: `/` in its environments falls back.
    fn server_skills_failed(&mut self, server: &str, cx: &mut Context<Self>) {
        let envs: Vec<PathBuf> = self
            .projects
            .iter()
            .flat_map(|p| p.environments.iter())
            .filter(|e| e.remote.as_ref().is_some_and(|r| r.server == server))
            .map(|e| e.path.clone())
            .collect();
        self.composer.update(cx, |c, cx| {
            for env in &envs {
                c.skill_index_failed(env, cx);
            }
        });
    }

    /// A message about files, or false when `msg` is not one.
    pub(super) fn server_files_message(
        &mut self,
        server: &str,
        msg: &Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let kind = msg["type"].as_str().unwrap_or("");
        if kind == "error" && older_server_refused(&text(msg, "message"), &IMAGE_KINDS) {
            self.server_images_failed(server, cx);
            return true;
        }
        if kind == "error" && older_server_refused(&text(msg, "message"), &FILE_KINDS) {
            self.server_files_failed(server, &too_old(), cx);
            return true;
        }
        if kind == "error" && older_server_refused(&text(msg, "message"), &SKILL_KINDS) {
            self.server_skills_failed(server, cx);
            return true;
        }
        if kind == "skills" {
            let env_path = Remote::env_path(server, &text(msg, "place"));
            let skills = crate::phone::wire::read_commands(&msg["commands"]);
            self.composer
                .update(cx, |c, cx| c.set_skill_index(env_path, skills, false, cx));
            return true;
        }
        if !matches!(kind, "dir" | "file" | "image_file" | "files") {
            return false;
        }
        let env_path = Remote::env_path(server, &text(msg, "place"));
        match kind {
            "dir" => {
                let Some(env) = self.find_env_mut(&env_path) else {
                    return true;
                };
                let dir = under(&env_path, &text(msg, "dir"));
                let ex = &mut env.explorer;
                ex.loading.remove(&dir);
                let entries = msg["entries"].as_array().map(|entries| {
                    entries
                        .iter()
                        .filter_map(|e| {
                            let name = e["name"].as_str().filter(|n| !n.contains('/'))?;
                            Some(explorer::Entry {
                                name: name.to_string().into(),
                                path: dir.join(name),
                                is_dir: e["dir"] == true,
                                ignored: e["ignored"] == true,
                            })
                        })
                        .collect::<Vec<_>>()
                });
                match entries {
                    Some(entries) => {
                        if dir == ex.root {
                            ex.failed = None;
                        }
                        ex.children.insert(dir, entries);
                    }
                    // The folder is gone there: the tree loses it.
                    None if dir != ex.root => {
                        ex.expanded.remove(&dir);
                        ex.children.insert(dir, Vec::new());
                    }
                    None => ex.failed = Some(text(msg, "error").into()),
                }
                cx.notify();
            }
            "file" => {
                let path = under(&env_path, &text(msg, "path"));
                let kind = TabKind::File { path: path.clone() };
                if self.doc_tab_mut(&env_path, &kind).is_none() {
                    return true;
                }
                let Some(body) = msg["text"].as_str().map(str::to_string) else {
                    let why = text(msg, "error");
                    self.server_doc_done(&env_path, &kind, Document::Failed(why.into()), cx);
                    return true;
                };
                // Highlighting a large file takes a while: to the side.
                cx.spawn(async move |this, cx| {
                    let name = path.display().to_string();
                    let doc = cx
                        .background_spawn(crate::guard::task(async move {
                            super::super::documents::lines_document(
                                &name,
                                explorer::lines_of(&body),
                                false,
                            )
                        }))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.server_doc_done(&env_path, &kind, doc, cx)
                    });
                })
                .detach();
            }
            "image_file" => {
                let kind = TabKind::File {
                    path: under(&env_path, &text(msg, "path")),
                };
                if self.doc_tab_mut(&env_path, &kind).is_none() {
                    return true;
                }
                if msg["data"].is_null() {
                    let why = text(msg, "error");
                    self.server_doc_done(&env_path, &kind, Document::Failed(why.into()), cx);
                    return true;
                }
                // Written to disk to the side; the tab shows the copy.
                let msg = msg.clone();
                cx.spawn(async move |this, cx| {
                    let kept = cx
                        .background_spawn(async move { keep_image(&msg, &images_dir()) })
                        .await;
                    let doc = match kept {
                        Some(file) => Document::Image(file),
                        None => Document::Failed(t!("servers-files-image-unreadable")),
                    };
                    let _ = this.update(cx, |this, cx| {
                        this.server_doc_done(&env_path, &kind, doc, cx)
                    });
                })
                .detach();
            }
            _ => {
                let files: Vec<String> = msg["files"]
                    .as_array()
                    .map(|f| {
                        f.iter()
                            .filter_map(|f| f.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                self.composer
                    .update(cx, |c, cx| c.set_file_index(env_path, files, cx));
            }
        }
        true
    }

    /// The document of a server's file tab arrived, or could not.
    fn server_doc_done(
        &mut self,
        env_path: &Path,
        kind: &TabKind,
        doc: Document,
        cx: &mut Context<Self>,
    ) {
        if let Some(tab) = self.doc_tab_mut(env_path, kind) {
            tab.doc = Some(doc);
            if tab.markdown.is_some() {
                tab.markdown = super::super::documents::parse_markdown(tab);
            }
            cx.notify();
        }
    }

    /// A request about files the connection dropped before it went: what
    /// waited for it says why, and asks again once the server is back.
    pub(super) fn server_files_lost(&mut self, server: &str, msg: &Value, cx: &mut Context<Self>) {
        let env_path = Remote::env_path(server, &text(msg, "place"));
        let Some(machine) = self
            .find_env(&env_path)
            .and_then(|e| e.remote.as_ref())
            .map(|r| r.machine.to_string())
        else {
            return;
        };
        match msg["type"].as_str() {
            Some("list_dir") => {
                let dir = under(&env_path, &text(msg, "dir"));
                if let Some(env) = self.find_env_mut(&env_path) {
                    env.explorer.loading.remove(&dir);
                    if dir == env.explorer.root && !env.explorer.children.contains_key(&dir) {
                        env.explorer.failed = Some(away(&machine).into());
                    }
                }
            }
            Some("read_file" | "read_image") => {
                let kind = TabKind::File {
                    path: under(&env_path, &text(msg, "path")),
                };
                if let Some(tab) = self.doc_tab_mut(&env_path, &kind) {
                    tab.doc = Some(Document::Failed(away(&machine).into()));
                }
            }
            Some("list_skills") => self
                .composer
                .update(cx, |c, cx| c.skill_index_failed(&env_path, cx)),
            _ => self
                .composer
                .update(cx, |c, cx| c.file_index_failed(&env_path, cx)),
        }
        cx.notify();
    }

    /// `server` is too old to send images: the image tabs that wait on it say
    /// so. Its folders and text files still come.
    fn server_images_failed(&mut self, server: &str, cx: &mut Context<Self>) {
        let envs: Vec<PathBuf> = self
            .projects
            .iter()
            .flat_map(|p| p.environments.iter())
            .filter(|e| e.remote.as_ref().is_some_and(|r| r.server == server))
            .map(|e| e.path.clone())
            .collect();
        for tab in self.strip.tabs.iter_mut() {
            if waits_for_image(tab) && tab.env.as_ref().is_some_and(|e| envs.contains(e)) {
                tab.doc = Some(Document::Failed(t!("servers-files-images-too-old")));
            }
        }
        cx.notify();
    }

    /// Nothing about files comes from `server`: what waits for it says `why`.
    fn server_files_failed(&mut self, server: &str, why: &str, cx: &mut Context<Self>) {
        let envs: Vec<PathBuf> = self
            .projects
            .iter_mut()
            .flat_map(|p| p.environments.iter_mut())
            .filter(|e| e.remote.as_ref().is_some_and(|r| r.server == server))
            .map(|e| {
                if !e.explorer.loading.is_empty() {
                    e.explorer.loading.clear();
                    e.explorer.failed = Some(why.to_string().into());
                }
                e.path.clone()
            })
            .collect();
        self.composer.update(cx, |c, cx| {
            for env in &envs {
                c.file_index_failed(env, cx);
            }
        });
        for tab in self.strip.tabs.iter_mut() {
            let waiting = matches!(tab.doc, Some(Document::Loading))
                && matches!(tab.kind, TabKind::File { .. })
                && tab.env.as_ref().is_some_and(|e| envs.contains(e));
            if waiting {
                tab.doc = Some(Document::Failed(why.to_string().into()));
            }
        }
        cx.notify();
    }

    /// Server `server` is connected again: the trees and file tabs of its
    /// environments are read again, as what changed meanwhile was not heard.
    pub(super) fn server_files_back(&mut self, server: &str, cx: &mut Context<Self>) {
        let mut trees = Vec::new();
        let mut envs = Vec::new();
        for env in self.projects.iter().flat_map(|p| p.environments.iter()) {
            if env.remote.as_ref().is_none_or(|r| r.server != server) {
                continue;
            }
            let ex = &env.explorer;
            if ex.failed.is_some() || ex.children.contains_key(&ex.root) {
                trees.push((env.path.clone(), ex.loaded_dirs()));
            }
            envs.push(env.path.clone());
        }
        for (env_path, dirs) in trees {
            self.server_list_dirs(&env_path, dirs);
        }
        let files: Vec<(PathBuf, PathBuf)> = self
            .strip
            .tabs
            .iter()
            .filter_map(|t| match (&t.kind, &t.env) {
                (TabKind::File { path }, Some(env)) if envs.contains(env) => {
                    Some((env.clone(), path.clone()))
                }
                _ => None,
            })
            .collect();
        for (env_path, path) in files {
            self.server_read_file(&env_path, &path, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_server_names_is_the_path_the_tree_built() {
        let env = Remote::env_path("s1", "/srv/notes");
        assert_eq!(under(&env, ""), env);
        assert_eq!(under(&env, "src/main.rs"), env.join("src").join("main.rs"));
        let file = env.join("src").join("main.rs");
        let rel = explorer::relative(&env, &file).unwrap();
        assert_eq!(under(&env, &rel), file);
    }

    #[test]
    fn only_text_opens_from_a_server() {
        assert!(opens_as_text(Path::new("src/main.rs")));
        assert!(opens_as_text(Path::new("Makefile")));
        assert!(opens_as_text(Path::new("logo.svg")));
        assert!(opens_as_text(Path::new("data.csv")));
        assert!(!opens_as_text(Path::new("logo.png")));
        assert!(!opens_as_text(Path::new("book.xlsx")));
    }

    #[test]
    fn a_copy_of_a_server_image_opens_here() {
        let dir = super::super::images_dir();
        assert!(is_local_copy(&dir.join("0123").join("shot.png")));
        assert!(!is_local_copy(Path::new("/tmp/other.png")));
        assert!(!is_local_copy(Path::new("/srv/project/shot.png")));
    }

    #[test]
    fn a_server_file_is_asked_for_as_text_or_an_image() {
        for image in ["logo.PNG", "a.jpeg", "b.jpg", "c.gif", "d.webp"] {
            assert_eq!(request_for(Path::new(image)), Some("read_image"), "{image}");
        }
        for text in ["src/main.rs", "icon.svg", "data.csv", "Makefile"] {
            assert_eq!(request_for(Path::new(text)), Some("read_file"), "{text}");
        }
        for neither in ["doc.pdf", "pic.bmp", "book.xlsx"] {
            assert_eq!(request_for(Path::new(neither)), None, "{neither}");
        }
    }

    #[test]
    fn an_older_server_refusing_images_is_told_apart() {
        let old = "bad message: unknown variant `read_image`, expected one of `read_file`";
        assert!(older_server_refused(old, &IMAGE_KINDS));
        assert!(!older_server_refused(old, &FILE_KINDS));
        let files = "bad message: unknown variant `read_file`, expected one of `read_image`";
        assert!(!older_server_refused(files, &IMAGE_KINDS));
    }

    #[test]
    fn an_older_server_refusing_files_is_told_apart() {
        let old = "bad message: unknown variant `list_dir`, expected one of `open`, `close`";
        assert!(older_server_refused(old, &FILE_KINDS));
        let other = "bad message: unknown variant `term_open`, expected one of `list_dir`";
        assert!(!older_server_refused(other, &FILE_KINDS));
    }
}
