//! The Canvas tab's home: the account's canvases as an index (grouped by project, the
//! active one in full color) beside a large preview of the active canvas.
//!
//! Only the list loads at first. The active canvas and its neighbours then fetch their
//! index and the first frame of up to `MAX_PAGES` pages, and lienzo draws the covers on
//! `raster::pool()`; a cover is kept in memory by canvas id and seq, so a refresh keeps
//! the ones that did not change. Covers are not kept on disk yet.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use futures::channel::oneshot;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    ClipboardItem, Context, Hsla, InteractiveElement as _, IntoElement, ObjectFit,
    ParentElement as _, RenderImage, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, div, img, px,
};

use super::CanvasView;
use super::edit::{Home, ago, now_ms};
use crate::t;
use crate::theme;
use crate::ui::{self, Type};
use arakun_canvas::{client, cover, raster};

/// Page covers in the strip; more pages show as a "+N" chip at its end.
const MAX_PAGES: usize = 8;
/// A page tile's width and the gap between tiles in the strip.
const TILE_W: f32 = 150.;
const TILE_GAP: f32 = 12.;
/// The chips at the strip's ends that count the pages out of view.
const CHIP_W: f32 = 44.;

/// What the home remembers between frames.
#[derive(Default)]
pub(super) struct Index {
    /// The active row, as a position in display order.
    pub active: usize,
    /// The selected page in the strip.
    pub page: usize,
    cards: HashMap<(String, u64), Card>,
    scroll: ScrollHandle,
    /// Only whole tiles show in the strip; this is the first one, and it moves just far
    /// enough to keep the selected page in view. `strip` reads the strip's width.
    first: usize,
    strip: ScrollHandle,
    /// Set when the active row moved: the list scrolls to it at the next paint.
    scroll_to: bool,
}

#[derive(Default)]
struct Card {
    meta: Meta,
    covers: HashMap<(String, bool), Arc<RenderImage>>,
    asked: HashSet<(String, bool)>,
}

#[derive(Default)]
enum Meta {
    #[default]
    Loading,
    Ready(Arc<Ready>),
    Failed,
}

struct Ready {
    pages: Vec<PageInfo>,
    base: String,
}

struct PageInfo {
    id: String,
    name: String,
    frames: usize,
    /// The first frame's source and size, when the page has one.
    first: Option<(String, u32, u32)>,
}

/// One line of the list.
enum Entry {
    Header(Option<(String, usize)>, usize),
    Row(usize),
}

/// The project in a canvas's name: what comes before " · ", " - ", " — " or " (".
fn project(name: &str) -> Option<&str> {
    [" · ", " - ", " — ", " ("]
        .iter()
        .filter_map(|sep| name.find(sep))
        .min()
        .map(|i| name[..i].trim())
        .filter(|p| !p.is_empty())
}

type Group = (Option<String>, Vec<usize>);

/// Canvases in display order: projects with two or more first, in the order they first
/// appear, then the rest. Each is (group name, positions in the account's list).
fn groups(items: &[client::CanvasSummary]) -> Vec<Group> {
    let mut by: Vec<(String, Vec<usize>)> = Vec::new();
    let mut rest: Vec<usize> = Vec::new();
    for (i, c) in items.iter().enumerate() {
        match project(&c.name) {
            Some(p) => match by.iter_mut().find(|(n, _)| n == p) {
                Some((_, v)) => v.push(i),
                None => by.push((p.to_string(), vec![i])),
            },
            None => rest.push(i),
        }
    }
    let mut out: Vec<Group> = Vec::new();
    for (n, v) in by {
        if v.len() >= 2 {
            out.push((Some(n), v));
        } else {
            rest.extend(v);
        }
    }
    rest.sort_unstable();
    if !rest.is_empty() {
        out.push((None, rest));
    }
    out
}

/// The account's list positions in the order the list shows them.
fn order(items: &[client::CanvasSummary]) -> Vec<usize> {
    groups(items).into_iter().flat_map(|(_, v)| v).collect()
}

