//! The "Clean up" dialog: what can be removed, whose build output can go and
//! what is kept, each with its reason and size, then what a cleanup did. The
//! window looks and cleans up (`shell::cleanup`); this shows it and says
//! which rows were picked.

use std::path::{Path, PathBuf};
use std::time::Instant;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window, div,
    point, px, relative,
};

use crate::cleanup::report::{Ended, Group, Kind, Outcome, Report, Row};
use crate::cleanup::size;
use crate::model::pretty_path;
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, Type, Typography as _, icon, motion};

/// The kept rows that show before "…and N more".
const KEPT_SHOWN: usize = 5;
const DIALOG_W: f32 = 640.;
/// The list keeps this height in every state, so the buttons stay under the
/// pointer while rows come and go. A short window shrinks it.
const LIST_H: f32 = 420.;
/// The column of the sizes, as wide as "128.0 GB".
const SIZE_W: f32 = 64.;
/// How many rows Page Up and Page Down pass.
const PAGE: isize = 6;
/// How wide the bars are that stand for rows to come, as a part of the row.
const BARS: [f32; 4] = [0.62, 0.48, 0.7, 0.4];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Stage {
    /// Rows still come in.
    #[default]
    Looking,
    /// All answered: the person picks.
    Ready,
    Cleaning,
    Ended,
}

/// What a group title stands over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Heading {
    Remove,
    BuildOutput,
    Kept,
    NotRemoved,
}

/// How a row shows.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Mark {
    /// A checkbox, on or off.
    Pick(bool),
    Kept,
    /// Picked, and its turn has not come.
    Waiting,
    /// The cleanup is at it now.
    Going,
    /// It stayed, and why.
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Item {
    Title(Heading, usize),
    Row(Row, Mark),
}

/// What the list draws, top to bottom.
#[derive(Debug, Default, PartialEq, Eq)]
struct Items {
    shown: Vec<Item>,
    /// The kept rows behind "…and N more".
    folded: Vec<Item>,
}

/// Where the keys are in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Spot {
    Row(PathBuf),
    /// "…and N more".
    More,
}

/// What a cleanup did in all.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub environments: usize,
    pub folders: usize,
    /// Environments that stay, without their build output.
    pub emptied: usize,
    pub branches: usize,
    pub freed: u64,
    pub stayed: usize,
}

impl Totals {
    pub fn of(outcomes: &[Outcome]) -> Totals {
        let mut t = Totals::default();
        for o in outcomes {
            let Ended::Done {
                freed,
                branch_deleted,
            } = o.ended
            else {
                t.stayed += 1;
                continue;
            };
            t.freed += freed;
            t.branches += usize::from(branch_deleted);
            match (o.row.group, o.row.kind) {
                (Group::BuildOutput, _) => t.emptied += 1,
                (_, Kind::LeftoverFolder) => t.folders += 1,
                _ => t.environments += 1,
            }
        }
        t
    }
}

/// The dialog's state, without the window.
#[derive(Default)]
struct Sheet {
    stage: Stage,
    report: Report,
    /// The rows the cleanup was started with, in its order.
    going: Vec<PathBuf>,
    outcomes: Vec<Outcome>,
    kept_open: bool,
    at: Option<Spot>,
}

impl Sheet {
    /// Every environment answered.
    fn looked(&mut self) {
        self.stage = Stage::Ready;
        self.report.sort();
    }

    fn toggle(&mut self, path: &Path) {
        if !matches!(self.stage, Stage::Looking | Stage::Ready) {
            return;
        }
        let rows = &mut self.report.rows;
        if let Some(row) = rows
            .iter_mut()
            .find(|r| r.path == path && r.group != Group::Kept)
        {
            row.picked = !row.picked;
        }
    }

    fn can_start(&self) -> bool {
        self.stage == Stage::Ready && self.report.picked().next().is_some()
    }

    /// Starts the cleanup: the picked rows, in the order they show.
    fn start(&mut self) -> Vec<Row> {
        if !self.can_start() {
            return Vec::new();
        }
        let picked: Vec<Row> = [Group::Remove, Group::BuildOutput]
            .into_iter()
            .flat_map(|g| self.report.group(g))
            .filter(|r| r.picked)
            .cloned()
            .collect();
        self.going = picked.iter().map(|r| r.path.clone()).collect();
        self.stage = Stage::Cleaning;
        picked
    }

    fn items(&self) -> Items {
        let mut out = Items::default();
        match self.stage {
            Stage::Looking | Stage::Ready => {
                for (group, heading) in [
                    (Group::Remove, Heading::Remove),
                    (Group::BuildOutput, Heading::BuildOutput),
                ] {
                    let rows = self.report.group(group);
                    out.titled(
                        heading,
                        rows.map(|r| Item::Row(r.clone(), Mark::Pick(r.picked))),
                    );
                }
                let kept = self.report.group(Group::Kept);
                out.titled(
                    Heading::Kept,
                    kept.map(|r| Item::Row(r.clone(), Mark::Kept)),
                );
                let kept = self.report.group(Group::Kept).count();
                let hidden = kept.saturating_sub(KEPT_SHOWN);
                out.folded = out.shown.split_off(out.shown.len() - hidden);
            }
            Stage::Cleaning => {
                for (group, heading) in [
                    (Group::Remove, Heading::Remove),
                    (Group::BuildOutput, Heading::BuildOutput),
                ] {
                    let rows = self.going.iter().enumerate().filter_map(|(i, path)| {
                        self.report
                            .group(group)
                            .find(|r| r.path == *path)
                            .and_then(|r| self.under_way(i, r))
                    });
                    out.titled(heading, rows);
                }
            }
            Stage::Ended => {
                let failed = self.outcomes.iter().filter_map(failed);
                out.titled(Heading::NotRemoved, failed);
            }
        }
        out
    }

