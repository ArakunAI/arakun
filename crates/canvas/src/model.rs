//! The Canvas tab's copy of a canvas on the backend, and how it stays in step.
//!
//! The server numbers every op (its seq) and sends each applied batch to every client,
//! the sender too. The tab keeps the canvas as the server last said it was (`confirmed`)
//! plus its own batches the server hasn't numbered yet (`pending`); what it shows is
//! both (`Sync::view`). A batch of its own comes back numbered and leaves `pending` as it
//! lands in `confirmed`; a refused one just leaves. This is the client half of
//! `cloud/src/model.ts`, for the ops that change what the stage draws.
//!
//! Frames' sources load lazily: a frame whose source isn't here yet has `source: None`
//! and the tab fetches it when it comes into view. A change this copy can't follow (a
//! `patch_html` on a source it never loaded, an instance inserted from a component it
//! doesn't keep) drops the source, and the frame is fetched again.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::client;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    pub find: String,
    pub replace: String,
}

/// An op as `cloud/src/ops.ts` defines it. Ops the stage doesn't care about (components,
/// tokens, guidelines, decisions) read as `Other`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    CreateFrame {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page: Option<String>,
        name: String,
        #[serde(default)]
        x: f64,
        #[serde(default)]
        y: f64,
        w: f64,
        h: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        z: Option<i64>,
        #[serde(default)]
        html: String,
    },
    SetHtml {
        frame: String,
        html: String,
    },
    PatchHtml {
        frame: String,
        edits: Vec<Edit>,
    },
    Move {
        frame: String,
        x: f64,
        y: f64,
    },
    Resize {
        frame: String,
        w: f64,
        h: f64,
    },
    SetPage {
        frame: String,
        page: String,
    },
    SetZ {
        frame: String,
        z: i64,
    },
    SetName {
        frame: String,
        name: String,
    },
    Lock {
        frame: String,
        locked: bool,
    },
    Delete {
        frame: String,
    },
    CreatePage {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
    },
    RenamePage {
        page: String,
        name: String,
    },
    ReorderPages {
        order: Vec<String>,
    },
    DeletePage {
        page: String,
    },
    CreateSceneFrame {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        page: Option<String>,
        name: String,
        #[serde(default)]
        x: f64,
        #[serde(default)]
        y: f64,
        w: f64,
        h: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        z: Option<i64>,
        #[serde(default)]
        scene: String,
    },
    SetScene {
        frame: String,
        scene: String,
    },
    /// Read only: the component's markup goes into the frame on the server, so the frame
    /// is fetched again.
    InsertInstance {
        frame: String,
    },
    #[serde(other)]
    Other,
}

