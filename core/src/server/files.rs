//! The files of the server's folders, for a paired app to browse: a folder's
//! listing (`list_dir`), a file's text (`read_file`), an image's bytes
//! (`read_image`), every file name for
//! `@` mentions (`list_files`), the skills `/` completes (`list_skills`), and the files of the `artifacts/` folder for
//! the Artifacts tab (`list_artifacts`, `read_artifact`). A device names what it wants relative to one
//! of the server's folders, and nothing outside that folder is read.
//!
//! Each answer is built off the main thread: a large repository or a slow
//! disk holds up nothing else.

use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::{artifact, explorer};

/// `dir` of `place`, as the Explorer lists it: `dir` with its `entries`, or
/// with an `error`.
pub fn list_dir(place: &Path, dir: &str) -> Value {
    let listed = explorer::inside(place, dir)
        .ok_or_else(|| "that folder is not inside the environment".to_string())
        .and_then(|path| {
            if path.is_dir() {
                Ok(explorer::list_dir(&path))
            } else {
                Err(format!("{} is not a folder", path.display()))
            }
        });
    let mut msg = json!({ "type": "dir", "place": place, "dir": dir });
    match listed {
        Ok(entries) => {
            msg["entries"] = entries
                .iter()
                .map(|e| json!({ "name": e.name.as_ref(), "dir": e.is_dir, "ignored": e.ignored }))
                .collect();
        }
        Err(e) => msg["error"] = json!(e),
    }
    msg
}

/// The text of `path` in `place`: `text`, or an `error` (too large, binary,
/// not there).
pub fn read_file(place: &Path, path: &str) -> Value {
    let read = explorer::inside(place, path)
        .ok_or_else(|| "that file is not inside the environment".to_string())
        .and_then(|file| explorer::read_text(&file));
    let mut msg = json!({ "type": "file", "place": place, "path": path });
    match read {
        Ok(text) => msg["text"] = json!(text),
        Err(e) => msg["error"] = json!(e),
    }
    msg
}

/// The image `path` in `place` for an image tab: its `mime` and base64
/// `data`, or an `error` (not an image, too large, not there). A large one
/// goes as a smaller copy, as a session's images do.
pub fn read_image(place: &Path, path: &str) -> Value {
    let read = explorer::inside(place, path)
        .ok_or_else(|| "that file is not inside the environment".to_string())
        .and_then(|file| crate::agent::attach::image_bytes(&file));
    let mut msg = json!({ "type": "image_file", "place": place, "path": path });
    match read {
        Ok((mime, bytes)) => {
            msg["mime"] = json!(mime);
            msg["data"] = json!(STANDARD.encode(bytes));
        }
        Err(e) => msg["error"] = json!(e),
    }
    msg
}

/// The files of `place` that `@` completes, as git lists them: tracked and
/// untracked, not ignored. None outside a repository.
pub fn list_files(place: &Path) -> Value {
    let files = crate::git::ls_files(place).unwrap_or_default();
    json!({ "type": "files", "place": place, "files": files })
}

/// The skills Claude Code offers in `place` (its own, and the personal
/// ones and plugins in the agents' `home`), as `/` completes them before a
/// session there runs.
pub fn list_skills(home: &Path, place: &Path) -> Value {
    let skills = crate::agent::claude_ext::skill_choices_in(home, place);
    json!({ "type": "skills", "place": place, "commands": crate::phone::wire::command_list(&skills) })
}

/// The files of `place`'s `artifacts/` folder, each with its `size` and
/// `modified` time, so the app fetches only what changed.
pub fn list_artifacts(place: &Path) -> Value {
    let files: Vec<Value> = artifact::files(place)
        .into_iter()
        .map(|f| json!({ "path": f.path, "size": f.size, "modified": f.modified }))
        .collect();
    json!({ "type": "artifacts", "place": place, "files": files })
}

/// The bytes of `path` of `place`'s `artifacts/` folder, as base64 `data`,
/// or an `error`. Any kind of file: a page loads scripts and pictures.
pub fn read_artifact(place: &Path, path: &str) -> Value {
    let mut msg = json!({ "type": "artifact_file", "place": place, "path": path });
    match artifact::read(place, path) {
        Ok(bytes) => msg["data"] = json!(STANDARD.encode(bytes)),
        Err(e) => msg["error"] = json!(e),
    }
    msg
}