    /// The `i`th row of the cleanup while it runs; none once it is done.
    fn under_way(&self, i: usize, row: &Row) -> Option<Item> {
        match self.outcomes.get(i) {
            Some(outcome) => failed(outcome),
            None if i == self.outcomes.len() => Some(Item::Row(row.clone(), Mark::Going)),
            None => Some(Item::Row(row.clone(), Mark::Waiting)),
        }
    }

    /// Shows or folds the kept rows behind "…and N more".
    fn unfold(&mut self) {
        self.kept_open = !self.kept_open;
        self.at = match self.items().folded.first() {
            Some(Item::Row(r, _)) if self.kept_open => Some(Spot::Row(r.path.clone())),
            _ => Some(Spot::More),
        };
    }

    /// Whether the keys are on a row that is still unfolding.
    fn at_unfolding(&self) -> bool {
        let folded = self.items().folded;
        self.kept_open
            && (folded.iter()).any(
                |i| matches!((i, &self.at), (Item::Row(r, _), Some(Spot::Row(p))) if r.path == *p),
            )
    }

    /// Moves the keys `by` rows, over the titles.
    fn step(&mut self, by: isize) {
        let items = self.items();
        let row = |i: &Item| match i {
            Item::Row(r, _) => Some(Spot::Row(r.path.clone())),
            Item::Title(..) => None,
        };
        let mut stops: Vec<Spot> = items.shown.iter().filter_map(row).collect();
        if self.kept_open {
            stops.extend(items.folded.iter().filter_map(row));
        }
        if !items.folded.is_empty() {
            stops.push(Spot::More);
        }
        let at = self
            .at
            .as_ref()
            .and_then(|at| stops.iter().position(|s| s == at));
        let to = match at {
            Some(at) => at.saturating_add_signed(by),
            None if by < 0 => stops.len().saturating_add_signed(by),
            None => 0usize.saturating_add_signed(by - 1),
        };
        self.at = stops.get(to.min(stops.len().saturating_sub(1))).cloned();
    }
}

impl Items {
    /// `rows` under their title, or nothing when there are none.
    fn titled(&mut self, heading: Heading, rows: impl Iterator<Item = Item>) {
        let at = self.shown.len();
        self.shown.extend(rows);
        let count = self.shown.len() - at;
        if count > 0 {
            self.shown.insert(at, Item::Title(heading, count));
        }
    }
}

fn failed(outcome: &Outcome) -> Option<Item> {
    match &outcome.ended {
        Ended::Done { .. } => None,
        Ended::NotDone { why } => Some(Item::Row(outcome.row.clone(), Mark::Failed(why.clone()))),
    }
}

/// How far the list scrolls so what lies from `top` to `bottom` in it shows,
/// clear of the `head` tall title stuck to its top.
fn reveal(scrolled: f32, view: f32, head: f32, top: f32, bottom: f32) -> f32 {
    if top - head < scrolled {
        (top - head).max(0.)
    } else {
        scrolled.max(bottom - view)
    }
}

/// Which of `titles`, by top and height in the list, sticks to its top when
/// it is `scrolled` this far, and how far the next one has pushed it up.
fn stuck(titles: &[(f32, f32)], scrolled: f32) -> Option<(usize, f32)> {
    let at = titles.iter().rposition(|(top, _)| *top <= scrolled)?;
    let (top, height) = titles[at];
    if top == scrolled {
        return None;
    }
    let next = titles.get(at + 1).map_or(f32::MAX, |(top, _)| *top);
    Some((at, (scrolled + height - next).max(0.)))
}

pub enum CleanUpEvent {
    /// Clean up these rows, in this order.
    Start(Vec<Row>),
    /// Show this folder in the system's file manager.
    Reveal(PathBuf),
    Dismissed,
}

/// Where the list's titles and rows are among its children, as drawn last.
#[derive(Default)]
struct Laid {
    titles: Vec<(Heading, usize, usize)>,
    spots: Vec<(Spot, usize)>,
}

/// The list easing to where the keys went.
struct Travel {
    from: f32,
    since: Instant,
}

pub struct CleanUpDialog {
    sheet: Sheet,
    focus: FocusHandle,
    /// The keys moved last, not the pointer: the row they are on shows it.
    keyed: bool,
    scroll: ScrollHandle,
    laid: Laid,
    travel: Option<Travel>,
    rows: motion::Rows<Item>,
    folds: motion::Folds,
    /// Reads the rows as they come. Dropped with the dialog, which ends the look.
    look: Option<Task<()>>,
}

impl EventEmitter<CleanUpEvent> for CleanUpDialog {}