/// A page name the canvas gave itself ("Page 2"): not worth showing.
fn default_page(name: &str) -> bool {
    name.strip_prefix("Page ")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The dot of a project, from a few of the theme's colors.
fn dot(group: usize) -> Hsla {
    [
        theme::accent(),
        theme::working(),
        theme::needs_you(),
        theme::active(),
    ][group % 4]
}

impl CanvasView {
    fn home_items(&self) -> &[client::CanvasSummary] {
        match &self.home {
            Home::Loaded(items) => items,
            _ => &[],
        }
    }

    /// The summary at display position `pos`.
    fn home_at(&self, pos: usize) -> Option<&client::CanvasSummary> {
        let items = self.home_items();
        order(items).get(pos).and_then(|i| items.get(*i))
    }

    fn card(&self, c: &client::CanvasSummary) -> Option<&Card> {
        self.index.cards.get(&(c.id.clone(), c.seq))
    }

    /// Makes `pos` the active row and starts what its preview needs.
    pub(super) fn set_active(&mut self, pos: usize, scroll: bool, cx: &mut Context<Self>) {
        let n = self.home_items().len();
        if n == 0 {
            return;
        }
        let pos = pos.min(n - 1);
        if pos != self.index.active {
            self.index.active = pos;
            self.index.page = 0;
            self.index.scroll_to = scroll;
            cx.notify();
        }
        self.want_covers(cx);
    }

    /// Fetches the active canvas and its neighbours, and draws what is missing.
    pub(super) fn want_covers(&mut self, cx: &mut Context<Self>) {
        let at = self.index.active;
        for pos in [at, at + 1, at.saturating_sub(1)] {
            if let Some(c) = self.home_at(pos).cloned() {
                self.want_card(&c, cx);
            }
        }
        self.want_page_covers(cx);
    }

    fn want_card(&mut self, c: &client::CanvasSummary, cx: &mut Context<Self>) {
        let key = (c.id.clone(), c.seq);
        if self.index.cards.contains_key(&key) {
            return;
        }
        self.index.cards.insert(key.clone(), Card::default());
        let task = cx.background_executor().spawn({
            let id = c.id.clone();
            async move {
                let cl = client::Client::from_env().map_err(|e| e.to_string())?;
                let state = cl.canvas(&id).map_err(|e| e.to_string())?.value;
                // the first HTML frame of each page shown
                let firsts: Vec<Option<&client::FrameInfo>> = state
                    .pages
                    .iter()
                    .take(MAX_PAGES)
                    .map(|p| {
                        state
                            .frames
                            .iter()
                            .find(|f| f.page == p.id && f.kind == "html")
                    })
                    .collect();
                let ids: Vec<String> = firsts.iter().flatten().map(|f| f.id.clone()).collect();
                let sources = if ids.is_empty() {
                    Vec::new()
                } else {
                    cl.frame_sources(&id, &ids).map_err(|e| e.to_string())?
                };
                let pages = state
                    .pages
                    .iter()
                    .enumerate()
                    .map(|(i, p)| PageInfo {
                        id: p.id.clone(),
                        name: p.name.clone(),
                        frames: state.frames.iter().filter(|f| f.page == p.id).count(),
                        first: firsts.get(i).copied().flatten().and_then(|f| {
                            let s = sources.iter().find(|s| s.id == f.id)?;
                            Some((s.source.clone(), f.w.round() as u32, f.h.round() as u32))
                        }),
                    })
                    .collect();
                Ok::<_, String>(Ready {
                    pages,
                    base: format!("{}/", cl.base().trim_end_matches('/')),
                })
            }
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |v, cx| {
                let Some(card) = v.index.cards.get_mut(&key) else {
                    return;
                };
                card.meta = match r {
                    Ok(ready) => Meta::Ready(Arc::new(ready)),
                    Err(_) => Meta::Failed,
                };
                v.want_page_covers(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Draws the covers the home shows and has not got: the large one for the selected
    /// page and every page's small one, and the neighbours' first page.
    fn want_page_covers(&mut self, cx: &mut Context<Self>) {
        let at = self.index.active;
        let Some(c) = self.home_at(at) else {
            return;
        };
        let mut wants = vec![((c.id.clone(), c.seq), self.index.page)];
        for pos in [at + 1, at.saturating_sub(1)] {
            if pos != at
                && let Some(n) = self.home_at(pos)
            {
                wants.push(((n.id.clone(), n.seq), 0));
            }
        }
        for (key, large_page) in wants {
            let Some(card) = self.index.cards.get_mut(&key) else {
                continue;
            };
            let Meta::Ready(ready) = &card.meta else {
                continue;
            };
            let ready = ready.clone();
            let mut jobs: Vec<(usize, bool)> = vec![(large_page, true)];
            jobs.extend((0..ready.pages.len().min(MAX_PAGES)).map(|i| (i, false)));
            for (i, large) in jobs {
                let Some(p) = ready.pages.get(i) else {
                    continue;
                };
                let Some((html, w, h)) = p.first.clone() else {
                    continue;
                };
                if !card.asked.insert((p.id.clone(), large)) {
                    continue;
                }
                let (tx, rx) = oneshot::channel();
                let base = ready.base.clone();
                let size = if large { cover::LARGE } else { cover::THUMB };
                raster::pool().spawn(move || {
                    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        cover::render(&html, w, h, Some(&base), size)
                    }));
                    let _ = tx.send(done.ok());
                });
                let (key, page_id) = (key.clone(), p.id.clone());
                cx.spawn(async move |this, cx| {
                    if let Ok(Some(image)) = rx.await {
                        let _ = this.update(cx, |v, cx| {
                            if let Some(card) = v.index.cards.get_mut(&key) {
                                card.covers.insert((page_id, large), image);
                                cx.notify();
                            }
                        });
                    }
                })
                .detach();
            }
        }
    }

    /// Keys on the home: arrows, Enter and Ctrl/Cmd+C. True when handled.
    pub(super) fn home_key(&mut self, ev: &gpui::KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if !matches!(&self.home, Home::Loaded(i) if !i.is_empty()) {
            return false;
        }
        let k = &ev.keystroke;
        let plain = !k.modifiers.modified();
        let pos = self.index.active;
        match k.key.as_str() {
            "up" if plain => self.set_active(pos.saturating_sub(1), true, cx),
            "down" if plain => self.set_active(pos + 1, true, cx),
            "left" | "right" if plain => {
                let n = self.shown_pages();
                self.index.page = if k.key == "left" {
                    self.index.page.saturating_sub(1)
                } else {
                    (self.index.page + 1).min(n.saturating_sub(1))
                };
                self.want_page_covers(cx);
                cx.notify();
            }
            "enter" if plain => {
                if let Some(id) = self.home_at(pos).map(|c| c.id.clone()) {
                    let page = self.selected_page_id();
                    self.open_remote_at(id, page, cx);
                }
            }
            "c" if k.modifiers.platform || k.modifiers.control => {
                if let Some(c) = self.home_at(pos) {
                    cx.write_clipboard(
                        gpui::ClipboardKind::Standard,
                        ClipboardItem::new_string(c.id.clone()),
                    );
                }
            }
            _ => return false,
        }
        true
    }

    /// The id of the page selected in the strip, once the canvas's index is here.
    fn selected_page_id(&self) -> Option<String> {
        let c = self.home_at(self.index.active)?;
        match self.card(c).map(|c| &c.meta) {
            Some(Meta::Ready(r)) => r.pages.get(self.index.page).map(|p| p.id.clone()),
            _ => None,
        }
    }

    /// Pages in the strip for the active canvas.
    fn shown_pages(&self) -> usize {
        let Some(c) = self.home_at(self.index.active) else {
            return 0;
        };
        match self.card(c).map(|c| &c.meta) {
            Some(Meta::Ready(r)) => r.pages.len().min(MAX_PAGES),
            _ => 0,
        }
    }

    pub(super) fn home_view(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        if matches!(self.home, Home::Idle) {
            self.load_home(cx);
        }
        let count = self.home_items().len();
        let header = div()
            .flex()
            .items_center()
            .gap(ui::sp(8.))
            .child(ui::text(
                Type::Title,
                theme::text(),
                t!("canvas-view-index-title"),
            ))
            .when(count > 0, |d| {
                d.child(ui::text(Type::Mono, theme::text_faint(), count.to_string()))
            })
            .child(div().flex_1())
            .child(
                ui::icon_button(
                    "canvas-home-refresh",
                    "refresh01",
                    14.,
                    t!("canvas-view-refresh"),
                )
                // action: none, reads this view's list of canvases again.
                .on_click(cx.listener(|this, _, _, cx| this.load_home(cx))),
            )
            .child(
                ui::icon_button(
                    "canvas-open-empty",
                    "folder-open",
                    14.,
                    t!("canvas-view-open-folder"),
                )
                // action: none, picks a folder for this view.
                .on_click(cx.listener(|this, _, _, cx| this.open_dialog(cx))),
            );
        let error = self
            .error
            .clone()
            .map(|e| ui::text(Type::Caption, theme::error().into(), e));
        let state: Option<gpui::AnyElement> = match &self.home {
            Home::Idle | Home::Loading => {
                Some(ui::loading(t!("canvas-view-loading")).into_any_element())
            }
            Home::Failed(e) => {
                Some(ui::text(Type::Caption, theme::error().into(), e.clone()).into_any_element())
            }
            Home::Loaded(items) if items.is_empty() => Some(
                ui::text(Type::Caption, theme::text_subtle(), t!("canvas-view-none"))
                    .into_any_element(),
            ),
            Home::Loaded(_) => None,
        };
        // The same left column holds the header whatever the state, so the buttons
        // do not move between the index and its empty, loading and error states.
        let left = |body: gpui::AnyElement| {
            div()
                .w(px(ui::CANVAS_LIST_W))
                .flex_none()
                .flex()
                .flex_col()
                .min_h_0()
                .pt(ui::sp(26.))
                .pl(ui::sp(36.))
                .pr(ui::sp(26.))
                .gap(ui::sp(14.))
                .child(header)
                .when_some(error, |d, e| d.child(e))
                .child(body)
        };
        if let Some(body) = state {
            return div()
                .id("canvas-home")
                .flex_1()
                .min_h_0()
                .flex()
                .child(left(body))
                .child(
                    div()
                        .id("canvas-home-preview")
                        .flex_1()
                        .min_w_0()
                        .bg(theme::fill_raised())
                        .border_l_1()
                        .border_color(theme::border_subtle()),
                )
                .into_any_element();
        }
        if self.index.cards.is_empty() {
            self.want_covers(cx);
        }
        let list = self.list(cx);
        let preview = self.preview(cx);
        let footer = ui::text(
            Type::Caption,
            theme::text_faint(),
            crate::platform::shortcut_label(&t!("canvas-view-index-hint")),
        );
        div()
            .id("canvas-home")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(left(list.into_any_element()))
                    .child(preview),
            )
            .child(
                div()
                    .flex_none()
                    .px(ui::sp(36.))
                    .py(ui::sp(10.))
                    .border_t_1()
                    .border_color(theme::border_subtle())
                    .child(footer),
            )
            .into_any_element()
    }

    /// The grouped rows, scrolling by themselves.
    fn list(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let items = self.home_items().to_vec();
        let now = now_ms();
        let active = self.index.active.min(items.len().saturating_sub(1));
        let active_pages = self
            .home_at(active)
            .and_then(|c| self.card(c))
            .and_then(|c| match &c.meta {
                Meta::Ready(r) => Some(r.clone()),
                _ => None,
            })
            .map(|r| {
                r.pages
                    .iter()
                    .filter(|p| !default_page(&p.name))
                    .map(|p| p.name.clone())
                    .collect::<Vec<_>>()
                    .join(" · ")
            })
            .filter(|s| !s.is_empty());
        let mut entries: Vec<Entry> = Vec::new();
        for (gi, (name, rows)) in groups(&items).into_iter().enumerate() {
            entries.push(Entry::Header(name.map(|n| (n, rows.len())), gi));
            entries.extend(rows.into_iter().map(Entry::Row));
        }
        let shown = order(&items);
        if std::mem::take(&mut self.index.scroll_to) {
            let want = shown.get(active).copied();
            if let Some(flat) = entries
                .iter()
                .position(|e| matches!(e, Entry::Row(i) if Some(*i) == want))
            {
                self.index.scroll.scroll_to_item(flat);
            }
        }
        let display: HashMap<usize, usize> =
            shown.into_iter().enumerate().map(|(p, i)| (i, p)).collect();
        let mut col = div()
            .id("canvas-home-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.index.scroll)
            .flex()
            .flex_col()
            .pb(ui::sp(24.));
        for e in entries {
            match e {
                Entry::Header(head, gi) => {
                    let (label, color, n) = match head {
                        Some((n, c)) => (n, dot(gi), c),
                        None => (
                            t!("canvas-view-index-other").to_string(),
                            theme::text_faint(),
                            0,
                        ),
                    };
                    col = col.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(8.))
                            .pt(ui::sp(18.))
                            .pb(ui::sp(6.))
                            .child(div().size(px(6.)).rounded_full().bg(color))
                            .child(ui::overline(&label))
                            .when(n > 0, |d| {
                                d.child(ui::text(
                                    Type::Overline,
                                    theme::text_faint(),
                                    n.to_string(),
                                ))
                            }),
                    );
                }
                Entry::Row(i) => {
                    let c = &items[i];
                    let pos = display[&i];
                    let on = pos == active;
                    let id = c.id.clone();
                    let name = c.name.clone();
                    col = col.child(
                        div()
                            .id(("canvas-remote", i))
                            .map(|d| {
                                ui::labelled(
                                    d,
                                    gpui::Role::Button,
                                    t!("canvas-view-open-remote", name = name.clone()),
                                )
                            })
                            .relative()
                            .flex()
                            .flex_col()
                            .gap(ui::sp(2.))
                            .px(ui::sp(12.))
                            .py(ui::sp(7.))
                            .rounded(ui::rad(ui::RADIUS_SM))
                            .cursor_pointer()
                            .when(on, |d| {
                                d.bg(theme::fill_hover()).child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top(ui::sp(6.))
                                        .bottom(ui::sp(6.))
                                        .w(px(2.))
                                        .bg(theme::accent()),
                                )
                            })
                            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                if *hovered {
                                    this.set_active(pos, false, cx);
                                }
                            }))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(ui::sp(12.))
                                    .child(ui::text(
                                        Type::Mono,
                                        theme::text_faint(),
                                        format!("{:02}", pos + 1),
                                    ))
                                    .child(
                                        // an ellipsis needs a row that is not
                                        // baseline-aligned and a box that can shrink
                                        div().flex_1().min_w_0().overflow_hidden().child(
                                            ui::text(
                                                Type::Label,
                                                if on {
                                                    theme::text()
                                                } else {
                                                    theme::text_subtle()
                                                },
                                                name.clone(),
                                            )
                                            .w_full()
                                            .truncate()
                                            .when(on, |d| d.font_weight(gpui::FontWeight::MEDIUM)),
                                        ),
                                    )
                                    .child(ui::text(
                                        Type::Mono,
                                        theme::text_faint(),
                                        ago(c.updated_at, now),
                                    )),
                            )
                            .when(on, |d| {
                                d.when_some(active_pages.clone(), |d, pages| {
                                    d.child(
                                        div().pl(ui::sp(30.)).child(
                                            ui::text(Type::Caption, theme::text_subtle(), pages)
                                                .truncate(),
                                        ),
                                    )
                                })
                            })
                            // action: none, opens the canvas in this view.
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_remote(id.clone(), cx);
                                this.focus(window, cx);
                            })),
                    );
                }
            }
        }
        col.into_any_element()
    }

    /// The right pane: the active canvas's meta line, name, large cover and page strip.
    fn preview(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let pane = div()
            .id("canvas-home-preview")
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(ui::sp(14.))
            .px(ui::sp(36.))
            .pt(ui::sp(26.))
            .pb(ui::sp(24.))
            .overflow_y_scroll()
            .bg(theme::fill_raised())
            .border_l_1()
            .border_color(theme::border_subtle());
        let Some(c) = self.home_at(self.index.active).cloned() else {
            return pane.into_any_element();
        };
        let now = now_ms();
        let total = self
            .card(&c)
            .map(|c| match &c.meta {
                Meta::Ready(r) => r.pages.len().min(MAX_PAGES),
                _ => 0,
            })
            .unwrap_or(0);
        let width = self.index.strip.bounds().size.width.as_f32();
        if width <= 0. && total > 0 {
            // not painted yet: ask for another frame once it is
            cx.notify();
        }
        let pitch = TILE_W + TILE_GAP;
        let fits = (width + TILE_GAP) / pitch;
        let slots = if width <= 0. || total as f32 <= fits {
            total.max(1)
        } else {
            // room is kept for a chip at each end
            (((width - 2. * (CHIP_W + TILE_GAP) + TILE_GAP) / pitch) as usize).max(1)
        };
        let page = self.index.page;
        let first = &mut self.index.first;
        if page < *first {
            *first = page;
        } else if page >= *first + slots {
            *first = page + 1 - slots;
        }
        *first = (*first).min(total.saturating_sub(slots));
        let first = *first;
        let card = self.card(&c);
        let ready = match card.map(|c| &c.meta) {
            Some(Meta::Ready(r)) => Some(r.clone()),
            _ => None,
        };
        let failed = matches!(card.map(|c| &c.meta), Some(Meta::Failed));
        let page_id = ready
            .as_ref()
            .and_then(|r| r.pages.get(page))
            .map(|p| p.id.clone());
        let large = page_id
            .and_then(|p| card.and_then(|c| c.covers.get(&(p, true))))
            .cloned();
        let meta = format!(
            "{} · {} · {} · {}",
            t!("canvas-view-frames", count = c.frames),
            t!("canvas-view-pages", count = c.pages),
            ago(c.updated_at, now),
            c.id
        );
        let surface = |inner: gpui::AnyElement| {
            div()
                .w_full()
                .aspect_ratio(cover::LARGE.0 as f32 / cover::LARGE.1 as f32)
                .rounded(ui::rad(ui::RADIUS_LG))
                .border_1()
                .border_color(theme::border())
                .bg(theme::sunk())
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_center()
                .child(inner)
        };
        let no_pages = ready.as_ref().is_some_and(|r| r.pages.is_empty());
        let cover_el = match large {
            Some(image) => surface(
                img(image)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .into_any_element(),
            ),
            None if failed || no_pages => surface(
                ui::text(
                    Type::Caption,
                    theme::text_faint(),
                    t!("canvas-view-index-no-cover"),
                )
                .into_any_element(),
            ),
            None => surface(ui::spinner(16., theme::text_faint()).into_any_element()),
        };
        let mut strip = div()
            .id("canvas-home-strip")
            .w_full()
            .flex_none()
            .flex()
            .gap(ui::sp(12.))
            .items_start()
            .overflow_hidden()
            .track_scroll(&self.index.strip);
        let chip = |label: String| {
            div()
                .w(px(CHIP_W))
                .h(px(94.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(ui::rad(ui::RADIUS))
                .border_1()
                .border_color(theme::border_subtle())
                .child(ui::text(Type::Mono, theme::text_subtle(), label))
        };
        if let Some(r) = &ready {
            if first > 0 {
                strip = strip.child(chip(format!("‹{first}")));
            }
            for (i, p) in r.pages.iter().enumerate().skip(first).take(slots) {
                let thumb = card
                    .and_then(|c| c.covers.get(&(p.id.clone(), false)))
                    .cloned();
                let on = i == page;
                let name = p.name.clone();
                strip = strip.child(
                    div()
                        .id(("canvas-home-page", i))
                        .map(|d| {
                            ui::labelled(
                                d,
                                gpui::Role::Button,
                                t!("canvas-view-index-page", name = name.clone()),
                            )
                        })
                        .w(px(150.))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap(ui::sp(4.))
                        .cursor_pointer()
                        .child(
                            div()
                                .w(px(150.))
                                .h(px(94.))
                                .rounded(ui::rad(ui::RADIUS))
                                .border_1()
                                .border_color(if on { theme::accent() } else { theme::border() })
                                .bg(theme::sunk())
                                .overflow_hidden()
                                .when_some(thumb, |d, t| {
                                    d.child(img(t).size_full().object_fit(ObjectFit::Cover))
                                }),
                        )
                        .child(
                            ui::text(
                                Type::Caption,
                                if on {
                                    theme::text()
                                } else {
                                    theme::text_subtle()
                                },
                                p.name.clone(),
                            )
                            .truncate(),
                        )
                        .child(ui::text(
                            Type::Mono,
                            theme::text_faint(),
                            format!(
                                "P{:02} · {}",
                                i + 1,
                                t!("canvas-view-frames", count = p.frames)
                            ),
                        ))
                        // action: none, shows this page's preview in this view.
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.index.page = i;
                            this.want_page_covers(cx);
                            cx.notify();
                        })),
                );
            }
            let more = r.pages.len().saturating_sub(first + slots);
            if more > 0 {
                strip = strip.child(chip(format!("+{more}")));
            }
        }
        pane.child(ui::overline(&meta))
            .child(ui::text(Type::Title, theme::text(), c.name.clone()))
            .child(cover_el)
            .child(strip)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(name: &str) -> client::CanvasSummary {
        serde_json::from_value(serde_json::json!({"id": name, "name": name})).unwrap()
    }

    #[test]
    fn the_project_is_the_prefix_before_a_separator() {
        assert_eq!(project("Hello Pilates · Home"), Some("Hello Pilates"));
        assert_eq!(project("PoC - landing"), Some("PoC"));
        assert_eq!(project("Arakun (v2)"), Some("Arakun"));
        assert_eq!(project("Plain"), None);
    }

    #[test]
    fn projects_with_two_canvases_get_a_group_and_the_rest_go_last() {
        let items = [c("Solo · a"), c("PoC · 1"), c("Loose"), c("PoC · 2")];
        let g = groups(&items);
        assert_eq!(g[0], (Some("PoC".to_string()), vec![1, 3]));
        assert_eq!(g[1], (None, vec![0, 2]));
        assert_eq!(order(&items), vec![1, 3, 0, 2]);
    }

    #[test]
    fn default_page_names_are_hidden() {
        assert!(default_page("Page 12"));
        assert!(!default_page("Pricing"));
        assert!(!default_page("Page one"));
    }
}