/// The page `name` of `place`'s `artifacts/` folder as one file, as `html`
/// with its `title`, or an `error`, for the ask `id`.
pub fn artifact_page(place: &Path, name: &str, id: Option<u64>) -> Value {
    let mut msg = json!({ "type": "artifact_page", "place": place, "name": name, "id": id });
    match artifact::page(place, name) {
        Ok(html) => {
            let (title, _) = artifact::meta(&html);
            msg["title"] = json!(title.unwrap_or_else(|| name.trim_end_matches(".html").into()));
            msg["html"] = json!(html);
        }
        Err(e) => msg["error"] = json!(e),
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> std::path::PathBuf {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "arakun-server-files-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
        std::fs::write(dir.join("README.md"), "# Notes\n").unwrap();
        std::fs::write(dir.join("blob.bin"), [0u8, 1, 2]).unwrap();
        dir
    }

    #[test]
    fn a_folder_is_listed_folders_first() {
        let place = folder();
        let msg = list_dir(&place, "");
        assert_eq!(msg["type"], "dir");
        assert_eq!(msg["dir"], "");
        let names: Vec<&str> = msg["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["src", "blob.bin", "README.md"]);
        assert_eq!(msg["entries"][0]["dir"], true);
        let inner = list_dir(&place, "src");
        assert_eq!(inner["entries"][0]["name"], "main.rs");
        assert!(list_dir(&place, "nope")["error"].is_string());
        let _ = std::fs::remove_dir_all(place);
    }

    #[test]
    fn a_file_is_sent_as_text_unless_it_cannot_be() {
        let place = folder();
        assert_eq!(read_file(&place, "src/main.rs")["text"], "fn main() {}\n");
        assert_eq!(read_file(&place, "blob.bin")["error"], "Binary file");
        assert!(read_file(&place, "gone.txt")["error"].is_string());
        let _ = std::fs::remove_dir_all(place);
    }

    #[test]
    fn the_skills_of_a_place_come_before_the_agents_own() {
        let place = folder();
        let home = folder();
        let skill = |root: &Path, name: &str| {
            let dir = root.join(".claude/skills").join(name);
            std::fs::create_dir_all(&dir).unwrap();
            let text = format!("---\nname: {name}\ndescription: About {name}\n---\n");
            std::fs::write(dir.join("SKILL.md"), text).unwrap();
        };
        // The agents' home, as a cloud machine's: not the server user's.
        skill(&home, "mine");
        skill(&place, "ship");
        let msg = list_skills(&home, &place);
        assert_eq!(msg["type"], "skills");
        assert_eq!(msg["place"], place.to_string_lossy().as_ref());
        let commands = crate::phone::wire::read_commands(&msg["commands"]);
        let names: Vec<_> = commands.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["ship", "mine"]);
        assert_eq!(commands[0].description.as_deref(), Some("About ship"));
        let _ = std::fs::remove_dir_all(place);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn artifacts_are_listed_and_sent_as_bytes() {
        let place = folder();
        std::fs::create_dir_all(place.join("artifacts")).unwrap();
        std::fs::write(place.join("artifacts/a.html"), "<p>").unwrap();
        std::fs::write(place.join("artifacts/logo.png"), [0u8, 159, 146]).unwrap();
        let listed = list_artifacts(&place);
        assert_eq!(listed["type"], "artifacts");
        assert_eq!(listed["files"][0]["path"], "a.html");
        assert_eq!(listed["files"][0]["size"], 3);
        let sent = read_artifact(&place, "logo.png");
        assert_eq!(sent["type"], "artifact_file");
        let bytes = STANDARD.decode(sent["data"].as_str().unwrap()).unwrap();
        assert_eq!(bytes, [0u8, 159, 146]);
        // Only the folder's files: not the rest of the place.
        assert!(read_artifact(&place, "../README.md")["error"].is_string());
        assert!(read_artifact(&place, "../README.md")["data"].is_null());
        let _ = std::fs::remove_dir_all(place);
    }

    #[test]
    fn an_image_is_sent_as_bytes_with_its_type() {
        let place = folder();
        std::fs::create_dir_all(place.join("shots")).unwrap();
        std::fs::write(place.join("shots/logo.png"), [0x89u8, b'P', b'N', b'G']).unwrap();
        let sent = read_image(&place, "shots/logo.png");
        assert_eq!(sent["type"], "image_file");
        assert_eq!(sent["path"], "shots/logo.png");
        assert_eq!(sent["mime"], "image/png");
        let bytes = STANDARD.decode(sent["data"].as_str().unwrap()).unwrap();
        assert_eq!(bytes, [0x89u8, b'P', b'N', b'G']);
        for not_sent in ["src/main.rs", "gone.png", "../outside.png", "/etc/hostname"] {
            let msg = read_image(&place, not_sent);
            assert!(msg["error"].is_string(), "{not_sent}");
            assert!(msg.get("data").is_none(), "{not_sent}");
        }
        let _ = std::fs::remove_dir_all(place);
    }

    #[test]
    fn nothing_outside_the_folder_is_read() {
        let place = folder();
        let outside = read_file(&place, "../outside.txt");
        assert_eq!(outside["error"], "that file is not inside the environment");
        assert!(outside.get("text").is_none());
        assert!(read_file(&place, "/etc/hostname")["error"].is_string());
        assert!(list_dir(&place, "..")["entries"].is_null());
        let _ = std::fs::remove_dir_all(place);
    }
}
