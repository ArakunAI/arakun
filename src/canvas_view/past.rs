//! History, in the right panel: what changed on the selected frames, newest first, as the
//! server's log has it. A change picked in the list shows the frames on the stage as they
//! were after it, without touching the canvas; Restore puts them back so, as one edit
//! undo takes back. Changes that land while it is open join the list.

use std::collections::HashMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div,
};
use serde_json::Value;

use super::{CanvasView, edit, side};
use crate::canvas::Document;
use crate::canvas::client::{self, LoggedOp};
use crate::canvas::model::{Kind, Op};
use crate::canvas::oplog::{self, Change, Shown, Who};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type};

/// How many seqs back the first read goes: ops carry whole pages of HTML, so the rest of
/// the log is read only when it is asked for.
const WINDOW: u64 = 200;

pub(super) struct Past {
    /// The frames it is about: those selected when it opened.
    frames: Vec<String>,
    /// The log, oldest first, as far back as it was read.
    ops: Vec<LoggedOp>,
    older: Older,
    /// The changes in `ops`, newest first.
    list: Vec<Change>,
    /// The seq before all of them, when the log tells what the frames were then.
    before: Option<u64>,
    /// The change on the stage, by its last seq (or `before`); None is the frames as they
    /// are now.
    picked: Option<u64>,
    /// What the frames showed after it.
    shown: HashMap<String, Shown>,
}

/// What came before the log that was read.
#[derive(Debug, PartialEq)]
enum Older {
    Loading,
    Failed(String),
    /// The server has more.
    More,
    /// The server no longer has it.
    Gone,
    Nothing,
}

impl Past {
    fn new(frames: Vec<String>) -> Past {
        Past {
            frames,
            ops: Vec::new(),
            older: Older::Loading,
            list: Vec::new(),
            before: None,
            picked: None,
            shown: HashMap::new(),
        }
    }

    /// Adds ops of the log, read or as they land, whatever it already has of them.
    fn join(&mut self, ops: Vec<LoggedOp>) {
        self.ops.extend(ops);
        self.ops.sort_by_key(|o| o.seq);
        self.ops.dedup_by_key(|o| o.seq);
    }

    /// Lists the changes again. `now` is what a frame shows after the last op.
    fn relist(&mut self, now: impl Fn(&str) -> Option<Shown>) {
        self.list = oplog::changes(&self.ops, &self.frames);
        // an older change may still turn up
        let whole = matches!(self.older, Older::Gone | Older::Nothing);
        self.before = self.list.last().filter(|_| whole).and_then(|c| {
            let at = c.first - 1;
            let there: Vec<&String> = (self.frames.iter())
                .filter(|id| !oplog::made_after(&self.ops, id, at))
                .collect();
            let known =
                |id: &String| now(id).and_then(|now| oplog::shown_at(&self.ops, id, at, &now));
            (!there.is_empty() && there.into_iter().all(|id| known(id).is_some())).then_some(at)
        });
    }

    /// The seq each row shows, None for the first: the frames as they are.
    fn stops(&self) -> Vec<Option<u64>> {
        let changes = self.list.iter().enumerate();
        changes
            .map(|(i, c)| (i > 0).then_some(c.last))
            .chain(self.before.map(Some))
            .collect()
    }

    /// The row `by` rows below the picked one, or above it when negative.
    fn step(&self, by: isize) -> Option<u64> {
        let stops = self.stops();
        let at = stops.iter().position(|s| *s == self.picked).unwrap_or(0);
        let to = at.saturating_add_signed(by).min(stops.len().max(1) - 1);
        stops.get(to).copied().flatten()
    }

    /// Puts what the frames showed after the picked change in `doc`, and when that was
    /// in their names, which the stage shows over them.
    pub(super) fn dress(&self, doc: &mut Document) {
        let when = match self.list.iter().find(|c| Some(c.last) == self.picked) {
            Some(c) => edit::ago(c.at, edit::now_ms()),
            None => t!("canvas-past-before").into(),
        };
        for f in doc.pages.iter_mut().flat_map(|p| &mut p.frames) {
            if let Some(s) = self.shown.get(&f.id) {
                f.name = format!("{} · {when}", f.name);
                f.html = s.source.clone();
                f.loaded = true;
                f.w = s.w.round().max(1.) as u32;
                f.h = s.h.round().max(1.) as u32;
            }
        }
    }
}

/// What a row says under what made the change.
fn what(c: &Change, frames: usize, ago: String) -> SharedString {
    if frames > 1 {
        t!(
            "canvas-past-edits-frames",
            count = c.edits,
            frames = c.frames,
            ago = ago
        )
    } else if c.made > 0 {
        t!("canvas-past-created", count = c.edits - 1, ago = ago)
    } else {
        t!("canvas-past-edits", count = c.edits, ago = ago)
    }
}

