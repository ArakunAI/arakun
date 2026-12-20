//! Ids earlier runs learned, so a command skips the requests that only look them up.
//!
//! Every request costs about 150 ms, nearly all of it on the server, and a command
//! given a canvas id used to list every canvas first, and one given a frame used to read
//! it whole only to learn its canvas. Two things here stay true once learned: that a
//! canvas id exists, and which canvas a frame the server's index found is on (frames
//! don't move between canvases). A name is still looked up every time, since names
//! change hands. A wrong entry costs no more than a "not found" from the server, and the
//! frame's entry goes with it.
//!
//! The file sits beside the cached session (`session::Store`), private to the user,
//! tied to the server and the session it was learned with, and dropped with the session.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::canvas::client::Client;
use crate::canvas::session::Store;

/// More than any one person keeps; past it the file starts over.
const MAX_ENTRIES: usize = 4096;

#[derive(Default)]
pub(super) struct Known {
    /// Read from and written back to the user's store; off for a client a test made.
    stored: bool,
    changed: bool,
    ids: Ids,
}

#[derive(Default, Serialize, Deserialize)]
struct Ids {
    /// Which server and session these were learned with, hashed.
    owner: String,
    canvases: BTreeSet<String>,
    /// Frame id to canvas id.
    frames: BTreeMap<String, String>,
}

impl Known {
    /// The user's, for runs signed in with the app's session.
    pub(super) fn load(client: &Client) -> Known {
        let owner = owner(client.base(), client.session());
        let ids = Store::user()
            .known()
            .and_then(|s| serde_json::from_str::<Ids>(&s).ok())
            .filter(|ids| ids.owner == owner)
            .unwrap_or(Ids {
                owner,
                ..Ids::default()
            });
        Known {
            stored: true,
            changed: false,
            ids,
        }
    }

    pub(super) fn has_canvas(&self, id: &str) -> bool {
        self.ids.canvases.contains(id)
    }

    pub(super) fn add_canvases<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) {
        for id in ids {
            if !self.ids.canvases.contains(id) {
                self.ids.canvases.insert(id.to_string());
                self.changed = true;
            }
        }
    }

    /// The canvas `frame` is on, when a run learned it.
    pub(super) fn canvas_of(&self, frame: &str) -> Option<&str> {
        self.ids.frames.get(frame).map(String::as_str)
    }

    /// Only from the server's index or a frame made here: a frame id is unique within a
    /// canvas, not across them, and the index refuses to choose for an id on two.
    pub(super) fn add_frame(&mut self, frame: &str, canvas: &str) {
        if self.canvas_of(frame) != Some(canvas) {
            self.ids
                .frames
                .insert(frame.to_string(), canvas.to_string());
            self.changed = true;
        }
    }

    pub(super) fn drop_frame(&mut self, frame: &str) {
        if self.ids.frames.remove(frame).is_some() {
            self.changed = true;
        }
    }

    /// Writes what this run learned for the next one.
    pub(super) fn save(&mut self) {
        if !self.stored || !self.changed {
            return;
        }
        if self.ids.frames.len() + self.ids.canvases.len() > MAX_ENTRIES {
            self.ids.frames.clear();
            self.ids.canvases.clear();
        }
        if let Ok(text) = serde_json::to_string(&self.ids) {
            Store::user().set_known(&text);
        }
        self.changed = false;
    }
}

/// A hash of the server and session, so a file learned on one account or server is not
/// used with another, and the session itself is never written here.
fn owner(base: &str, session: &str) -> String {
    let digest = Sha256::digest(format!("{base}\n{session}").as_bytes());
    digest[..16].iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owner_changes_with_the_server_or_the_session_and_hides_both() {
        let a = owner("https://canvas.arakun.dev", "sekrit-session");
        assert_eq!(a.len(), 32);
        assert!(!a.contains("sekrit"));
        assert_ne!(a, owner("https://canvas.arakun.ai", "sekrit-session"));
        assert_ne!(a, owner("https://canvas.arakun.dev", "other-session"));
    }

    #[test]
    fn remembers_canvases_and_frames_and_forgets_a_frame() {
        let mut k = Known::default();
        assert!(!k.has_canvas("c1"));
        k.add_canvases(["c1", "c2"]);
        assert!(k.has_canvas("c2"));
        k.add_frame("f1", "c1");
        assert_eq!(k.canvas_of("f1"), Some("c1"));
        k.drop_frame("f1");
        assert_eq!(k.canvas_of("f1"), None);
        assert!(k.changed);
    }

    #[test]
    fn a_client_made_in_a_test_never_touches_the_users_file() {
        let mut k = Known::default();
        k.add_canvases(["c1"]);
        k.save();
        // Not stored: still marked changed, nothing written.
        assert!(k.changed);
    }
}
