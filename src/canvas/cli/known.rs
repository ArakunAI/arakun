//! Ids earlier runs learned, so a command skips the requests that only look them up.
//!
//! Every request costs about 150 ms, nearly all of it on the server, and a command
//! given a canvas id used to list every canvas first, and one given a frame used to read
//! it whole only to learn its canvas. Two things are kept: that a canvas id exists (ids
//! are the server's and unique), and which canvas the server's index last said a frame
//! is on. A name is still looked up every time, since names change hands.
//!
//! A frame id is unique within a canvas, not across them: an import keeps the ids it
//! brings, and `apply` may choose one. So an id learned on one canvas can later be on a
//! second one too, and then only the index knows, by refusing to choose. Hence:
//!
//! - Writes never use what is learned here: they ask the index (`lookup::For::Write`),
//!   so a change goes to the canvas it would have gone to without this file, or is
//!   refused as ambiguous.
//! - Reads go where the frame was learned, and fall back to the index when it is not
//!   there. A read of an id since copied to another canvas shows the learned canvas's
//!   frame, where the index would have refused; the next write on it is refused.
//! - Only the index and frames the server named for this run are learned, never an id a
//!   batch chose.
//!
//! The file sits beside the cached session (`session::Store`), private to the user,
//! tied to the server and the app's session it was learned with, and dropped with the
//! session. A run with a session of its own (`ARAKUN_CANVAS_SESSION_FILE`) neither reads
//! nor writes it.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::canvas::client::Client;
use crate::canvas::session::Store;

/// More than any one person keeps; past it the file starts over.
const MAX_ENTRIES: usize = 4096;

#[derive(Default)]
pub(super) struct Known {
    /// Where it is read from and written back to: none for a session of the caller's own,
    /// or a client a test made.
    store: Option<Store>,
    ids: Ids,
    /// This run's changes, applied again on save over what other runs wrote meanwhile.
    added: Ids,
    dropped: BTreeSet<String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Ids {
    /// Which server and session these were learned with, hashed.
    owner: String,
    canvases: BTreeSet<String>,
    /// Frame id to canvas id.
    frames: BTreeMap<String, String>,
}

impl Ids {
    /// The stored ids, when they were learned with `owner`.
    fn parse(text: Option<String>, owner: &str) -> Option<Ids> {
        serde_json::from_str::<Ids>(&text?)
            .ok()
            .filter(|ids| ids.owner == owner)
    }
}

impl Known {
    /// The user's, for runs signed in with the app's session.
    pub(super) fn load(client: &Client) -> Known {
        if !client.shared_session() {
            return Known::default();
        }
        let owner = owner(client.base(), client.session());
        let store = Store::user();
        let ids = Ids::parse(store.known(), &owner).unwrap_or(Ids {
            owner: owner.clone(),
            ..Ids::default()
        });
        Known {
            store: Some(store),
            ids,
            added: Ids {
                owner,
                ..Ids::default()
            },
            dropped: BTreeSet::new(),
        }
    }

    pub(super) fn has_canvas(&self, id: &str) -> bool {
        self.ids.canvases.contains(id)
    }

    pub(super) fn add_canvases<'a>(&mut self, ids: impl IntoIterator<Item = &'a str>) {
        for id in ids {
            if !self.ids.canvases.contains(id) {
                self.ids.canvases.insert(id.to_string());
                self.added.canvases.insert(id.to_string());
            }
        }
    }

    /// The canvas `frame` is on, when a run learned it.
    pub(super) fn canvas_of(&self, frame: &str) -> Option<&str> {
        self.ids.frames.get(frame).map(String::as_str)
    }

    /// Only what the index said, or a frame the server made and named for this run.
    pub(super) fn add_frame(&mut self, frame: &str, canvas: &str) {
        if self.canvas_of(frame) != Some(canvas) {
            self.ids
                .frames
                .insert(frame.to_string(), canvas.to_string());
            self.added
                .frames
                .insert(frame.to_string(), canvas.to_string());
            self.dropped.remove(frame);
        }
    }

    pub(super) fn drop_frame(&mut self, frame: &str) {
        self.ids.frames.remove(frame);
        self.added.frames.remove(frame);
        self.dropped.insert(frame.to_string());
    }

    fn changed(&self) -> bool {
        !self.added.canvases.is_empty() || !self.added.frames.is_empty() || !self.dropped.is_empty()
    }

    /// Writes what this run learned for the next one, over what is there now.
    pub(super) fn save(&mut self) {
        let Some(store) = &self.store else {
            return;
        };
        if !self.changed() {
            return;
        }
        store.update_known(|now| self.merged(now));
        self.added.canvases.clear();
        self.added.frames.clear();
        self.dropped.clear();
    }

    /// The stored text with this run's changes on top.
    fn merged(&self, now: Option<String>) -> String {
        let owner = &self.added.owner;
        let mut ids = Ids::parse(now, owner).unwrap_or(Ids {
            owner: owner.clone(),
            ..Ids::default()
        });
        ids.canvases.extend(self.added.canvases.iter().cloned());
        for (f, c) in &self.added.frames {
            ids.frames.insert(f.clone(), c.clone());
        }
        for f in &self.dropped {
            ids.frames.remove(f);
        }
        if ids.frames.len() + ids.canvases.len() > MAX_ENTRIES {
            ids.frames.clear();
            ids.canvases.clear();
        }
        serde_json::to_string(&ids).unwrap_or_default()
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
        assert!(k.changed());
    }

    #[test]
    fn saving_keeps_what_other_runs_wrote_and_what_this_one_dropped_stays_dropped() {
        let mut k = Known::default();
        k.added.owner = "me".into();
        k.ids.frames.insert("gone".into(), "c1".into());
        k.drop_frame("gone");
        k.add_frame("mine", "c1");
        k.add_canvases(["c1"]);
        // Another run wrote meanwhile: its frame stays, and the one this run dropped does
        // not come back.
        let now = r#"{"owner":"me","canvases":["c2"],"frames":{"gone":"c1","theirs":"c2"}}"#;
        let ids: Ids = serde_json::from_str(&k.merged(Some(now.into()))).unwrap();
        assert_eq!(ids.canvases, ["c1", "c2"].map(String::from).into());
        assert_eq!(
            ids.frames,
            [("mine", "c1"), ("theirs", "c2")]
                .map(|(f, c)| (f.to_string(), c.to_string()))
                .into()
        );
        // Another account's file is replaced, not merged.
        let ids: Ids = serde_json::from_str(&k.merged(Some(now.replace("me", "you")))).unwrap();
        assert_eq!(ids.owner, "me");
        assert!(!ids.frames.contains_key("theirs"));
    }

    #[test]
    fn a_session_of_the_callers_own_is_not_stored() {
        let k = Known::load(&Client::new("http://127.0.0.1:9", "own-session".into()));
        // No store to write to, so `save` has nowhere to put anything.
        assert!(k.store.is_none());
    }
}