impl CanvasView {
    /// The selected frames' history, in the right panel.
    pub(super) fn open_past(&mut self, cx: &mut Context<Self>) {
        // taking edits back out starts from what the frames show now
        self.with_sources(self.selection.clone(), Self::open_past_now, cx);
    }

    fn open_past_now(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let Some(r) = self.remote.as_ref().filter(|_| !ids.is_empty()) else {
            return;
        };
        // another selection while the sources loaded: it isn't for that one
        if ids != self.selection {
            return;
        }
        let since = r.seq().saturating_sub(WINDOW);
        if self.elements.frame.is_some() {
            self.leave_frame();
        }
        // its editor holds the frame as it is now
        self.inspector.close();
        if self.chrome.hidden {
            self.toggle_chrome(cx);
        }
        self.close_past(cx);
        self.past = Some(Past::new(ids));
        self.load_past(since, cx);
    }

    /// Closes it, with the frames as they are back on the stage.
    pub(super) fn close_past(&mut self, cx: &mut Context<Self>) {
        if self.past.take().is_some_and(|p| !p.shown.is_empty()) {
            self.refresh_view(cx);
        }
        cx.notify();
    }

    /// Another selection closes it: it is about the frames it opened for.
    pub(super) fn sync_past(&mut self, cx: &mut Context<Self>) {
        let other = |p: &Past| p.frames != self.selection || self.elements.frame.is_some();
        if self.past.as_ref().is_some_and(other) {
            self.close_past(cx);
        }
    }