impl Op {
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// The frame it changes, if it changes one.
    pub fn frame(&self) -> Option<&str> {
        match self {
            Op::CreateFrame { id, .. } | Op::CreateSceneFrame { id, .. } => id.as_deref(),
            Op::SetHtml { frame, .. }
            | Op::PatchHtml { frame, .. }
            | Op::Move { frame, .. }
            | Op::Resize { frame, .. }
            | Op::SetPage { frame, .. }
            | Op::SetZ { frame, .. }
            | Op::SetName { frame, .. }
            | Op::Lock { frame, .. }
            | Op::Delete { frame }
            | Op::SetScene { frame, .. }
            | Op::InsertInstance { frame } => Some(frame),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Html,
    Scene,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FrameState {
    pub id: String,
    pub page: String,
    pub name: String,
    pub kind: Kind,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub z: i64,
    pub locked: bool,
    /// The seq of the last change to its source, and who made it.
    pub rev: u64,
    pub rev_client: Option<String>,
    /// HTML (or Rhai for a scene); None until it is fetched.
    pub source: Option<Arc<str>>,
    /// Its size on the server, to batch fetches by bytes.
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PageState {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub seq: u64,
    /// In their order.
    pub pages: Vec<PageState>,
    pub frames: HashMap<String, FrameState>,
}

/// Who an op came from and the seq it has (or would have).
#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    pub seq: u64,
    pub client: Option<&'a str>,
    /// An edit made here: an op that doesn't apply is an error. Off for ops the server
    /// already applied, where a mismatch means this copy is behind and refetches.
    pub strict: bool,
}

impl Model {
    pub fn from_state(state: &client::CanvasState) -> Model {
        Model {
            id: state.id.clone(),
            name: state.name.clone(),
            seq: state.seq,
            pages: state
                .pages
                .iter()
                .map(|p| PageState {
                    id: p.id.clone(),
                    name: p.name.clone(),
                })
                .collect(),
            frames: state
                .frames
                .iter()
                .map(|f| {
                    (
                        f.id.clone(),
                        FrameState {
                            id: f.id.clone(),
                            page: f.page.clone(),
                            name: f.name.clone(),
                            kind: if f.kind == "scene" {
                                Kind::Scene
                            } else {
                                Kind::Html
                            },
                            x: f.x,
                            y: f.y,
                            w: f.w,
                            h: f.h,
                            z: f.z,
                            locked: f.locked,
                            rev: f.rev,
                            rev_client: None,
                            source: None,
                            bytes: f.bytes,
                        },
                    )
                })
                .collect(),
        }
    }

    /// A page's frames bottom to top.
    pub fn page_frames(&self, page: &str) -> Vec<&FrameState> {
        let mut v: Vec<&FrameState> = self.frames.values().filter(|f| f.page == page).collect();
        v.sort_by(|a, b| a.z.cmp(&b.z).then_with(|| a.id.cmp(&b.id)));
        v
    }

    pub fn max_z(&self, page: &str) -> i64 {
        self.frames
            .values()
            .filter(|f| f.page == page)
            .map(|f| f.z)
            .max()
            .unwrap_or(-1)
    }

    pub fn min_z(&self, page: &str) -> i64 {
        self.frames
            .values()
            .filter(|f| f.page == page)
            .map(|f| f.z)
            .min()
            .unwrap_or(0)
    }

    fn page_index(&self, id: &str) -> Option<usize> {
        self.pages.iter().position(|p| p.id == id)
    }

    /// A fetched source. Kept unless the frame changed after the server read it.
    pub fn set_source(&mut self, id: &str, rev: u64, source: Arc<str>) -> bool {
        match self.frames.get_mut(id) {
            Some(f) if rev >= f.rev => {
                f.rev = rev;
                f.bytes = source.len() as u64;
                f.source = Some(source);
                true
            }
            _ => false,
        }
    }

    fn frame_mut(&mut self, id: &str) -> Result<&mut FrameState, String> {
        self.frames
            .get_mut(id)
            .ok_or_else(|| format!("frame {id} not found"))
    }

    pub fn apply(&mut self, op: &Op, ctx: Ctx) -> Result<(), String> {
        let client = ctx.client.map(str::to_string);
        match op {
            Op::CreateFrame {
                id,
                page,
                name,
                x,
                y,
                w,
                h,
                z,
                html: source,
            }
            | Op::CreateSceneFrame {
                id,
                page,
                name,
                x,
                y,
                w,
                h,
                z,
                scene: source,
            } => {
                let id = id.clone().ok_or("create_frame without an id")?;
                if self.frames.contains_key(&id) {
                    return Err(format!("frame {id} already exists"));
                }
                let page = match page {
                    Some(p) if self.page_index(p).is_some() => p.clone(),
                    Some(p) => return Err(format!("page {p} not found")),
                    None => self
                        .pages
                        .first()
                        .map(|p| p.id.clone())
                        .ok_or("the canvas has no pages")?,
                };
                let z = z.unwrap_or_else(|| self.max_z(&page) + 1);
                let kind = if matches!(op, Op::CreateFrame { .. }) {
                    Kind::Html
                } else {
                    Kind::Scene
                };
                self.frames.insert(
                    id.clone(),
                    FrameState {
                        id,
                        page,
                        name: name.clone(),
                        kind,
                        x: *x,
                        y: *y,
                        w: *w,
                        h: *h,
                        z,
                        locked: false,
                        rev: ctx.seq,
                        rev_client: client,
                        bytes: source.len() as u64,
                        source: Some(Arc::from(source.as_str())),
                    },
                );
            }
            Op::SetHtml { frame, html: s } | Op::SetScene { frame, scene: s } => {
                let want = if matches!(op, Op::SetHtml { .. }) {
                    Kind::Html
                } else {
                    Kind::Scene
                };
                let f = self.frame_mut(frame)?;
                if f.kind != want {
                    return Err(format!("frame {frame} is the wrong kind"));
                }
                // a source fetched after this op already has it (edits made here always
                // apply: pending ones share a seq)
                if ctx.strict || ctx.seq > f.rev {
                    f.source = Some(Arc::from(s.as_str()));
                    f.bytes = s.len() as u64;
                    f.rev = ctx.seq;
                    f.rev_client = client;
                }
            }
            Op::PatchHtml { frame, edits } => {
                let strict = ctx.strict;
                let f = self.frame_mut(frame)?;
                if f.kind != Kind::Html {
                    return Err(format!("frame {frame} is not an HTML frame"));
                }
                if strict || ctx.seq > f.rev {
                    let patched = match &f.source {
                        Some(s) => apply_edits(s, edits),
                        None if strict => Err(format!("frame {frame} isn't loaded")),
                        None => Err(String::new()),
                    };
                    match patched {
                        Ok(s) => {
                            f.bytes = s.len() as u64;
                            f.source = Some(Arc::from(s));
                        }
                        Err(e) if strict => return Err(e),
                        // this copy can't follow: fetch the frame again
                        Err(_) => f.source = None,
                    }
                    f.rev = ctx.seq;
                    f.rev_client = client;
                }
            }
            Op::InsertInstance { frame } => {
                if ctx.strict {
                    return Err("insert_instance is applied by the server".into());
                }
                let f = self.frame_mut(frame)?;
                if ctx.seq > f.rev {
                    f.source = None;
                    f.rev = ctx.seq;
                    f.rev_client = client;
                }
            }
            Op::Move { frame, x, y } => {
                let f = self.frame_mut(frame)?;
                (f.x, f.y) = (*x, *y);
            }
            Op::Resize { frame, w, h } => {
                if !(*w > 0. && *h > 0.) {
                    return Err("a frame's size must be positive".into());
                }
                let f = self.frame_mut(frame)?;
                (f.w, f.h) = (*w, *h);
            }
            Op::SetPage { frame, page } => {
                if self.page_index(page).is_none() {
                    return Err(format!("page {page} not found"));
                }
                self.frame_mut(frame)?.page = page.clone();
            }
            Op::SetZ { frame, z } => self.frame_mut(frame)?.z = *z,
            Op::SetName { frame, name } => self.frame_mut(frame)?.name = name.clone(),
            Op::Lock { frame, locked } => self.frame_mut(frame)?.locked = *locked,
            Op::Delete { frame } => {
                self.frames
                    .remove(frame)
                    .ok_or_else(|| format!("frame {frame} not found"))?;
            }
            Op::CreatePage { id, name, index } => {
                let id = id.clone().ok_or("create_page without an id")?;
                if self.page_index(&id).is_some() {
                    return Err(format!("page {id} already exists"));
                }
                let at = index.unwrap_or(self.pages.len()).min(self.pages.len());
                self.pages.insert(
                    at,
                    PageState {
                        id,
                        name: name.clone(),
                    },
                );
            }
            Op::RenamePage { page, name } => {
                let i = self
                    .page_index(page)
                    .ok_or_else(|| format!("page {page} not found"))?;
                self.pages[i].name = name.clone();
            }
            Op::ReorderPages { order } => {
                let mut sorted = order.clone();
                sorted.sort();
                sorted.dedup();
                let mut have: Vec<&String> = self.pages.iter().map(|p| &p.id).collect();
                have.sort();
                if sorted.len() != order.len() || sorted.iter().collect::<Vec<_>>() != have {
                    return Err("order must list every page exactly once".into());
                }
                let mut pages = std::mem::take(&mut self.pages);
                self.pages = order
                    .iter()
                    .filter_map(|id| {
                        let i = pages.iter().position(|p| &p.id == id)?;
                        Some(pages.swap_remove(i))
                    })
                    .collect();
            }
            Op::DeletePage { page } => {
                let i = self
                    .page_index(page)
                    .ok_or_else(|| format!("page {page} not found"))?;
                if self.pages.len() == 1 {
                    return Err("a canvas keeps at least one page".into());
                }
                let n = self.frames.values().filter(|f| &f.page == page).count();
                if n > 0 {
                    return Err(format!("the page still has {n} frames"));
                }
                self.pages.remove(i);
            }
            Op::Other => {}
        }
        Ok(())
    }
}

/// Find/replace edits in order, each `find` exactly once at its turn, as the server does.
pub fn apply_edits(source: &str, edits: &[Edit]) -> Result<String, String> {
    let mut out = source.to_string();
    for (i, e) in edits.iter().enumerate() {
        if e.find.is_empty() {
            return Err(format!("edit {i}: empty find"));
        }
        let mut it = out.match_indices(e.find.as_str());
        let Some((at, _)) = it.next() else {
            return Err(format!("edit {i}: find text not found"));
        };
        if out[at + e.find.len()..].contains(e.find.as_str()) {
            return Err(format!("edit {i}: find text occurs more than once"));
        }
        out.replace_range(at..at + e.find.len(), &e.replace);
    }
    Ok(out)
}

/// One edit that turns `old` into `new`: the changed middle, widened until its find text
/// occurs once in `old`. None when they are the same or `old` is empty (send set_html).
pub fn patch_edit(old: &str, new: &str) -> Option<Edit> {
    if old == new || old.is_empty() {
        return None;
    }
    let prefix = old
        .char_indices()
        .zip(new.chars())
        .find(|((_, a), b)| a != b)
        .map_or(old.len().min(new.len()), |((i, _), _)| i);
    let prefix = floor_char(old, prefix.min(new.len())).min(floor_char(new, prefix));
    let max_suffix = (old.len() - prefix).min(new.len() - prefix);
    let mut suffix = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(old.len() - suffix) || !new.is_char_boundary(new.len() - suffix) {
        suffix -= 1;
    }
    let (mut a, mut b) = (prefix, old.len() - suffix);
    // widen by a growing margin until the find text is unique (the whole of `old` is)
    let mut margin = 16;
    loop {
        if a < b && old.matches(&old[a..b]).nth(1).is_none() {
            break;
        }
        a = floor_char(old, prefix.saturating_sub(margin));
        b = ceil_char(old, (old.len() - suffix + margin).min(old.len()));
        margin *= 2;
    }
    let (na, nb) = (a, new.len() - (old.len() - b));
    Some(Edit {
        find: old[a..b].to_string(),
        replace: new[na..nb].to_string(),
    })
}

fn floor_char(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn ceil_char(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

/// The ops that undo `ops` applied to `model`, in the order to send them. None when one of
/// them can't be undone from what is here (a source not loaded, an op only the server
/// applies).
pub fn inverse(model: &Model, ops: &[Op]) -> Option<Vec<Op>> {
    let mut scratch = model.clone();
    let mut out: Vec<Vec<Op>> = Vec::new();
    for op in ops {
        out.push(inverse_one(&scratch, op)?);
        scratch
            .apply(
                op,
                Ctx {
                    seq: scratch.seq + 1,
                    client: None,
                    strict: true,
                },
            )
            .ok()?;
    }
    Some(out.into_iter().rev().flatten().collect())
}

fn inverse_one(m: &Model, op: &Op) -> Option<Vec<Op>> {
    let frame = |id: &str| m.frames.get(id);
    let one = |op: Op| Some(vec![op]);
    match op {
        Op::CreateFrame { id, .. } | Op::CreateSceneFrame { id, .. } => {
            one(Op::Delete { frame: id.clone()? })
        }
        Op::SetHtml { frame: id, .. } | Op::PatchHtml { frame: id, .. } => one(Op::SetHtml {
            frame: id.clone(),
            html: frame(id)?.source.as_deref()?.to_string(),
        }),
        Op::SetScene { frame: id, .. } => one(Op::SetScene {
            frame: id.clone(),
            scene: frame(id)?.source.as_deref()?.to_string(),
        }),
        Op::Move { frame: id, .. } => {
            let f = frame(id)?;
            one(Op::Move {
                frame: id.clone(),
                x: f.x,
                y: f.y,
            })
        }
        Op::Resize { frame: id, .. } => {
            let f = frame(id)?;
            one(Op::Resize {
                frame: id.clone(),
                w: f.w,
                h: f.h,
            })
        }
        Op::SetPage { frame: id, .. } => one(Op::SetPage {
            frame: id.clone(),
            page: frame(id)?.page.clone(),
        }),
        Op::SetZ { frame: id, .. } => one(Op::SetZ {
            frame: id.clone(),
            z: frame(id)?.z,
        }),
        Op::SetName { frame: id, .. } => one(Op::SetName {
            frame: id.clone(),
            name: frame(id)?.name.clone(),
        }),
        Op::Lock { frame: id, .. } => one(Op::Lock {
            frame: id.clone(),
            locked: frame(id)?.locked,
        }),
        Op::Delete { frame: id } => {
            let f = frame(id)?;
            let source = f.source.as_deref()?.to_string();
            let mut v = vec![match f.kind {
                Kind::Html => Op::CreateFrame {
                    id: Some(f.id.clone()),
                    page: Some(f.page.clone()),
                    name: f.name.clone(),
                    x: f.x,
                    y: f.y,
                    w: f.w,
                    h: f.h,
                    z: Some(f.z),
                    html: source,
                },
                Kind::Scene => Op::CreateSceneFrame {
                    id: Some(f.id.clone()),
                    page: Some(f.page.clone()),
                    name: f.name.clone(),
                    x: f.x,
                    y: f.y,
                    w: f.w,
                    h: f.h,
                    z: Some(f.z),
                    scene: source,
                },
            }];
            if f.locked {
                v.push(Op::Lock {
                    frame: f.id.clone(),
                    locked: true,
                });
            }
            Some(v)
        }
        Op::CreatePage { id, .. } => one(Op::DeletePage { page: id.clone()? }),
        Op::RenamePage { page, .. } => one(Op::RenamePage {
            page: page.clone(),
            name: m.pages.iter().find(|p| &p.id == page)?.name.clone(),
        }),
        Op::ReorderPages { .. } => one(Op::ReorderPages {
            order: m.pages.iter().map(|p| p.id.clone()).collect(),
        }),
        Op::DeletePage { page } => {
            let i = m.page_index(page)?;
            one(Op::CreatePage {
                id: Some(page.clone()),
                name: m.pages[i].name.clone(),
                index: Some(i),
            })
        }
        Op::InsertInstance { .. } | Op::Other => None,
    }
}

/// A ten-character random id, the shape the server makes, so a frame or page made here
/// has its id before the server answers.
pub fn new_id() -> String {
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut b = [0u8; 10];
    if getrandom::fill(&mut b).is_err() {
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        for (i, x) in b.iter_mut().enumerate() {
            *x = (t >> (i * 7)) as u8;
        }
    }
    b.iter()
        .map(|x| ALPHABET[*x as usize % ALPHABET.len()] as char)
        .collect()
}

/// An applied op as the server sends it.
#[derive(Debug, Clone, Deserialize)]
pub struct NumberedOp {
    pub seq: u64,
    #[serde(default)]
    pub client: Option<String>,
    pub op: Value,
}

/// A batch of this client's that the server hasn't numbered yet.
#[derive(Debug, Clone)]
pub struct Batch {
    pub req: u64,
    /// The seq it was made against.
    pub base: u64,
    pub ops: Vec<Op>,
    /// On the socket now; a batch goes out again after a reconnect if it never came back.
    pub sent: bool,
    /// Was ever on a socket, so it may come back numbered (a catch-up after a reconnect
    /// can carry it).
    pub tried: bool,
}

/// What a message of numbered ops did.
#[derive(Debug, Default, PartialEq)]
pub struct Landed {
    /// Frames whose source this copy dropped and must fetch again.
    pub refetch: Vec<String>,
    /// Ops are missing before these (ask for them with `since`).
    pub gap: bool,
    /// An op this client couldn't read: load the whole canvas again.
    pub reload: bool,
    /// How many of this client's batches came back.
    pub mine: usize,
}

pub struct Sync {
    pub confirmed: Model,
    pub pending: VecDeque<Batch>,
    client: String,
    next_req: u64,
}

impl Sync {
    pub fn new(confirmed: Model, client: String) -> Sync {
        Sync {
            confirmed,
            pending: VecDeque::new(),
            client,
            next_req: 1,
        }
    }

    /// The canvas as shown: the server's plus this client's batches in flight. A batch
    /// that no longer applies (someone deleted its frame) is left out until it is refused.
    pub fn view(&self) -> Model {
        let mut m = self.confirmed.clone();
        let seq = m.seq + 1;
        for b in &self.pending {
            let mut next = m.clone();
            let ok = b.ops.iter().all(|op| {
                next.apply(
                    op,
                    Ctx {
                        seq,
                        client: Some(&self.client),
                        strict: true,
                    },
                )
                .is_ok()
            });
            if ok {
                m = next;
            }
        }
        m
    }

    /// Queues an edit made on `view`; Err when it doesn't apply there. Returns its req.
    pub fn submit(&mut self, view: &Model, ops: Vec<Op>) -> Result<u64, String> {
        let mut check = view.clone();
        for op in &ops {
            check.apply(
                op,
                Ctx {
                    seq: view.seq + 1,
                    client: Some(&self.client),
                    strict: true,
                },
            )?;
        }
        let req = self.next_req;
        self.next_req += 1;
        self.pending.push_back(Batch {
            req,
            base: self.confirmed.seq,
            ops,
            sent: false,
            tried: false,
        });
        Ok(req)
    }

    /// The socket messages for the batches not on the socket yet, now marked sent.
    pub fn take_unsent(&mut self) -> Vec<String> {
        let client = self.client.clone();
        self.pending
            .iter_mut()
            .filter(|b| !b.sent)
            .map(|b| {
                b.sent = true;
                b.tried = true;
                serde_json::json!({
                    "t": "ops",
                    "req": b.req,
                    "client": client,
                    "base": b.base,
                    "ops": b.ops.iter().map(Op::to_json).collect::<Vec<_>>(),
                })
                .to_string()
            })
            .collect()
    }

    /// The socket dropped: what was on it may not have landed; it goes again after the
    /// catch-up, and comes back refused if it had (its ids exist by then).
    pub fn unsend_all(&mut self) {
        for b in &mut self.pending {
            b.sent = false;
        }
    }

    /// Applies numbered ops from the server and retires this client's batches they
    /// carry.
    pub fn land(&mut self, ops: &[NumberedOp]) -> Landed {
        let mut out = Landed::default();
        let mut mine = 0;
        for n in ops {
            if n.seq <= self.confirmed.seq {
                continue;
            }
            if n.seq > self.confirmed.seq + 1 {
                out.gap = true;
                break;
            }
            let op = match serde_json::from_value::<Op>(n.op.clone()) {
                Ok(op) => op,
                Err(_) => {
                    out.reload = true;
                    break;
                }
            };
            let ctx = Ctx {
                seq: n.seq,
                client: n.client.as_deref(),
                strict: false,
            };
            if self.confirmed.apply(&op, ctx).is_err() {
                // this copy is behind on something the server had: start over
                out.reload = true;
                break;
            }
            if let Some(id) = op.frame()
                && self
                    .confirmed
                    .frames
                    .get(id)
                    .is_some_and(|f| f.source.is_none())
                && matches!(op, Op::PatchHtml { .. } | Op::InsertInstance { .. })
            {
                out.refetch.push(id.to_string());
            }
            self.confirmed.seq = n.seq;
            if n.client.as_deref() == Some(self.client.as_str()) {
                mine += 1;
            }
        }
        // the server applies a client's batches in the order they were sent
        while let Some(b) = self.pending.front() {
            if !b.tried || b.ops.len() > mine {
                break;
            }
            mine -= b.ops.len();
            self.pending.pop_front();
            out.mine += 1;
        }
        out
    }

    /// The server applied batch `req` (its ops came back just before).
    pub fn acked(&mut self, req: u64) {
        self.pending.retain(|b| b.req != req);
    }

    /// The server refused batch `req`: nothing of it applied.
    pub fn refused(&mut self, req: u64) -> Option<Batch> {
        let i = self.pending.iter().position(|b| b.req == req)?;
        self.pending.remove(i)
    }

    /// The canvas was loaded again (a reset, or this copy fell behind). Batches in flight
    /// were made on the old state; they go.
    pub fn reload(&mut self, confirmed: Model) {
        self.confirmed = confirmed;
        self.pending.clear();
    }
}

/// Undo and redo for this client's own edits, as the ops that reverse them.
#[derive(Default)]
pub struct History {
    undo: Vec<Entry>,
    redo: Vec<Entry>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub forward: Vec<Op>,
    pub inverse: Vec<Op>,
}

/// How many edits undo remembers.
const HISTORY_MAX: usize = 200;

impl History {
    /// A new edit: it can be undone, and what was undone can no longer be redone.
    pub fn record(&mut self, entry: Entry) {
        self.undo.push(entry);
        if self.undo.len() > HISTORY_MAX {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    /// The ops to send to undo the last edit (it moves to redo).
    pub fn undo(&mut self) -> Option<Vec<Op>> {
        let e = self.undo.pop()?;
        let ops = e.inverse.clone();
        self.redo.push(e);
        Some(ops)
    }

    pub fn redo(&mut self) -> Option<Vec<Op>> {
        let e = self.redo.pop()?;
        let ops = e.forward.clone();
        self.undo.push(e);
        Some(ops)
    }

    /// An undo or redo the server refused: it is dropped rather than tried again.
    pub fn forget_last(&mut self, redo: bool) {
        if redo {
            self.undo.pop();
        } else {
            self.redo.pop();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page(id: &str) -> PageState {
        PageState {
            id: id.into(),
            name: id.to_uppercase(),
        }
    }

    fn frame(id: &str, page: &str, z: i64, html: Option<&str>) -> FrameState {
        FrameState {
            id: id.into(),
            page: page.into(),
            name: id.into(),
            kind: Kind::Html,
            x: 0.,
            y: 0.,
            w: 100.,
            h: 80.,
            z,
            locked: false,
            rev: 1,
            rev_client: None,
            source: html.map(Arc::from),
            bytes: html.map_or(0, |h| h.len() as u64),
        }
    }

    fn model() -> Model {
        let mut m = Model {
            id: "c".into(),
            name: "C".into(),
            seq: 5,
            pages: vec![page("p1"), page("p2")],
            frames: HashMap::new(),
        };
        for f in [
            frame("a", "p1", 0, Some("<p>hello</p>")),
            frame("b", "p1", 1, None),
        ] {
            m.frames.insert(f.id.clone(), f);
        }
        m
    }

    fn numbered(seq: u64, client: &str, op: Value) -> NumberedOp {
        NumberedOp {
            seq,
            client: Some(client.into()),
            op,
        }
    }

    const LOCAL: Ctx = Ctx {
        seq: 6,
        client: Some("me"),
        strict: true,
    };

    #[test]
    fn ops_read_and_write_like_the_server() {
        let op: Op = serde_json::from_value(json!({
            "op":"create_frame","id":"f","page":"p1","name":"N","x":1,"y":2.5,"w":10,"h":20,"z":3,"html":"<p>"
        }))
        .unwrap();
        assert_eq!(
            op,
            Op::CreateFrame {
                id: Some("f".into()),
                page: Some("p1".into()),
                name: "N".into(),
                x: 1.,
                y: 2.5,
                w: 10.,
                h: 20.,
                z: Some(3),
                html: "<p>".into()
            }
        );
        let back = op.to_json();
        assert_eq!(back["op"], "create_frame");
        assert_eq!(back["z"], 3);
        let page = Op::CreatePage {
            id: Some("p".into()),
            name: "P".into(),
            index: None,
        }
        .to_json();
        assert_eq!(page, json!({"op":"create_page","id":"p","name":"P"}));
        // what the stage ignores, and the insert it only reads
        let other: Op = serde_json::from_value(json!({"op":"set_tokens","tokens":[]})).unwrap();
        assert_eq!(other, Op::Other);
        let ins: Op = serde_json::from_value(
            json!({"op":"insert_instance","id":"i","component":"c","frame":"a","props":{}}),
        )
        .unwrap();
        assert_eq!(ins, Op::InsertInstance { frame: "a".into() });
    }

    #[test]
    fn applies_frame_ops() {
        let mut m = model();
        m.apply(
            &Op::Move {
                frame: "a".into(),
                x: 10.,
                y: -4.,
            },
            LOCAL,
        )
        .unwrap();
        m.apply(
            &Op::Resize {
                frame: "a".into(),
                w: 50.,
                h: 60.,
            },
            LOCAL,
        )
        .unwrap();
        m.apply(
            &Op::SetName {
                frame: "a".into(),
                name: "Hero".into(),
            },
            LOCAL,
        )
        .unwrap();
        m.apply(
            &Op::PatchHtml {
                frame: "a".into(),
                edits: vec![Edit {
                    find: "hello".into(),
                    replace: "bye".into(),
                }],
            },
            LOCAL,
        )
        .unwrap();
        let a = &m.frames["a"];
        assert_eq!((a.x, a.y, a.w, a.h), (10., -4., 50., 60.));
        assert_eq!(a.name, "Hero");
        assert_eq!(a.source.as_deref(), Some("<p>bye</p>"));
        assert_eq!(a.rev, 6);
        m.apply(
            &Op::CreateFrame {
                id: Some("n".into()),
                page: None,
                name: "New".into(),
                x: 0.,
                y: 0.,
                w: 10.,
                h: 10.,
                z: None,
                html: String::new(),
            },
            LOCAL,
        )
        .unwrap();
        assert_eq!(m.frames["n"].z, 2, "on top of its page");
        assert_eq!(m.frames["n"].page, "p1", "the first page by default");
        let ids: Vec<&str> = m.page_frames("p1").iter().map(|f| f.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "n"]);
        m.apply(&Op::Delete { frame: "n".into() }, LOCAL).unwrap();
        assert!(!m.frames.contains_key("n"));
        assert!(m.apply(&Op::Delete { frame: "n".into() }, LOCAL).is_err());
    }

    #[test]
    fn a_patch_that_does_not_match_fails_here_and_refetches_from_the_server() {
        let mut m = model();
        let bad = Op::PatchHtml {
            frame: "a".into(),
            edits: vec![Edit {
                find: "nope".into(),
                replace: "x".into(),
            }],
        };
        assert!(m.apply(&bad, LOCAL).is_err());
        assert_eq!(m.frames["a"].source.as_deref(), Some("<p>hello</p>"));
        // from the server, this copy is behind: it drops the source to fetch it again
        m.apply(
            &bad,
            Ctx {
                seq: 6,
                client: Some("cli"),
                strict: false,
            },
        )
        .unwrap();
        assert_eq!(m.frames["a"].source, None);
        assert_eq!(m.frames["a"].rev, 6);
        // a fetch from before that change is dropped; one from after it is kept
        assert!(!m.set_source("a", 5, Arc::from("old")));
        assert!(m.set_source("a", 6, Arc::from("<p>new</p>")));
        assert_eq!(m.frames["a"].source.as_deref(), Some("<p>new</p>"));
        // an op the fetched source already has isn't applied twice
        m.apply(
            &Op::SetHtml {
                frame: "a".into(),
                html: "stale".into(),
            },
            Ctx {
                seq: 6,
                client: None,
                strict: false,
            },
        )
        .unwrap();
        assert_eq!(m.frames["a"].source.as_deref(), Some("<p>new</p>"));
    }

    #[test]
    fn applies_page_ops() {
        let mut m = model();
        m.apply(
            &Op::CreatePage {
                id: Some("p3".into()),
                name: "Three".into(),
                index: Some(0),
            },
            LOCAL,
        )
        .unwrap();
        let ids = |m: &Model| m.pages.iter().map(|p| p.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&m), ["p3", "p1", "p2"]);
        m.apply(
            &Op::ReorderPages {
                order: vec!["p1".into(), "p2".into(), "p3".into()],
            },
            LOCAL,
        )
        .unwrap();
        assert_eq!(ids(&m), ["p1", "p2", "p3"]);
        assert!(
            m.apply(
                &Op::ReorderPages {
                    order: vec!["p1".into(), "p1".into(), "p3".into()]
                },
                LOCAL
            )
            .is_err()
        );
        m.apply(
            &Op::RenamePage {
                page: "p3".into(),
                name: "Third".into(),
            },
            LOCAL,
        )
        .unwrap();
        assert_eq!(m.pages[2].name, "Third");
        assert!(
            m.apply(&Op::DeletePage { page: "p1".into() }, LOCAL)
                .is_err(),
            "p1 has frames"
        );
        m.apply(&Op::DeletePage { page: "p3".into() }, LOCAL)
            .unwrap();
        assert_eq!(ids(&m), ["p1", "p2"]);
    }

    #[test]
    fn shows_pending_edits_and_reconciles_when_they_come_back() {
        let mut s = Sync::new(model(), "me".into());
        let view = s.view();
        let req = s
            .submit(
                &view,
                vec![Op::Move {
                    frame: "a".into(),
                    x: 30.,
                    y: 40.,
                }],
            )
            .unwrap();
        assert_eq!(s.view().frames["a"].x, 30.);
        assert_eq!(s.confirmed.frames["a"].x, 0.);
        let out = s.take_unsent();
        assert_eq!(out.len(), 1);
        let msg: Value = serde_json::from_str(&out[0]).unwrap();
        assert_eq!(msg["t"], "ops");
        assert_eq!(msg["req"], req);
        assert_eq!(msg["client"], "me");
        assert_eq!(msg["base"], 5);
        assert_eq!(msg["ops"][0]["op"], "move");
        assert!(s.take_unsent().is_empty(), "sent once");

        // someone else's op lands first: the pending move still shows on top of it
        let l = s.land(&[numbered(
            6,
            "cli",
            json!({"op":"set_name","frame":"a","name":"From CLI"}),
        )]);
        assert_eq!(l.mine, 0);
        assert_eq!(s.pending.len(), 1);
        let v = s.view();
        assert_eq!(
            (v.frames["a"].name.as_str(), v.frames["a"].x),
            ("From CLI", 30.)
        );

        // then ours, numbered: it leaves pending, and the ack after it changes nothing
        let l = s.land(&[numbered(
            7,
            "me",
            json!({"op":"move","frame":"a","x":30,"y":40}),
        )]);
        assert_eq!(l.mine, 1);
        assert!(s.pending.is_empty());
        s.acked(req);
        assert_eq!(s.confirmed.seq, 7);
        assert_eq!(s.confirmed.frames["a"].x, 30.);
        assert_eq!(s.view(), s.confirmed);
    }

    #[test]
    fn a_refused_batch_leaves_and_a_gap_is_reported() {
        let mut s = Sync::new(model(), "me".into());
        let view = s.view();
        let req = s
            .submit(
                &view,
                vec![Op::SetName {
                    frame: "a".into(),
                    name: "X".into(),
                }],
            )
            .unwrap();
        s.take_unsent();
        assert_eq!(s.view().frames["a"].name, "X");
        let b = s.refused(req).unwrap();
        assert_eq!(b.ops.len(), 1);
        assert_eq!(s.view().frames["a"].name, "a");
        // seq 6 never came
        let l = s.land(&[numbered(7, "cli", json!({"op":"delete","frame":"a"}))]);
        assert!(l.gap);
        assert_eq!(s.confirmed.seq, 5);
        assert!(s.confirmed.frames.contains_key("a"));
        // an edit that doesn't apply is refused before it goes anywhere
        assert!(
            s.submit(&s.view(), vec![Op::Delete { frame: "zz".into() }])
                .is_err()
        );
        assert!(s.pending.is_empty());
    }

    #[test]
    fn a_patch_on_an_unloaded_frame_asks_for_it_again() {
        let mut s = Sync::new(model(), "me".into());
        let l = s.land(&[numbered(
            6,
            "cli",
            json!({"op":"patch_html","frame":"b","edits":[{"find":"x","replace":"y"}]}),
        )]);
        assert_eq!(l.refetch, ["b"]);
        let l = s.land(&[numbered(
            7,
            "cli",
            json!({"op":"insert_instance","id":"i","component":"k","frame":"a","props":{}}),
        )]);
        assert_eq!(l.refetch, ["a"]);
        assert_eq!(s.confirmed.frames["a"].source, None);
    }

    #[test]
    fn unsent_batches_go_again_after_a_reconnect_and_retire_in_order() {
        let mut s = Sync::new(model(), "me".into());
        for x in [1., 2.] {
            let v = s.view();
            s.submit(
                &v,
                vec![Op::Move {
                    frame: "a".into(),
                    x,
                    y: 0.,
                }],
            )
            .unwrap();
        }
        assert_eq!(s.take_unsent().len(), 2);
        s.unsend_all();
        // the catch-up after the reconnect shows the first one landed
        let l = s.land(&[numbered(
            6,
            "me",
            json!({"op":"move","frame":"a","x":1,"y":0}),
        )]);
        assert_eq!(l.mine, 1);
        assert_eq!(s.pending.len(), 1);
        let again = s.take_unsent();
        assert_eq!(again.len(), 1);
        assert!(again[0].contains(r#""x":2.0"#) || again[0].contains(r#""x":2"#));
    }

    #[test]
    fn undo_sends_the_inverse_and_redo_the_edit_again() {
        let m = model();
        let ops = vec![
            Op::Move {
                frame: "a".into(),
                x: 5.,
                y: 6.,
            },
            Op::Resize {
                frame: "a".into(),
                w: 7.,
                h: 8.,
            },
            Op::SetHtml {
                frame: "a".into(),
                html: "<p>new</p>".into(),
            },
        ];
        let inv = inverse(&m, &ops).unwrap();
        assert_eq!(
            inv,
            vec![
                Op::SetHtml {
                    frame: "a".into(),
                    html: "<p>hello</p>".into()
                },
                Op::Resize {
                    frame: "a".into(),
                    w: 100.,
                    h: 80.
                },
                Op::Move {
                    frame: "a".into(),
                    x: 0.,
                    y: 0.
                },
            ]
        );
        // applying the edit and then its inverse gives the canvas back
        let mut after = m.clone();
        for op in ops.iter().chain(&inv) {
            after.apply(op, LOCAL).unwrap();
        }
        assert_eq!(after.frames["a"].source.as_deref(), Some("<p>hello</p>"));
        assert_eq!(
            (after.frames["a"].x, after.frames["a"].w),
            (m.frames["a"].x, m.frames["a"].w)
        );

        let mut h = History::default();
        h.record(Entry {
            forward: ops.clone(),
            inverse: inv.clone(),
        });
        assert_eq!(h.undo(), Some(inv));
        assert!(h.can_redo());
        assert_eq!(h.redo(), Some(ops));
        assert!(!h.can_redo());
        assert!(h.can_undo());
    }

    #[test]
    fn deleting_and_creating_invert_each_other() {
        let mut m = model();
        m.frames.get_mut("a").unwrap().locked = true;
        let inv = inverse(&m, &[Op::Delete { frame: "a".into() }]).unwrap();
        assert!(
            matches!(&inv[0], Op::CreateFrame { id: Some(id), z: Some(0), html, .. } if id == "a" && html == "<p>hello</p>")
        );
        assert_eq!(
            inv[1],
            Op::Lock {
                frame: "a".into(),
                locked: true
            }
        );
        let mut gone = m.clone();
        gone.apply(&Op::Delete { frame: "a".into() }, LOCAL)
            .unwrap();
        for op in &inv {
            gone.apply(op, LOCAL).unwrap();
        }
        assert_eq!(gone.frames["a"].source, m.frames["a"].source);
        assert!(gone.frames["a"].locked);
        // a frame whose source isn't loaded can't be brought back from here
        assert_eq!(inverse(&m, &[Op::Delete { frame: "b".into() }]), None);
        // a page made, and one removed
        let inv = inverse(
            &m,
            &[Op::CreatePage {
                id: Some("p9".into()),
                name: "N".into(),
                index: None,
            }],
        )
        .unwrap();
        assert_eq!(inv, vec![Op::DeletePage { page: "p9".into() }]);
        let inv = inverse(&m, &[Op::DeletePage { page: "p2".into() }]).unwrap();
        assert_eq!(
            inv,
            vec![Op::CreatePage {
                id: Some("p2".into()),
                name: "P2".into(),
                index: Some(1)
            }]
        );
    }

    #[test]
    fn a_patch_edit_is_the_changed_middle_made_unique() {
        let old = "<div><p>a</p><p>a</p></div>";
        let new = "<div><p>a</p><p>b</p></div>";
        let e = patch_edit(old, new).unwrap();
        assert_eq!(apply_edits(old, std::slice::from_ref(&e)).unwrap(), new);
        assert_eq!(old.matches(&e.find).count(), 1);
        // an insertion has an empty middle: it takes context around it
        let e = patch_edit("<b></b>", "<b>hi</b>").unwrap();
        assert!(!e.find.is_empty());
        assert_eq!(apply_edits("<b></b>", &[e]).unwrap(), "<b>hi</b>");
        // multi-byte text stays on character boundaries
        let e = patch_edit("<p>café</p>", "<p>cafés</p>").unwrap();
        assert_eq!(apply_edits("<p>café</p>", &[e]).unwrap(), "<p>cafés</p>");
        let e = patch_edit("ñañaña", "ñaña").unwrap();
        assert_eq!(apply_edits("ñañaña", &[e]).unwrap(), "ñaña");
        assert_eq!(patch_edit("same", "same"), None);
        assert_eq!(patch_edit("", "new"), None);
        // everything replaced
        let e = patch_edit("abc", "xyz").unwrap();
        assert_eq!(apply_edits("abc", &[e]).unwrap(), "xyz");
    }

    #[test]
    fn new_ids_look_like_the_servers() {
        let a = new_id();
        assert_eq!(a.len(), 10);
        assert!(a.chars().all(|c| c.is_ascii_alphanumeric()));
        assert_ne!(a, new_id());
    }
}