impl Focusable for CleanUpDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl CleanUpDialog {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            sheet: Sheet::default(),
            focus,
            keyed: window.last_input_was_keyboard(),
            scroll: ScrollHandle::new(),
            laid: Laid::default(),
            travel: None,
            rows: motion::Rows::default(),
            folds: motion::Folds::default(),
            look: None,
        }
    }

    /// `look` hands over the rows with [`Self::add`], then says
    /// [`Self::looked`].
    pub fn look(&mut self, look: Task<()>) {
        self.look = Some(look);
    }

    pub fn add(&mut self, row: Row, cx: &mut Context<Self>) {
        self.sheet.report.rows.push(row);
        cx.notify();
    }

    pub fn looked(&mut self, cx: &mut Context<Self>) {
        self.sheet.looked();
        if self.keyed && self.sheet.at.is_none() {
            self.sheet.step(1);
        }
        cx.notify();
    }

    pub fn went(&mut self, outcome: Outcome, cx: &mut Context<Self>) {
        self.sheet.outcomes.push(outcome);
        cx.notify();
    }

    pub fn ended(&mut self, cx: &mut Context<Self>) {
        self.sheet.stage = Stage::Ended;
        self.sheet.at = None;
        self.scroll.set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = self.sheet.start();
        if picked.is_empty() {
            return;
        }
        // The button that may have the focus goes away.
        window.focus(&self.focus, cx);
        self.sheet.at = None;
        self.go(cx);
        cx.emit(CleanUpEvent::Start(picked));
    }

    /// Enter: the button at the bottom right.
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sheet.stage == Stage::Ended || self.nothing() {
            cx.emit(CleanUpEvent::Dismissed);
        } else {
            self.start(window, cx);
        }
    }

    /// All answered, and none of it can go.
    fn nothing(&self) -> bool {
        self.sheet.stage == Stage::Ready
            && !self
                .sheet
                .report
                .rows
                .iter()
                .any(|r| r.group != Group::Kept)
    }

    fn unfold(&mut self, cx: &mut Context<Self>) {
        self.sheet.unfold();
        self.go(cx);
    }

    /// Eases the list to where the keys are now, or to its top when they are
    /// nowhere.
    fn go(&mut self, cx: &mut Context<Self>) {
        self.travel = Some(Travel {
            from: self.scrolled(),
            since: Instant::now(),
        });
        cx.notify();
    }

    fn key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.modifiers.modified() {
            return;
        }
        let by = match ev.keystroke.key.as_str() {
            "escape" => {
                cx.emit(CleanUpEvent::Dismissed);
                cx.stop_propagation();
                return;
            }
            "enter" if !ev.is_held => {
                self.confirm(window, cx);
                cx.stop_propagation();
                return;
            }
            "space" if !ev.is_held => {
                match self.sheet.at.clone() {
                    Some(Spot::Row(path)) => self.sheet.toggle(&path),
                    Some(Spot::More) => self.unfold(cx),
                    None => {}
                }
                0
            }
            "up" => -1,
            "down" => 1,
            "pageup" => -PAGE,
            "pagedown" => PAGE,
            "home" => isize::MIN,
            "end" => isize::MAX,
            _ => return,
        };
        cx.stop_propagation();
        window.focus(&self.focus, cx);
        self.keyed = true;
        if by != 0 {
            self.sheet.step(by);
            self.go(cx);
        }
        cx.notify();
    }

    fn scrolled(&self) -> f32 {
        -f32::from(self.scroll.offset().y)
    }

    /// The top and height in the list of its `ix`th child.
    fn place(&self, ix: usize) -> Option<(f32, f32)> {
        let b = self.scroll.bounds_for_item(ix)?;
        let top = b.top() - self.scroll.bounds().top();
        Some((top.into(), b.size.height.into()))
    }

    /// One frame of the way to the row the keys are on.
    fn travel(&mut self, window: &Window, cx: &App) {
        let Some(Travel { from, since }) = self.travel else {
            return;
        };
        let at = match &self.sheet.at {
            None => Some((0., 0.)),
            Some(at) => {
                (self.laid.spots.iter().find(|(s, _)| s == at)).and_then(|(_, ix)| self.place(*ix))
            }
        };
        let Some((top, height)) = at else {
            // An unfolding row has its own place once the fold is open.
            self.travel = self.sheet.at_unfolding().then(|| {
                window.request_animation_frame();
                Travel {
                    from,
                    since: Instant::now(),
                }
            });
            return;
        };
        let head = (self.laid.titles.first()).and_then(|t| self.place(t.2));
        let to = reveal(
            from,
            self.scroll.bounds().size.height.into(),
            head.map_or(0., |(_, h)| h),
            top,
            top + height,
        )
        .min(self.scroll.max_offset().y.into());
        let t = match cx.reduce_motion() {
            true => 1.,
            false => (since.elapsed().as_secs_f32() / motion::FAST.as_secs_f32()).min(1.),
        };
        let y = from + (to - from) * motion::ease_out(t);
        self.scroll.set_offset(point(px(0.), px(-y)));
        if t < 1. {
            window.request_animation_frame();
        } else {
            self.travel = None;
        }
    }

    /// The title of the rows at the top of the list, over the list.
    fn stuck_title(&self) -> Option<AnyElement> {
        let places: Vec<(f32, f32)> = (self.laid.titles.iter())
            .map(|t| self.place(t.2))
            .collect::<Option<_>>()?;
        let (at, up) = stuck(&places, self.scrolled())?;
        let (heading, count, _) = self.laid.titles[at];
        Some(
            div()
                .absolute()
                .top(px(-up))
                .left_0()
                .w_full()
                .block_mouse_except_scroll()
                .child(title(heading, count))
                .into_any_element(),
        )
    }

    fn row(&self, row: &Row, mark: &Mark, leaving: bool, cx: &mut Context<Self>) -> AnyElement {
        let key = row.path.display().to_string();
        let name: SharedString = row.branch.clone().unwrap_or_else(|| row.name()).into();
        let folder = row.branch.is_some().then(|| self.folder(row));
        let reason: SharedString = match mark {
            Mark::Failed(why) => why.clone().into(),
            Mark::Going if row.group == Group::BuildOutput => t!("clean-up-emptying"),
            Mark::Going => t!("clean-up-removing"),
            _ => match row.unused_days {
                Some(days) if row.group == Group::BuildOutput => {
                    t!("clean-up-unused", reason = &row.reason, days = days)
                }
                _ => row.reason.clone().into(),
            },
        };
        let size: SharedString = size::label(match row.group {
            Group::Kept => row.size,
            _ => row.frees(),
        })
        .into();
        let on = match mark {
            Mark::Pick(on) => Some(*on),
            Mark::Waiting | Mark::Going => Some(true),
            Mark::Kept | Mark::Failed(_) => None,
        };
        let picks = matches!(mark, Mark::Pick(_));
        let at = matches!(&self.sheet.at, Some(Spot::Row(p)) if *p == row.path);
        let rest = match at && self.keyed {
            true => theme::fill_selected(),
            false => gpui::transparent_black(),
        };
        let path = row.path.clone();
        div()
            .id(SharedString::from(match leaving {
                true => format!("clean-up-out-{key}"),
                false => format!("clean-up-{key}"),
            }))
            .map(|d| {
                let said = t!(
                    "clean-up-row",
                    name = &*name,
                    reason = &*reason,
                    size = &*size
                );
                match on {
                    Some(on) => ui::labelled(d, Role::CheckBox, said)
                        .aria_toggled(ui::toggled(on))
                        .aria_disabled(!picks),
                    None => ui::labelled(d, Role::ListItem, said),
                }
            })
            .when(at, |d| d.aria_active_descendant())
            .relative()
            .flex()
            .items_start()
            .gap(ui::sp(12.))
            .px(ui::sp(16.))
            .py(ui::sp(8.))
            .map(|d| match picks {
                true => d.cursor_pointer().child(ui::hover_fill(
                    motion::Fills::new(rest, theme::fill_hover()),
                    px(0.),
                )),
                false => d.bg(rest),
            })
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w(px(16.))
                    .pt(ui::sp(2.))
                    .when_some(on, |d, on| {
                        d.child(ui::check_box(on).when(!picks, |d| d.opacity(0.4)))
                    })
                    .when(matches!(mark, Mark::Failed(_)), |d| {
                        d.child(icon("alert-circle", 14.).text_color(theme::error()))
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(ui::sp(2.))
                    .child(
                        div()
                            .id("name")
                            .flex()
                            .items_baseline()
                            .gap(ui::sp(8.))
                            .min_w_0()
                            .tooltip(ui::tip_text(pretty_path(&row.path)))
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis_middle()
                                    .ty(Type::Body)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(match mark {
                                        Mark::Kept => theme::text_muted(),
                                        _ => theme::text(),
                                    })
                                    .child(name),
                            )
                            .when_some(folder, |d, folder| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .max_w(relative(0.45))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis_middle()
                                        .ty(Type::Mono)
                                        .text_color(theme::text_subtle())
                                        .child(folder),
                                )
                            }),
                    )
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(match mark {
                                Mark::Failed(_) => theme::error().into(),
                                _ => theme::text_subtle(),
                            })
                            .child(reason),
                    ),
            )
            .when(
                row.kind == Kind::LeftoverFolder && *mark == Mark::Kept,
                |d| {
                    d.child(
                        ui::icon_button("reveal", "folder-open", 14., t!("menu-reveal"))
                            // action: none, it shows this row's folder outside Arakun.
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(CleanUpEvent::Reveal(path.clone()));
                            })),
                    )
                },
            )
            .child(
                div()
                    .flex_none()
                    .min_w(px(SIZE_W))
                    .pt(ui::sp(2.))
                    .text_right()
                    .ty(Type::Mono)
                    .text_color(theme::text_subtle())
                    .child(size),
            )
            .when(picks && !leaving, |d| {
                let path = row.path.clone();
                // a11y: the row has its checkbox role above.
                // action: none, it picks a row of this dialog.
                d.on_click(cx.listener(move |this, _, window, cx| {
                    this.keyed = false;
                    this.sheet.at = Some(Spot::Row(path.clone()));
                    this.sheet.toggle(&path);
                    window.focus(&this.focus, cx);
                    cx.notify();
                }))
            })
            .into_any_element()
    }

    /// The name of its folder, after its project when the list has several.
    fn folder(&self, row: &Row) -> SharedString {
        let rows = &self.sheet.report.rows;
        match rows.iter().all(|r| r.repo == row.repo) {
            true => row.name().into(),
            false => format!("{}/{}", row.project, row.name()).into(),
        }
    }

    fn more_row(&self, hidden: usize, cx: &mut Context<Self>) -> AnyElement {
        let open = self.sheet.kept_open;
        let label = match open {
            true => t!("clean-up-fewer"),
            false => t!("clean-up-more", count = hidden),
        };
        let at = self.sheet.at == Some(Spot::More);
        let rest = match at && self.keyed {
            true => theme::fill_selected(),
            false => gpui::transparent_black(),
        };
        ui::labelled(div().id("clean-up-more"), Role::Button, label.clone())
            .aria_expanded(open)
            .when(at, |d| d.aria_active_descendant())
            .relative()
            .flex()
            .items_center()
            .gap(ui::sp(12.))
            .px(ui::sp(16.))
            .py(ui::sp(8.))
            .cursor_pointer()
            .child(ui::hover_fill(
                motion::Fills::new(rest, theme::fill_hover()),
                px(0.),
            ))
            .child(
                div()
                    .flex()
                    .justify_center()
                    .w(px(16.))
                    .child(ui::fold_arrow(f32::from(u8::from(open)), 12.)),
            )
            .child(ui::text(Type::Body, theme::text_subtle(), label))
            // action: none, it unfolds a part of this dialog.
            .on_click(cx.listener(|this, _, window, cx| {
                this.keyed = false;
                window.focus(&this.focus, cx);
                this.unfold(cx);
            }))
            .into_any_element()
    }

    /// What the list says above its rows, when it has something to say.
    fn notice(&self) -> Option<AnyElement> {
        let (mark, title, body) = if self.sheet.stage == Stage::Ended {
            let (title, body) = said(&Totals::of(&self.sheet.outcomes));
            ("tick02", title, body)
        } else if self.nothing() {
            let body = match self.sheet.report.rows.is_empty() {
                true => t!("clean-up-no-environments"),
                false => t!("clean-up-nothing-body"),
            };
            ("tick02", t!("clean-up-nothing"), body)
        } else {
            return None;
        };
        let el = div().child(ui::empty_state(mark, &title, &body, None));
        Some(motion::fade_in(el, "clean-up-notice", motion::BASE).into_any_element())
    }

    /// The list's children, and in `laid` where each is.
    fn children(&mut self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut laid = Laid::default();
        let mut out: Vec<AnyElement> = self.notice().into_iter().collect();
        let Items { shown, folded } = self.sheet.items();
        // What stayed is another list than what was picked.
        let list = match self.sheet.stage {
            Stage::Ended => "ended",
            _ => "rows",
        };
        let keyed = shown.into_iter().map(|i| (i.key(), i)).collect();
        for at in self.rows.track(list, keyed) {
            let part = match &at.row {
                Item::Title(heading, count) => {
                    if !at.leaving {
                        laid.titles.push((*heading, *count, out.len()));
                    }
                    title(*heading, *count)
                }
                Item::Row(row, mark) => {
                    if !at.leaving {
                        laid.spots.push((Spot::Row(row.path.clone()), out.len()));
                    }
                    self.row(row, mark, at.leaving, cx)
                }
            };
            let part = match at.leaving {
                true => motion::inert(part),
                false => part,
            };
            out.push(at.draw(0., vec![part]));
        }
        if !folded.is_empty() {
            let fold = self.folds.track("kept", self.sheet.kept_open);
            if fold.drawn() {
                let rows = (folded.iter())
                    .filter_map(|i| match i {
                        Item::Row(row, mark) => Some(self.row(row, mark, false, cx)),
                        Item::Title(..) => None,
                    })
                    .collect();
                let first = out.len();
                out.extend(fold.rows(0., rows));
                // While it moves they are one block.
                if out.len() - first == folded.len() {
                    laid.spots.extend(folded.iter().enumerate().filter_map(
                        |(i, item)| match item {
                            Item::Row(row, _) => Some((Spot::Row(row.path.clone()), first + i)),
                            Item::Title(..) => None,
                        },
                    ));
                }
            }
            laid.spots.push((Spot::More, out.len()));
            out.push(self.more_row(folded.len(), cx));
        }
        if self.sheet.stage == Stage::Looking {
            let to_come = BARS.len().saturating_sub(self.sheet.report.rows.len());
            out.extend(BARS.into_iter().take(to_come.max(1)).map(bar));
        }
        self.rows.drawn(window);
        self.folds.drawn(window);
        self.laid = laid;
        out
    }

    /// The line under the title.
    fn subtitle(&self) -> SharedString {
        let rows = &self.sheet.report.rows;
        match self.sheet.stage {
            Stage::Looking => t!("clean-up-looking"),
            Stage::Ready => t!(
                "clean-up-found",
                count = rows.len(),
                size = size::label(rows.iter().map(|r| r.size).sum())
            ),
            Stage::Cleaning => t!(
                "clean-up-progress",
                done = self.sheet.outcomes.len(),
                count = self.sheet.going.len()
            ),
            Stage::Ended => t!(
                "clean-up-ended",
                done = self.sheet.outcomes.len() - Totals::of(&self.sheet.outcomes).stayed,
                count = self.sheet.going.len()
            ),
        }
    }

    fn footer(&self, cx: &mut Context<Self>) -> gpui::Div {
        let stage = self.sheet.stage;
        let picks = matches!(stage, Stage::Looking | Stage::Ready) && !self.nothing();
        let picked = self.sheet.report.picked().count();
        let note = match stage {
            Stage::Looking => Some(t!("clean-up-looking-note")),
            Stage::Ready if picks => Some(t!("clean-up-picked", count = picked)),
            Stage::Cleaning => Some(t!("clean-up-close-note")),
            _ => None,
        };
        let go = match picked {
            0 => t!("clean-up-start-none"),
            _ => t!(
                "clean-up-start",
                size = size::label(self.sheet.report.frees())
            ),
        };
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(ui::sp(8.))
            .px(ui::sp(16.))
            .py(ui::sp(12.))
            .child(
                div()
                    .flex_1()
                    .min_w(px(120.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .children(note),
            )
            .child(
                ui::button(
                    "clean-up-dismiss",
                    match picks {
                        true => t!("dialog-cancel"),
                        false => t!("clean-up-close"),
                    },
                    match picks {
                        true => ButtonKind::Ghost,
                        false => ButtonKind::Outline,
                    },
                    true,
                )
                // action: none, it closes this dialog.
                .on_click(cx.listener(|_, _, _, cx| cx.emit(CleanUpEvent::Dismissed))),
            )
            .when(picks, |d| {
                let on = self.sheet.can_start();
                d.child(
                    ui::button("clean-up-start", go, ButtonKind::Primary, on)
                        .aria_disabled(!on)
                        // action: none, it acts on what is picked in this dialog.
                        .on_click(cx.listener(|this, _, window, cx| this.start(window, cx))),
                )
            })
    }

    /// What a screen reader says as the dialog goes from one state to the next.
    fn announced(&self) -> SharedString {
        match self.sheet.stage {
            Stage::Looking => SharedString::default(),
            Stage::Ready if self.nothing() => t!("clean-up-nothing"),
            Stage::Ready | Stage::Cleaning => self.subtitle(),
            Stage::Ended => {
                let (title, body) = said(&Totals::of(&self.sheet.outcomes));
                format!("{title}. {body}").into()
            }
        }
    }
}

impl Item {
    /// What it is among the list's rows from one frame to the next.
    fn key(&self) -> SharedString {
        match self {
            Item::Title(heading, _) => format!("{heading:?}").into(),
            Item::Row(row, _) => row.path.display().to_string().into(),
        }
    }
}

fn title(heading: Heading, count: usize) -> AnyElement {
    let name = match heading {
        Heading::Remove => t!("clean-up-group-remove"),
        Heading::BuildOutput => t!("clean-up-group-build-output"),
        Heading::Kept => t!("clean-up-group-kept"),
        Heading::NotRemoved => t!("clean-up-group-not-removed"),
    };
    div()
        .flex()
        .items_baseline()
        .gap(ui::sp(6.))
        .px(ui::sp(16.))
        .pt(ui::sp(12.))
        .pb(ui::sp(6.))
        .bg(theme::dialog())
        .child(ui::overline(&name))
        .child(ui::text(
            Type::Overline,
            theme::text_faint(),
            count.to_string(),
        ))
        .into_any_element()
}

/// Stands for a row to come.
fn bar(width: f32) -> AnyElement {
    let bar = || {
        div()
            .h(px(10.))
            .rounded(ui::rad(ui::RADIUS_SM))
            .bg(theme::fill_raised())
    };
    div()
        .flex()
        .justify_between()
        .gap(ui::sp(12.))
        .pl(ui::sp(16.))
        .pr(ui::sp(16.))
        .py(ui::sp(16.))
        .child(div().flex_none().w(px(16.)))
        .child(div().flex_1().min_w_0().child(bar().w(relative(width))))
        .child(bar().flex_none().w(px(48.)))
        .into_any_element()
}

/// What a cleanup did, as a title and the line under it.
pub fn said(t: &Totals) -> (SharedString, SharedString) {
    let size = size::label(t.freed);
    if t.environments + t.folders == 0 {
        return match t.emptied {
            0 => (t!("clean-up-did-nothing"), t!("clean-up-did-nothing-body")),
            n => (
                t!("cleanup-freed-build-output", size = size),
                t!("clean-up-did-empty-body", count = n),
            ),
        };
    }
    let title = match (t.environments, t.folders) {
        (n, 0) => t!("clean-up-did-remove", count = n),
        (0, n) => t!("cleanup-removed-leftovers", count = n),
        (n, folders) => t!("clean-up-did-remove-both", count = n, folders = folders),
    };
    let body = t!(
        "clean-up-did-remove-body",
        size = size,
        branches = t.branches,
        emptied = t.emptied
    );
    (title, body)
}

impl Render for CleanUpDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.travel(window, cx);
        let stuck = self.stuck_title();
        let children = self.children(window, cx);
        ui::modal_panel("clean-up", DIALOG_W, t!("clean-up-title"))
            .on_key_down(cx.listener(Self::key))
            .child(ui::announcer(self.sheet.stage as u64, self.announced()))
            .child(
                ui::modal_header(
                    t!("clean-up-title"),
                    Some(self.subtitle()),
                    ui::close_button("clean-up-x")
                        // action: none, it closes this dialog.
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(CleanUpEvent::Dismissed))),
                )
                .pb(ui::sp(12.)),
            )
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .h(px(LIST_H))
                    .min_h_0()
                    .overflow_hidden()
                    .border_t_1()
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .child(
                        div()
                            .id("clean-up-list")
                            .role(Role::Group)
                            .aria_label(t!("clean-up-list"))
                            .track_focus(&self.focus)
                            .tab_index(0)
                            .track_scroll(&self.scroll)
                            .on_scroll(cx.listener(|this, _, _, _| this.travel = None))
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .children(children),
                    )
                    .children(stuck),
            )
            .child(self.footer(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, group: Group) -> Row {
        Row {
            group,
            kind: Kind::Environment,
            project: "arakun".into(),
            repo: "/code/arakun".into(),
            path: Path::new("/envs").join(name),
            branch: Some(format!("feat/{name}")),
            size: 900,
            build_output: 700,
            unused_days: Some(5),
            reason: "Because.".into(),
            picked: group != Group::Kept,
        }
    }

    fn sheet(rows: Vec<Row>) -> Sheet {
        let mut s = Sheet {
            report: Report { rows },
            ..Sheet::default()
        };
        s.looked();
        s
    }

    fn path(name: &str) -> PathBuf {
        Path::new("/envs").join(name)
    }

    fn done(row: Row) -> Outcome {
        let freed = row.frees();
        Outcome {
            row,
            ended: Ended::Done {
                freed,
                branch_deleted: false,
            },
        }
    }

    fn not_done(row: Row, why: &str) -> Outcome {
        Outcome {
            row,
            ended: Ended::NotDone { why: why.into() },
        }
    }

    /// "Remove 2, a+, b-, Kept 1, c": the list as a line.
    fn line(items: &[Item]) -> String {
        let words: Vec<String> = items
            .iter()
            .map(|i| match i {
                Item::Title(h, n) => format!("{h:?} {n}"),
                Item::Row(r, m) => match m {
                    Mark::Pick(true) => format!("{}+", r.name()),
                    Mark::Pick(false) => format!("{}-", r.name()),
                    Mark::Kept => r.name(),
                    Mark::Waiting => format!("{}…", r.name()),
                    Mark::Going => format!("{}>", r.name()),
                    Mark::Failed(why) => format!("{}!{why}", r.name()),
                },
            })
            .collect();
        words.join(", ")
    }

    #[test]
    fn rows_show_under_their_group_and_an_empty_group_has_no_title() {
        let s = sheet(vec![
            row("k", Group::Kept),
            row("a", Group::Remove),
            row("b", Group::Remove),
        ]);
        assert_eq!(line(&s.items().shown), "Remove 2, a+, b+, Kept 1, k");
        assert!(s.items().folded.is_empty());
    }

    #[test]
    fn five_kept_rows_show_and_the_rest_are_folded() {
        let kept = |n: usize| (0..n).map(|i| row(&format!("k{i}"), Group::Kept)).collect();
        let five = sheet(kept(5)).items();
        assert_eq!((five.shown.len(), five.folded.len()), (6, 0));
        let seven = sheet(kept(7)).items();
        assert_eq!(line(&seven.shown), "Kept 7, k0, k1, k2, k3, k4");
        assert_eq!(line(&seven.folded), "k5, k6");
    }

    #[test]
    fn the_largest_come_first_once_all_answered() {
        let mut small = row("small", Group::Remove);
        small.size = 1;
        let mut s = Sheet::default();
        s.report.rows = vec![small, row("big", Group::Remove)];
        assert_eq!(line(&s.items().shown), "Remove 2, small+, big+");
        s.looked();
        assert_eq!(line(&s.items().shown), "Remove 2, big+, small+");
    }

    #[test]
    fn it_starts_once_all_answered_and_something_is_picked() {
        let mut s = Sheet::default();
        s.report.rows = vec![row("a", Group::Remove)];
        assert!(!s.can_start(), "still looking");
        s.looked();
        assert!(s.can_start());
        s.toggle(&path("a"));
        assert!(!s.can_start(), "nothing picked");
        assert_eq!(s.start(), Vec::new());
        assert_eq!(s.stage, Stage::Ready);
    }

    #[test]
    fn a_kept_row_can_not_be_picked() {
        let mut s = sheet(vec![row("k", Group::Kept)]);
        s.toggle(&path("k"));
        assert_eq!(line(&s.items().shown), "Kept 1, k");
        assert!(!s.can_start());
    }

    #[test]
    fn picks_hold_still_once_it_cleans_up() {
        let mut s = sheet(vec![row("a", Group::Remove), row("b", Group::Remove)]);
        s.toggle(&path("b"));
        assert_eq!(s.start().len(), 1);
        s.toggle(&path("a"));
        s.toggle(&path("b"));
        assert_eq!(line(&s.items().shown), "Remove 1, a>");
        assert!(!s.can_start(), "it runs once");
    }

    #[test]
    fn rows_go_as_they_are_done_and_one_that_failed_says_why() {
        let (a, b) = (row("a", Group::Remove), row("b", Group::Remove));
        let mut big = row("o", Group::BuildOutput);
        big.size = 5000;
        let mut s = sheet(vec![
            a.clone(),
            big.clone(),
            b.clone(),
            row("k", Group::Kept),
        ]);
        let order: Vec<String> = s.start().iter().map(Row::name).collect();
        assert_eq!(order, ["a", "b", "o"], "in the order they show");
        assert_eq!(
            line(&s.items().shown),
            "Remove 2, a>, b…, BuildOutput 1, o…"
        );
        s.outcomes.push(done(a));
        assert_eq!(line(&s.items().shown), "Remove 1, b>, BuildOutput 1, o…");
        s.outcomes.push(not_done(b, "busy"));
        assert_eq!(
            line(&s.items().shown),
            "Remove 1, b!busy, BuildOutput 1, o>"
        );
        s.outcomes.push(done(big));
        s.stage = Stage::Ended;
        assert_eq!(line(&s.items().shown), "NotRemoved 1, b!busy");
    }

    #[test]
    fn a_failed_row_shows_what_the_last_check_found() {
        let a = row("a", Group::Remove);
        let mut s = sheet(vec![a.clone()]);
        s.start();
        let grown = Row { size: 2000, ..a };
        s.outcomes.push(not_done(grown, "changed"));
        let Item::Row(r, _) = &s.items().shown[1] else {
            panic!("a row");
        };
        assert_eq!(r.size, 2000);
    }

    #[test]
    fn totals_tell_environments_folders_and_build_output_apart() {
        let merged = Outcome {
            ended: Ended::Done {
                freed: 900,
                branch_deleted: true,
            },
            row: row("a", Group::Remove),
        };
        let folder = Row {
            kind: Kind::LeftoverFolder,
            ..row("f", Group::Remove)
        };
        let all = [
            merged,
            done(folder),
            done(row("o", Group::BuildOutput)),
            not_done(row("b", Group::Remove), "busy"),
        ];
        assert_eq!(
            Totals::of(&all),
            Totals {
                environments: 1,
                folders: 1,
                emptied: 1,
                branches: 1,
                freed: 900 + 900 + 700,
                stayed: 1,
            }
        );
    }

    #[test]
    fn the_keys_pass_every_row_and_stop_at_the_ends() {
        let mut rows = vec![row("a", Group::Remove)];
        rows.extend((0..7).map(|i| row(&format!("k{i}"), Group::Kept)));
        let mut s = sheet(rows);
        s.step(1);
        assert_eq!(s.at, Some(Spot::Row(path("a"))));
        s.step(-1);
        assert_eq!(s.at, Some(Spot::Row(path("a"))));
        s.step(100);
        assert_eq!(s.at, Some(Spot::More), "past the five that show");
        s.kept_open = true;
        s.step(-1);
        assert_eq!(s.at, Some(Spot::Row(path("k6"))));
    }

    #[test]
    fn the_keys_start_at_the_end_going_up_and_over_when_their_row_went() {
        let mut s = sheet(vec![row("a", Group::Remove), row("b", Group::Remove)]);
        s.step(-1);
        assert_eq!(s.at, Some(Spot::Row(path("b"))));
        s.report.rows.pop();
        s.step(1);
        assert_eq!(s.at, Some(Spot::Row(path("a"))));
        for (by, name) in [(isize::MIN, "a"), (isize::MAX, "c")] {
            let all = ["a", "b", "c"].map(|n| row(n, Group::Remove));
            let mut s = sheet(all.into());
            s.step(by);
            assert_eq!(s.at, Some(Spot::Row(path(name))), "Home or End first");
        }
        let mut none = sheet(Vec::new());
        none.step(1);
        assert_eq!(none.at, None);
    }

    #[test]
    fn unfolding_puts_the_keys_on_the_first_row_that_came() {
        let mut s = sheet((0..7).map(|i| row(&format!("k{i}"), Group::Kept)).collect());
        s.step(100);
        s.unfold();
        assert_eq!(s.at, Some(Spot::Row(path("k5"))));
        s.step(100);
        s.unfold();
        assert_eq!((s.kept_open, &s.at), (false, &Some(Spot::More)));
    }

    #[test]
    fn a_row_scrolls_into_view_clear_of_the_title() {
        // In view already.
        assert_eq!(reveal(100., 400., 30., 140., 190.), 100.);
        // Under the stuck title.
        assert_eq!(reveal(100., 400., 30., 110., 160.), 80.);
        // Below the end of the view.
        assert_eq!(reveal(100., 400., 30., 480., 530.), 130.);
        // The first row brings its title back too.
        assert_eq!(reveal(100., 400., 30., 30., 80.), 0.);
    }

    #[test]
    fn the_title_of_the_rows_at_the_top_sticks_and_the_next_pushes_it() {
        let titles = [(0., 30.), (300., 30.)];
        assert_eq!(stuck(&titles, 0.), None, "it is in its place");
        assert_eq!(stuck(&titles, 100.), Some((0, 0.)));
        assert_eq!(stuck(&titles, 280.), Some((0, 10.)));
        assert_eq!(stuck(&titles, 300.), None);
        assert_eq!(stuck(&titles, 301.), Some((1, 0.)));
        assert_eq!(stuck(&[], 10.), None);
        assert_eq!(stuck(&[(200., 30.)], 100.), None, "rows above it have none");
    }
}