    fn load_past(&mut self, since: u64, cx: &mut Context<Self>) {
        let (Some(p), Some(r)) = (self.past.as_mut(), self.remote.as_ref()) else {
            return;
        };
        p.older = Older::Loading;
        let (client, canvas, epoch) = r.reader();
        let task = cx.background_executor().spawn(async move {
            oplog::history(since, |s| client.ops_since(&canvas, s))
                .map(|(a, gone)| (a.value.ops, gone.is_some()))
        });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |v, cx| v.past_loaded(epoch, since, res, cx));
        })
        .detach();
        cx.notify();
    }

    fn past_loaded(
        &mut self,
        epoch: u64,
        since: u64,
        res: client::Result<(Vec<LoggedOp>, bool)>,
        cx: &mut Context<Self>,
    ) {
        if self.remote.as_ref().is_none_or(|r| r.reader().2 != epoch) {
            return;
        }
        let Some(p) = self.past.as_mut() else { return };
        p.older = match res {
            Ok((ops, gone)) => {
                p.join(ops);
                match since {
                    _ if gone => Older::Gone,
                    0 => Older::Nothing,
                    _ => Older::More,
                }
            }
            Err(e) => Older::Failed(e.to_string()),
        };
        self.relist_past();
        let Some(p) = &self.past else { return };
        // they last changed before that: read all of it
        if p.older == Older::More && p.list.is_empty() {
            return self.load_past(0, cx);
        }
        if p.picked.is_some() {
            self.show_past(cx);
        }
        cx.notify();
    }

    /// Ops the server applied, as they come over the live connection.
    pub(super) fn past_landed(&mut self, ops: &Value) {
        let Some(p) = self.past.as_mut() else { return };
        p.join(serde_json::from_value(ops.clone()).unwrap_or_default());
        self.relist_past();
    }

    fn relist_past(&mut self) {
        if let (Some(p), Some(r)) = (self.past.as_mut(), self.remote.as_ref()) {
            p.relist(|id| r.confirmed(id));
        }
    }

    /// Shows the frames as they were after the change that ends at `seq`, or as they are
    /// with None.
    pub(super) fn pick_past(&mut self, seq: Option<u64>, cx: &mut Context<Self>) {
        if let Some(p) = self.past.as_mut().filter(|p| p.picked != seq) {
            p.picked = seq;
            self.show_past(cx);
        }
    }

    /// Puts the picked change on the stage: from the log here, or from the server when
    /// that can't tell.
    fn show_past(&mut self, cx: &mut Context<Self>) {
        let (Some(p), Some(r)) = (self.past.as_mut(), self.remote.as_ref()) else {
            return;
        };
        let was = std::mem::take(&mut p.shown);
        let mut ask = Vec::new();
        for id in p.picked.iter().flat_map(|_| &p.frames) {
            let at = p.picked.unwrap_or_default();
            // a frame made later stays as it is
            if oplog::made_after(&p.ops, id, at) {
                continue;
            }
            let now = r.confirmed(id);
            let then = (now.as_ref()).and_then(|now| oplog::shown_at(&p.ops, id, at, now));
            let Some(mut then) = then else {
                ask.push(id.clone());
                continue;
            };
            // the same text in the same allocation doesn't render again
            for s in now.iter().chain(was.get(id)) {
                if s.source == then.source {
                    then.source = s.source.clone();
                }
            }
            p.shown.insert(id.clone(), then);
        }
        if !ask.is_empty() {
            match p.older {
                // the rest of the log may tell; `past_loaded` comes back here
                Older::More => self.load_past(0, cx),
                Older::Loading => {}
                _ => self.ask_past(ask, cx),
            }
        }
        self.refresh_view(cx);
    }

    /// Asks the server for `ids` as they were after the picked change.
    fn ask_past(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let (Some(p), Some(r)) = (&self.past, &self.remote) else {
            return;
        };
        let Some(seq) = p.picked else { return };
        let (client, canvas, _) = r.reader();
        let task = cx.background_executor().spawn(async move {
            ids.into_iter()
                .map(|id| {
                    let f = client.frame_at(&id, &canvas, seq);
                    (id, f)
                })
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let got = task.await;
            let _ = this.update(cx, |v, cx| {
                let Some(p) = v.past.as_mut().filter(|p| p.picked == Some(seq)) else {
                    return;
                };
                for (id, f) in got {
                    match f {
                        Ok(f) => {
                            let source = f.source.into();
                            let (w, h) = (f.info.w, f.info.h);
                            p.shown.insert(id, Shown { source, w, h });
                        }
                        Err(e) => return v.past_lost(&id, &e, cx),
                    }
                }
                v.refresh_view(cx);
            });
        })
        .detach();
    }

    /// Nothing has the picked version of a frame any more: back to the frames as they are.
    fn past_lost(&mut self, id: &str, e: &client::Error, cx: &mut Context<Self>) {
        self.pick_past(None, cx);
        let name = self.view_frame(id).map(|f| f.name.as_str()).unwrap_or(id);
        self.notice = Some(t!("canvas-past-lost", name = name, error = e.to_string()).into());
        cx.notify();
    }

    /// The edits that make the canvas what the stage shows.
    fn past_ops(&self) -> Vec<Op> {
        let mut ops = Vec::new();
        let Some(p) = &self.past else { return ops };
        for id in &p.frames {
            let (Some(s), Some(f)) = (p.shown.get(id), self.view_frame(id)) else {
                continue;
            };
            if f.source.as_deref() != Some(&*s.source) {
                let (frame, source) = (id.clone(), s.source.to_string());
                ops.push(match f.kind {
                    Kind::Html => Op::SetHtml {
                        frame,
                        html: source,
                    },
                    Kind::Scene => Op::SetScene {
                        frame,
                        scene: source,
                    },
                });
            }
            if (f.w, f.h) != (s.w, s.h) {
                ops.push(Op::Resize {
                    frame: id.clone(),
                    w: s.w,
                    h: s.h,
                });
            }
        }
        ops
    }

    fn restore_past(&mut self, cx: &mut Context<Self>) {
        // the canvas first: the stage then goes to the same pages it already shows
        if self.commit(self.past_ops(), cx) {
            self.pick_past(None, cx);
            self.flash(t!("canvas-past-restored").into(), cx);
        }
    }

    /// Up and Down go through the changes; Escape goes back to now, then closes.
    pub(super) fn past_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.past.as_ref() else {
            return false;
        };
        let k = &ev.keystroke;
        if k.modifiers.modified() {
            return false;
        }
        match k.key.as_str() {
            "escape" if p.picked.is_some() => self.pick_past(None, cx),
            "escape" => self.close_past(cx),
            "up" => self.pick_past(p.step(-1), cx),
            "down" => self.pick_past(p.step(1), cx),
            // they would move the frame
            "left" | "right" => {}
            _ => return false,
        }
        true
    }

    pub(super) fn past_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.past.as_ref()?;
        let kind = self.right_kind()?;
        let title: SharedString = match p.frames.as_slice() {
            [id] => self.view_frame(id)?.name.clone().into(),
            ids => t!("canvas-view-selected", count = ids.len()),
        };
        let now = edit::now_ms();
        let mut rows = div()
            .id("canvas-past-list")
            .flex()
            .flex_col()
            .min_h_0()
            .gap(ui::sp(2.))
            .overflow_y_scroll();
        for (i, seq) in p.stops().into_iter().enumerate() {
            let (icon, title, sub) = match p.list.get(i) {
                Some(c) => {
                    let sub = what(c, p.frames.len(), edit::ago(c.at, now));
                    match c.who {
                        Who::Agent => ("sparkles", t!("canvas-past-agent"), Some(sub)),
                        Who::Person => ("user", t!("canvas-past-person"), Some(sub)),
                    }
                }
                None => ("clock01", t!("canvas-past-before"), None),
            };
            rows = rows.child(self.past_row(i, seq, icon, title, sub, cx));
        }
        let note = |text: SharedString| {
            div().px(ui::sp(8.)).py(ui::sp(6.)).child(ui::text(
                Type::Caption,
                theme::text_subtle(),
                text,
            ))
        };
        let rows = match &p.older {
            Older::Loading => rows.child(ui::loading(t!("canvas-past-loading"))),
            Older::Failed(e) => rows
                .child(note(t!("canvas-past-failed", error = e.as_str())))
                .child(self.past_more(t!("canvas-past-retry"), cx)),
            Older::More => rows.child(self.past_more(t!("canvas-past-older"), cx)),
            Older::Gone => rows.child(note(t!("canvas-past-gone"))),
            Older::Nothing if p.list.is_empty() => rows.child(note(t!("canvas-past-empty"))),
            Older::Nothing => rows,
        };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(ui::sp(4.))
            .child(
                ui::icon_button(
                    "canvas-past-back",
                    "arrow-left01",
                    14.,
                    t!("canvas-past-back"),
                )
                // action: none, shows the history of this view's frames.
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_past(cx);
                    this.focus(window, cx);
                })),
            )
            .child(ui::text(Type::Label, theme::text(), t!("canvas-past-open")))
            .child(
                ui::text(Type::Caption, theme::text_faint(), title)
                    .flex_1()
                    .min_w_0()
                    .px(ui::sp(4.))
                    .text_right()
                    .truncate(),
            );
        let content = div()
            .flex()
            .flex_col()
            .min_h_0()
            .gap(ui::sp(8.))
            .p(ui::sp(side::PAD))
            .child(header)
            .child(rows)
            .when(p.picked.is_some(), |d| {
                let changed = !self.past_ops().is_empty();
                d.child(
                    ui::button_with(
                        "canvas-past-restore",
                        Some("undo"),
                        t!("canvas-past-restore"),
                        ButtonKind::Primary,
                        changed,
                    )
                    .flex_none()
                    .when(changed, |d| {
                        // action: none, changes this view's selected frames.
                        d.on_click(cx.listener(|this, _, window, cx| {
                            this.restore_past(cx);
                            this.focus(window, cx);
                        }))
                    }),
                )
            });
        Some(side::right_panel("canvas-past", kind, content).into_any_element())
    }

    fn past_row(
        &self,
        i: usize,
        seq: Option<u64>,
        icon: &str,
        title: SharedString,
        sub: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let on = self.past.as_ref().is_some_and(|p| p.picked == seq);
        let name: SharedString = match &sub {
            Some(sub) => format!("{title}, {sub}").into(),
            None => title.clone(),
        };
        div()
            .id(("canvas-past-row", i))
            .map(|d| ui::labelled(d, gpui::Role::ListItem, name))
            .aria_selected(on)
            .flex()
            .flex_none()
            .items_start()
            .gap(ui::sp(8.))
            .px(ui::sp(8.))
            .py(ui::sp(6.))
            .rounded(ui::nested(ui::RADIUS_LG, side::PAD + 1.))
            .cursor_pointer()
            .when(on, |d| d.bg(theme::fill_selected()))
            .when(!on, |d| d.hover(|s| s.bg(theme::fill_hover())))
            .child(
                ui::icon(icon, 14.)
                    .flex_none()
                    .mt(ui::sp(2.))
                    .text_color(theme::text_subtle()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(ui::text(Type::Label, theme::text(), title).truncate())
                    .children(
                        sub.map(|s| ui::text(Type::Caption, theme::text_subtle(), s).truncate()),
                    ),
            )
            .when(i == 0, |d| {
                d.child(ui::tag(t!("canvas-past-now"), ui::Tone::Neutral))
            })
            // action: none, shows the history of this view's frames.
            .on_click(cx.listener(move |this, _, window, cx| {
                this.pick_past(seq, cx);
                this.focus(window, cx);
            }))
    }

    /// The button under the list that reads the whole log.
    fn past_more(&self, label: SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        ui::button("canvas-past-older", label, ButtonKind::Ghost, true)
            .flex_none()
            // action: none, shows the history of this view's frames.
            .on_click(cx.listener(|this, _, _, cx| this.load_past(0, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{Frame, Page};
    use serde_json::json;
    use std::sync::Arc;

    fn log(ops: Value) -> Vec<LoggedOp> {
        serde_json::from_value(ops).unwrap()
    }

    fn patch(seq: u64, minute: u64, find: &str, replace: &str) -> Value {
        json!({"seq": seq, "at": minute * 60_000, "client": "cli-a", "op":
            {"op": "patch_html", "frame": "f", "edits": [{"find": find, "replace": replace}]}})
    }

    fn shown(source: &str) -> Shown {
        Shown {
            source: source.into(),
            w: 10.,
            h: 10.,
        }
    }

    #[test]
    fn the_rows_go_from_now_to_before_all_the_changes() {
        let mut p = Past::new(vec!["f".into()]);
        p.join(log(json!([
            patch(4, 0, "one", "two"),
            patch(6, 10, "two", "three"),
            patch(9, 20, "three", "four"),
        ])));
        let now = |_: &str| Some(shown("<p>four</p>"));
        p.relist(now);
        // more may come before these: it isn't said what was there first
        assert_eq!(p.stops(), [None, Some(6), Some(4)]);
        p.older = Older::Gone;
        p.relist(now);
        assert_eq!(p.stops(), [None, Some(6), Some(4), Some(3)]);
        // unless the log can't tell
        p.relist(|_| Some(shown("<p>else</p>")));
        assert_eq!(p.before, None);

        p.relist(now);
        assert_eq!(p.step(-1), None);
        assert_eq!(p.step(1), Some(6));
        p.picked = Some(4);
        assert_eq!((p.step(-1), p.step(1)), (Some(6), Some(3)));
        p.picked = Some(3);
        assert_eq!(p.step(1), Some(3));
        assert_eq!(Past::new(vec![]).step(1), None);
    }

    #[test]
    fn a_frame_made_in_the_log_has_nothing_before() {
        let mut p = Past::new(vec!["f".into()]);
        p.older = Older::Nothing;
        p.join(log(json!([{"seq": 1, "at": 1, "op":
            {"op": "create_frame", "id": "f", "w": 1, "h": 1, "html": "x"}}])));
        p.relist(|_| Some(shown("x")));
        assert_eq!(p.stops(), [None]);
    }

    #[test]
    fn a_row_says_what_was_done() {
        let ago = || "2 min ago".to_string();
        let c = |edits, frames, made| Change {
            who: Who::Agent,
            first: 1,
            last: 9,
            at: 0,
            edits,
            frames,
            made,
        };
        assert_eq!(what(&c(1, 1, 0), 1, ago()), "1 edit · 2 min ago");
        assert_eq!(what(&c(3, 1, 0), 1, ago()), "3 edits · 2 min ago");
        assert_eq!(what(&c(1, 1, 1), 1, ago()), "Created · 2 min ago");
        assert_eq!(what(&c(3, 1, 1), 1, ago()), "Created, 2 edits · 2 min ago");
        assert_eq!(
            what(&c(3, 2, 1), 4, ago()),
            "3 edits in 2 frames · 2 min ago"
        );
    }

    #[test]
    fn ops_join_once_and_in_order() {
        let mut p = Past::new(vec!["f".into()]);
        p.join(log(json!([patch(5, 0, "a", "b"), patch(8, 0, "b", "c")])));
        p.join(log(json!([patch(3, 0, "x", "a"), patch(5, 0, "a", "b")])));
        let seqs: Vec<u64> = p.ops.iter().map(|o| o.seq).collect();
        assert_eq!(seqs, [3, 5, 8]);
    }

    #[test]
    fn only_the_frames_of_the_history_are_dressed() {
        let frame = |id: &str| Frame {
            id: id.into(),
            name: id.into(),
            x: 0.,
            y: 0.,
            w: 30,
            h: 30,
            html: Arc::from("new"),
            base_url: None,
            loaded: true,
            scene: false,
            locked: false,
        };
        let mut doc = Document {
            name: "d".into(),
            source: String::new(),
            pages: vec![Page {
                id: "p".into(),
                name: "p".into(),
                frames: vec![frame("a"), frame("b")],
            }],
            base_url: None,
        };
        let mut p = Past::new(vec!["a".into()]);
        p.shown.insert("a".into(), shown("old"));
        p.dress(&mut doc);
        let f = &doc.pages[0].frames;
        assert_eq!((&*f[0].html, f[0].w, f[0].h), ("old", 10, 10));
        assert_eq!(f[0].name, "a · Before these changes");
        assert_eq!((&*f[1].html, &*f[1].name, f[1].w), ("new", "b", 30));
    }
}
