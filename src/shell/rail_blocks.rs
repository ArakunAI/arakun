//! The rail's segments and pieces (`crate::sidebar`): drawing each one as the
//! user arranged it, in full or narrowed to icons.

use crate::ui::Type;

use gpui::Point;

use super::*;
use crate::sidebar::{Collapse, Item, Mode, Opt, Piece, Section, View};
use crate::t;

/// A count on a rail row. Most counts are plain gray numbers; a failure or
/// something waiting on the user keeps its color, with a dot.
#[derive(Clone, Copy)]
pub(super) struct Badge {
    count: usize,
    /// The color of a count that matters; `None` draws it gray.
    color: Option<Hsla>,
    /// A failure, or something waiting on the user.
    urgent: bool,
}

impl Badge {
    fn color(self) -> Hsla {
        self.color.unwrap_or_else(theme::text_faint)
    }
}

/// Width of the rail narrowed to icons.
pub(super) const RAIL_ICONS_W: f32 = 52.;

/// Width of the strip of tiles (`Mode::Strip`) at the window's edge.
pub(super) const RAIL_STRIP_W: f32 = 40.;

/// What a tile's tooltip says under its name about sessions: how many need
/// the user, failed and work, leaving out what is zero.
fn sessions_line(waiting: usize, failed: usize, working: usize, notices: usize) -> Option<String> {
    // Each count is a whole phrase, so a translation orders its own words.
    let parts: Vec<String> = [
        (waiting > 0).then(|| t!("sidebar-tile-need-you", count = waiting)),
        (failed > 0).then(|| t!("sidebar-tile-failed", count = failed)),
        (working > 0).then(|| t!("sidebar-tile-working", count = working)),
        (notices > 0).then(|| t!("sidebar-tile-notices", count = notices)),
    ]
    .into_iter()
    .flatten()
    .map(|p| p.to_string())
    .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn badge_pill(b: Badge) -> gpui::Div {
    let dot = || div().flex_none().size(px(6.)).rounded_full().bg(b.color());
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(crate::ui::sp(5.))
        .when(b.color.is_some(), |d| d.child(dot()))
        .font_family(theme::FONT_MONO)
        .ty(Type::Caption)
        .text_color(b.color())
        .child(b.count.to_string())
}

/// The number on the Inbox button. Two characters at most fit its corner.
fn inbox_count_label(n: usize) -> String {
    if n > 9 { "9+".into() } else { n.to_string() }
}

/// How many servers run, on the corner of the Running piece's icon.
fn running_mark(count: usize) -> gpui::Div {
    div()
        .absolute()
        .top(px(-4.))
        .right(px(-4.))
        .flex()
        .items_center()
        .justify_center()
        .h(px(17.))
        .min_w(px(17.))
        .px(crate::ui::sp(3.))
        .rounded_full()
        .bg(theme::accent())
        .font_family(theme::FONT_MONO)
        .ty(Type::Caption)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::on_accent())
        .child(inbox_count_label(count))
}

pub(super) fn view_id(view: View) -> &'static str {
    match view {
        View::Inbox => "nav-inbox",
        #[cfg(feature = "coderlabs")]
        View::Tasks => "nav-tasks",
        View::Runs => "nav-runs",
        View::Branches => "nav-branches",
        View::GitHub => "nav-github",
        View::Notes => "nav-notes",
        View::Memory => "nav-memory",
        View::Usage => "nav-usage",
        View::Marketplace => "nav-extensions",
        #[cfg(feature = "cloudflare")]
        View::Cloudflare => "nav-cloudflare",
        #[cfg(feature = "posthog")]
        View::PostHog => "nav-posthog",
        View::Linear => "nav-linear",
        View::Doop => "nav-doop",
        #[cfg(feature = "coderlabs")]
        View::Site => "nav-site",
        View::Artifacts => "nav-artifacts",
        #[cfg(feature = "canvas")]
        View::Canvas => "nav-canvas",
        #[cfg(feature = "chief")]
        View::Chief => "nav-chief",
        View::Phone => "nav-phone",
        View::Servers => "nav-servers",
        View::Automations => "nav-automations",
        View::Teams => "nav-teams",
        #[cfg(feature = "team")]
        View::Team => "nav-team",
    }
}

/// How wide the rail must be to show a row's shortcut beside its label.
const RAIL_SHORTCUT_MIN_W: f32 = 200.;
/// The longest label that fits beside its shortcut at `RAIL_SHORTCUT_MIN_W`,
/// and the room each letter past it takes.
const RAIL_SHORTCUT_LABEL_CHARS: usize = 8;
const RAIL_SHORTCUT_CHAR_W: f32 = 7.;

/// The least a run of scrolling sections (the projects and environments)
/// keeps on a short window: the rest of the rail scrolls instead.
const RAIL_SCROLL_MIN_H: f32 = 128.;

/// The shortcut a piece answers to, as written for Windows and Linux.
fn piece_shortcut(piece: &Piece) -> Option<&'static str> {
    match piece {
        Piece::Search => Some("Ctrl+K"),
        Piece::Settings => Some("Ctrl+,"),
        _ => None,
    }
}

/// How much of its color the rail's ground takes: enough to tell a profile
/// by, and little enough that every text on it still reads.
const TINT: f32 = 0.1;

/// A short title for a pinned link: its host, without `www.`.
pub(super) fn url_title(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.trim_start_matches("www.").to_string()
}

/// A round avatar with the first letter of the name.
pub(super) fn avatar(name: &str, size: f32) -> gpui::Div {
    let letter = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".into());
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded_full()
        .bg(theme::fill_selected())
        .text_size(px(size * 0.45))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text())
        .child(letter)
}

impl Shell {
    /// Narrowed to icons: the rail's collapse is Icons and it is closed.
    /// With a strip, closing hides the panel beside it instead.
    pub(super) fn rail_narrow(&self) -> bool {
        self.sidebar.style.collapse == Collapse::Icons
            && !self.rail.open
            && self.has_projects()
            && !self.arranging()
            && !self.rail_strip()
    }

    /// The layout has a strip of tiles, drawn apart at the window's edge.
    /// Arranging, it is a segment like the others, so its pieces can be moved.
    pub(super) fn rail_strip(&self) -> bool {
        self.sidebar.has_strip() && !self.arranging()
    }

    /// The live line under a tile's name in its tooltip: plan usage, or
    /// what the sessions are doing.
    fn tile_detail(&self, piece: &Piece, cx: &App) -> Option<SharedString> {
        let count = |items: &[InboxItem], s| items.iter().filter(|i| i.status == s).count();
        let line = match piece {
            Piece::View { view: View::Usage } => self.usage_now(cx).map(|u| u.summary()),
            Piece::Sessions => {
                let items = self.inbox_items();
                sessions_line(
                    count(&items, Status::NeedsInput),
                    count(&items, Status::Error),
                    count(&items, Status::Working),
                    0,
                )
            }
            Piece::View { view: View::Inbox } => {
                let items = self.inbox_items();
                sessions_line(
                    count(&items, Status::NeedsInput),
                    count(&items, Status::Error),
                    0,
                    self.unseen_notices(),
                )
            }
            _ => None,
        };
        line.map(SharedString::from)
    }

    pub(super) fn view_badge(&self, view: View, cx: &mut Context<Self>) -> Option<Badge> {
        let quiet = |count| Badge {
            count,
            color: None,
            urgent: false,
        };
        let loud = |count, color: Hsla| Badge {
            count,
            color: Some(color),
            urgent: true,
        };
        match view {
            View::Inbox => {
                let items = self.inbox_items();
                let count = |s| items.iter().filter(|i| i.status == s).count();
                let (waiting, failed) = (count(Status::NeedsInput), count(Status::Error));
                // A session waiting on the user outranks notices read later.
                // A failed one doesn't wait on the user, so it isn't amber.
                let n = waiting + failed + self.unseen_notices();
                if waiting > 0 {
                    Some(loud(n, theme::needs_you()))
                } else if failed > 0 {
                    Some(loud(n, theme::error().into()))
                } else {
                    (n > 0).then(|| quiet(n))
                }
            }
            #[cfg(feature = "coderlabs")]
            View::Tasks => self.tasks_badge(cx).map(|(n, overdue)| {
                if overdue {
                    loud(n, theme::error().into())
                } else {
                    quiet(n)
                }
            }),
            View::Runs => self.runs_badge(cx).map(|(n, failing)| {
                if failing {
                    loud(n, theme::error().into())
                } else {
                    quiet(n)
                }
            }),
            View::Branches => Some(self.branches_badge(cx))
                .filter(|n| *n > 0)
                .map(|n| loud(n, theme::error().into())),
            View::GitHub => self.github_badge(cx).map(|(n, wanted)| {
                if wanted {
                    loud(n, theme::needs_you())
                } else {
                    quiet(n)
                }
            }),
            View::Marketplace => Some(self.views.extensions.read(cx).problems())
                .filter(|n| *n > 0)
                .map(|n| loud(n, theme::attention().into())),
            #[cfg(feature = "team")]
            View::Team => Some(self.team_view.read(cx).unread())
                .filter(|n| *n > 0)
                .map(|n| loud(n, theme::accent())),
            _ => None,
        }
    }

    pub(super) fn open_view(
        &mut self,
        view: View,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match view {
            View::Inbox => {
                self.menu = Some(ContextMenu {
                    target: MenuTarget::Inbox,
                    at: at + point(px(8.), px(0.)),
                });
                cx.notify();
            }
            #[cfg(feature = "coderlabs")]
            View::Tasks => self.open_tasks_tab(window, cx),
            View::Runs => self.open_runs_tab(None, window, cx),
            View::Branches => self.open_branches_tab(window, cx),
            View::GitHub => self.open_github_tab(window, cx),
            View::Notes => self.open_notes_tab(window, cx),
            View::Memory => self.open_memory_tab(window, cx),
            View::Usage => self.open_usage_tab(window, cx),
            View::Marketplace => self.open_extensions_tab(window, cx),
            #[cfg(feature = "cloudflare")]
            View::Cloudflare => self.open_cloudflare_tab(window, cx),
            #[cfg(feature = "posthog")]
            View::PostHog => self.open_posthog_tab(window, cx),
            View::Linear => self.open_linear_tab(window, cx),
            View::Doop => self.open_doop_tab(window, cx),
            #[cfg(feature = "coderlabs")]
            View::Site => self.open_site_tab(window, cx),
            #[cfg(feature = "team")]
            View::Team => self.open_team_tab(window, cx),
            View::Artifacts => self.open_artifacts_tab(window, cx),
            #[cfg(feature = "canvas")]
            View::Canvas => self.open_canvas_tab(None, window, cx),
            #[cfg(feature = "chief")]
            View::Chief => self.open_chief_tab(window, cx),
            View::Phone => self.open_phone_tab(window, cx),
            View::Servers => self.open_servers_tab(window, cx),
            View::Teams => self.open_teams_tab(window, cx),
            View::Automations => self.open_automations_tab(window, cx),
        }
    }

    /// Whether the rail draws a piece: a view that is an extension only once
    /// it is turned on in the Marketplace, and Teams only for an account the
    /// Teams server lets in.
    pub(super) fn rail_shows(&self, piece: &Piece, cx: &App) -> bool {
        match piece {
            Piece::View { view: View::Teams } => self.teams.read(cx).enabled(),
            Piece::View { view } => self.views.extensions.read(cx).shows(*view),
            _ => true,
        }
    }

    /// A segment that holds only extensions that are off draws nothing, not
    /// even its title.
    /// Whether the Active list is drawn as a list: not in a row of icons, a
    /// folded segment or the narrowed rail. Only then does the project list
    /// leave what waits or runs to it.
    pub(super) fn active_list_shown(&self) -> bool {
        !crate::tab_layout::current().tree() && self.active_piece_listed()
    }

    /// Whether the tree's sessions that need the user go up to Needs you,
    /// the Active piece in the tree's layout: as for `active_list_shown`.
    pub(super) fn needs_list_shown(&self) -> bool {
        self.profiles_on() || crate::tab_layout::current().tree() && self.active_piece_listed()
    }

    fn active_piece_listed(&self) -> bool {
        let Some((s, _)) = self.sidebar.find(&Piece::active()) else {
            return false;
        };
        let section = &self.sidebar.sections[s];
        !self.rail_narrow() && !(section.collapsible && section.collapsed)
    }

    /// Whether the Bots section is on screen, under the list of projects.
    pub(super) fn bots_listed(&self) -> bool {
        let projects = Piece::Projects {
            envs: true,
            changes: true,
            only_open: false,
            profiles: false,
        };
        let Some((s, _)) = self.sidebar.find(&projects) else {
            return false;
        };
        let section = &self.sidebar.sections[s];
        #[cfg(feature = "bots")]
        let in_use = crate::settings::bots();
        #[cfg(not(feature = "bots"))]
        let in_use = false;
        in_use
            && !self.rail_narrow()
            && !(section.collapsible && section.collapsed)
            && !self.chats_tab_shown()
    }

    /// Nothing in it to draw. A segment emptied by hand hides too: segments
    /// come from the preset, so there is no taking it out.
    pub(super) fn rail_section_hidden(&self, section: &Section, cx: &App) -> bool {
        section
            .items
            .iter()
            .all(|i| !self.rail_shows(&i.piece, cx) || self.folded_away(&i.piece))
    }

    /// Whether `piece` waits in More views while the rail is folded to icons.
    fn folded_away(&self, piece: &Piece) -> bool {
        self.rail_narrow() && self.sidebar.folds_away(piece)
    }

    pub(super) fn hide_rail_item(&mut self, path: crate::sidebar::Path, cx: &mut Context<Self>) {
        self.menu = None;
        self.remove_from_rail(
            |s| {
                s.get(path)
                    .map(|i| t!("sidebar-removed-hidden", name = i.name()).to_string())
            },
            cx,
            |s| {
                s.remove(path);
            },
        );
    }

    // ── Drawing ─────────────────────────────────────────────────────────

    /// The segments in the user's order. Fixed ones stay put; scrolling ones
    /// next to each other share one scroll between them.
    pub(super) fn render_rail_sections(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = Vec::new();
        let mut run: Vec<AnyElement> = Vec::new();
        // Each piece drawn from here on notes its place again.
        self.builder.inspector.forget_spots();
        out.push(self.builder.inspector.top_mark());
        // Room the user left gives way before a list has to scroll, so the
        // list is as tall as what it holds rather than all that is free.
        let roomy = self
            .sidebar
            .sections
            .iter()
            .any(|s| s.above > 0 || s.below > 0);
        let air = |h: u16| {
            let mut d = div().h(px(f32::from(h))).min_h_0();
            d.style().flex_shrink = Some(1000.);
            (h > 0).then(|| d.into_any_element())
        };
        let mut last = 0;
        let flush =
            |run: &mut Vec<AnyElement>, out: &mut Vec<AnyElement>, shell: &mut Context<Self>| {
                if run.is_empty() {
                    return;
                }
                out.push(
                    div()
                        .id(("rail-scroll", out.len()))
                        .flex()
                        .flex_col()
                        .flex_1()
                        .when(roomy, |d| d.flex_auto())
                        .min_h(px(RAIL_SCROLL_MIN_H))
                        .overflow_y_scroll()
                        .on_mouse_down(
                            MouseButton::Right,
                            shell.listener(|this, ev: &gpui::MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                this.open_page_menu(ev.position, cx)
                            }),
                        )
                        .children(std::mem::take(run))
                        .into_any_element(),
                );
            };
        for (si, section) in self.sidebar.sections.iter().enumerate() {
            // Arranging, no segment hides: its title is how it is reached.
            if !self.arranging() && self.rail_section_hidden(section, cx) {
                continue;
            }
            // The strip is drawn beside the rest (`render_rail_strip`).
            if section.mode == Mode::Strip && self.rail_strip() {
                continue;
            }
            let el = self.render_section(si, section, cx);
            let el = self.builder.inspector.segment(si, el);
            if section.scrolls() {
                if run.is_empty() {
                    out.extend(air(section.above));
                } else if section.above > 0 {
                    let h = px(f32::from(section.above));
                    run.push(div().flex_none().h(h).into_any_element());
                }
                run.push(el);
            } else {
                flush(&mut run, &mut out, cx);
                last = out.len();
                out.extend(air(section.above));
                out.push(el);
                out.extend(air(section.below));
            }
        }
        flush(&mut run, &mut out, cx);
        // Nothing scrolls: the last of the fixed segments, when there are
        // more, sits at the bottom. The mark of the top is before them all.
        if !self.sidebar.sections.iter().any(Section::scrolls) && last > 1 {
            out.insert(last, div().flex_1().into_any_element());
        }
        out
    }

    /// What a folded segment's title shows: how many pieces it holds (0
    /// when it is set not to say), and the color of a dot when one of them
    /// wants the user, red when something failed or waits. `None` when there
    /// is nothing to show.
    fn folded_peek(
        &self,
        section: &Section,
        cx: &mut Context<Self>,
    ) -> Option<(usize, Option<Hsla>)> {
        let shown: Vec<&Item> = section
            .items
            .iter()
            .filter(|i| self.rail_shows(&i.piece, cx))
            .collect();
        let badges: Vec<Badge> = shown
            .iter()
            .filter_map(|i| match i.piece {
                Piece::View { view } => self.view_badge(view, cx),
                _ => None,
            })
            .filter(|b| b.count > 0)
            .collect();
        let dot = if badges.iter().any(|b| b.urgent) {
            Some(theme::error().into())
        } else {
            badges.iter().find_map(|b| b.color)
        };
        if !section.peek {
            // Not asked to say what is inside, a failure still shows.
            return dot
                .filter(|_| badges.iter().any(|b| b.urgent))
                .map(|c| (0, Some(c)));
        }
        let pieces = shown.iter().filter(|i| !i.piece.is_decoration()).count();
        (pieces > 0 || dot.is_some()).then_some((pieces, dot))
    }

    fn render_section(&self, si: usize, section: &Section, cx: &mut Context<Self>) -> AnyElement {
        let narrow = self.rail_narrow();
        let arranging = self.arranging();
        let folded = section.collapsible && section.collapsed && !narrow && !arranging;
        // Narrowed to icons, a row lists its pieces as the others do.
        let tiles = section.mode == Mode::Row && !narrow;
        let fold = self.rail.motion.fold(format!("section-{si}"), !folded);
        // Arranging, a folded segment is open and still says it folds.
        let turn = if arranging && section.collapsed {
            0.
        } else {
            fold.t
        };
        let mut body = div()
            .flex()
            .when(!tiles, |d| d.flex_col())
            // In a narrow sidebar the last ones go to a second row.
            .when(tiles, |d| d.items_center().flex_wrap())
            .gap(crate::ui::sp(1.))
            .px(crate::ui::sp(8.));
        if fold.drawn() && tiles {
            // Plan usage and the account at the end, as at a strip's foot.
            // Together, so in a narrow sidebar both go to the second row.
            let foot = section.foot().unwrap_or(section.items.len());
            let mut end = Vec::new();
            for (ii, item) in section.items.iter().enumerate() {
                let el = self.render_item((si, ii), item, true, cx).or_else(|| {
                    (arranging && self.rail_shows(&item.piece, cx))
                        .then(|| self.arrange_placeholder(item, true))
                });
                let Some(el) = el.map(|el| self.spot((si, ii), el)) else {
                    continue;
                };
                let el = if arranging {
                    self.arrange_target((si, ii), el, true, cx)
                } else {
                    el
                };
                if ii < foot {
                    body = body.child(el);
                } else {
                    end.push(el);
                }
            }
            body = body.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .ml_auto()
                    .gap(crate::ui::sp(2.))
                    .children(end),
            );
        } else if fold.drawn() {
            // Narrowed, every piece is one icon, so Inbox keeps its own.
            let pair = if narrow || arranging {
                None
            } else {
                section.inbox_by_search()
            };
            for (ii, item) in section.items.iter().enumerate() {
                let el = match pair {
                    Some((_, inbox)) if inbox == ii => continue,
                    Some((search, inbox)) if search == ii => {
                        self.render_item((si, ii), item, false, cx).map(|search| {
                            self.render_search_with_inbox(
                                search,
                                (si, inbox),
                                &section.items[inbox],
                                cx,
                            )
                        })
                    }
                    _ => self.render_item((si, ii), item, false, cx),
                };
                // Arranging, a piece that draws nothing now (empty, quiet)
                // still gets a row, so it can be selected and moved.
                let el = el.or_else(|| {
                    (arranging && self.rail_shows(&item.piece, cx))
                        .then(|| self.arrange_placeholder(item, false))
                });
                let el = el.map(|el| self.spot((si, ii), el));
                if let Some(el) = el {
                    body = body.child(if arranging {
                        self.arrange_target((si, ii), el, narrow, cx)
                    } else {
                        el
                    });
                }
            }
        }
        // Folded, the segment still says what it holds and whether something
        // inside wants the user.
        let peek = folded.then(|| self.folded_peek(section, cx)).flatten();
        let holds_tree = !arranging
            && !folded
            && crate::tab_layout::current().tree()
            && section
                .items
                .iter()
                .any(|i| matches!(i.piece, Piece::Projects { .. }));
        let new_button = section.has_new_button();
        // In the Chats tab the projects' segment holds the chats instead.
        let title_of = |chats_here: bool, cx: &mut Context<Self>| {
            let holds_tree = holds_tree && !chats_here;
            let shown_title = if chats_here {
                t!("sidebar-tab-chats")
            } else {
                crate::sidebar::shown_title(&section.title)
            };
            let collapsible = section.collapsible;
            div()
                .id(("rail-section", si))
                .when(collapsible, |d| {
                    ui::labelled(d, gpui::Role::Button, shown_title.clone()).aria_expanded(!folded)
                })
                .group("rail-section")
                .flex()
                .items_center()
                .gap(crate::ui::sp(4.))
                .h(px(28.))
                .mx(px(8.))
                .pl(crate::ui::sp(8.))
                .pr(crate::ui::sp(if new_button { 3. } else { 8. }))
                .rounded(crate::ui::rad(8.))
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .when(collapsible, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.text_color(theme::content()))
                        .child(ui::hover_fill(
                            ui::motion::Fills::hover(theme::fill_hover()),
                            crate::ui::rad(8.),
                        ))
                        // Saved, so it opens folded next time, but not a step
                        // to undo: folding is using the sidebar, not editing it.
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.quiet_edit(cx, |s| {
                                if let Some(sec) = s.sections.get_mut(si) {
                                    sec.collapsed = !sec.collapsed;
                                }
                            })
                        }))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(shown_title.clone()),
                )
                .when_some(peek, |d, (pieces, dot)| {
                    d.when(pieces > 0, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .font_family(theme::FONT_MONO)
                                .ty(Type::Caption)
                                .text_color(theme::text_faint())
                                .child(pieces.to_string()),
                        )
                    })
                    .when_some(dot, |d, color| {
                        d.child(div().flex_none().size(px(6.)).rounded_full().bg(color))
                    })
                })
                .when(collapsible, |d| {
                    d.child(ui::fold_arrow(turn, 12.).text_color(theme::text_faint()))
                })
                // The tree's own heading gives way to this one, and so does
                // its sort button.
                .when(holds_tree, |d| {
                    d.child(self.tree_sort_button("rail-section-sort", cx))
                })
                .when(new_button && !chats_here, |d| {
                    d.child(
                        super::rail::heading_button(
                            ("rail-section-action", si),
                            t!("sidebar-new-session-or-project"),
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                cx.stop_propagation();
                                this.open_new_dialog(window, cx)
                            },
                        )),
                    )
                })
                .when(chats_here, |d| {
                    d.child(
                        super::rail::heading_button(
                            ("rail-section-new-chat", si),
                            t!("sidebar-new-chat"),
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            let _ = this.run_action(Act::NewChat, Caller::Person, None, window, cx);
                        })),
                    )
                })
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.menu = Some(ContextMenu {
                            target: MenuTarget::RailSection,
                            at: ev.position,
                        });
                        cx.notify();
                    }),
                )
                .into_any_element()
        };
        let title = (section.show_title && !narrow).then(|| {
            if new_button && self.work_chats_tabs_drawn() {
                let tabs = self.rail.motion.tabs(self.rail.chats_tab);
                tabs.draw(format!("rail-title-{si}"), |chats| title_of(chats, cx))
            } else {
                title_of(false, cx)
            }
        });
        div()
            .flex()
            .flex_col()
            .py(crate::ui::sp(4.))
            // Arranging, the pieces have their own outlines, and a gap where
            // the line of a drag goes.
            .when(arranging, |d| d.py(crate::ui::sp(2.)))
            .children(title)
            .children(fold.rows(0., vec![body.into_any_element()]))
            .into_any_element()
    }

    /// Help sits in the Settings row as a small button when both are in
    /// segment `si`. Arranging, each keeps its own row so it can be moved.
    fn help_beside_settings(&self, si: usize) -> bool {
        !self.arranging()
            && self.sidebar.sections.get(si).is_some_and(|s| {
                s.items.iter().any(|i| i.piece == Piece::Help)
                    && s.items.iter().any(|i| i.piece == Piece::Settings)
            })
    }

    /// The Help menu's button at the end of the Settings row.
    fn help_button(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        icon_button("rail-help", "help-circle", 14., t!("sidebar-piece-help")).on_click(
            cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                // The Settings row under it must not open too.
                cx.stop_propagation();
                this.menu = Some(ContextMenu {
                    target: MenuTarget::Help,
                    at: ev.position(),
                });
                cx.notify();
            }),
        )
    }

    pub(super) fn render_item(
        &self,
        path: crate::sidebar::Path,
        item: &Item,
        in_row: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.rail_shows(&item.piece, cx) || self.folded_away(&item.piece) {
            return None;
        }
        // In a row, a piece is drawn as it is when the rail is narrowed: its icon alone.
        let narrow = self.rail_narrow() || in_row;
        let style = self.sidebar.style;
        let shortcuts = style.shortcuts && item.shows(Opt::Shortcut);
        let badge = match &item.piece {
            Piece::View { view } if style.badges && item.shows(Opt::Count) => {
                self.view_badge(*view, cx)
            }
            _ => None,
        };
        // The view of the focused tab, which its row shows as selected.
        let open = match item.piece {
            Piece::View { view } => self.subnav_view() == Some(view),
            _ => false,
        };
        // The builder tells the card from the line; here both are plan usage.
        let name = match &item.piece {
            Piece::Usage { .. } => t!("usage-rail").to_string(),
            _ => item.name(),
        };
        // The chrome stays a step under the content: small, faint icons.
        let lead = match &item.piece {
            // Beside other icons, usage shows its number next to a gauge.
            Piece::Usage { .. } if in_row => icon("gauge", 15.),
            piece => icon(piece.icon(), 15.),
        }
        .text_color(theme::text_faint());
        let row_id = SharedString::from(match &item.piece {
            Piece::View { view } => view_id(*view).to_string(),
            _ => format!("rail-item-{}-{}", path.0, path.1),
        });
        // Built before `row`, which holds on to `cx`. More views: nothing
        // when it lists no view, else the dot of what wants the user in there.
        let more_dot = (item.piece == Piece::MoreViews)
            .then(|| {
                let more = self.more_views(cx);
                let badges: Vec<Badge> = more
                    .iter()
                    .filter(|_| style.badges && item.shows(Opt::Dot))
                    .filter_map(|v| self.view_badge(*v, cx))
                    .filter(|b| b.count > 0)
                    .collect();
                let dot = badges
                    .iter()
                    .find(|b| b.urgent)
                    .or(badges.first())
                    .map(|b| b.color());
                (!more.is_empty()).then_some(dot)
            })
            .flatten();
        // Built before `row`, which holds on to `cx`.
        let mut help =
            (!narrow && item.piece == Piece::Settings && self.help_beside_settings(path.0))
                .then(|| self.help_button(cx));
        let detail = narrow.then(|| self.tile_detail(&item.piece, cx)).flatten();
        // Plan usage has more to say than a line.
        let usage = matches!(item.piece, Piece::Usage { .. })
            .then(|| self.usage_now(cx))
            .flatten();
        // A plain row: icon, name, then what goes at its end.
        let row = |end: Option<AnyElement>| {
            div()
                .id(gpui::ElementId::Name(row_id.clone()))
                .map(|d| ui::labelled(d, gpui::Role::Button, name.clone()))
                .group("rail-row")
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .h(px(style.row_h()))
                .px(crate::ui::sp(8.))
                .rounded(crate::ui::rad(8.))
                .w_full()
                .when(in_row, |d| d.w(px(style.row_h())).flex_none())
                .ty(Type::Body)
                .text_color(theme::text_subtle())
                .cursor_pointer()
                .hover(|s| s.text_color(theme::content()))
                .child(ui::hover_fill(
                    ui::motion::Fills::hover(theme::fill_selected()),
                    crate::ui::rad(8.),
                ))
                .when(narrow, |d| {
                    let d = d.justify_center().px(crate::ui::sp(0.));
                    if let Some(usage) = usage.clone() {
                        return ui::pointed(d, move |_| usage_card::tip(&usage));
                    }
                    if in_row {
                        let keys = piece_shortcut(&item.piece).filter(|_| shortcuts);
                        return ui::pointed_name(
                            d,
                            match keys {
                                Some(keys) => format!("{name} ({keys})"),
                                None => name.clone(),
                            },
                        );
                    }
                    d.tooltip(ui::tip_detail(name.clone(), detail.clone()))
                })
                .child(lead)
                .when(!narrow, |d| {
                    d.child(div().flex_1().min_w_0().truncate().child(name.clone()))
                        .children(end)
                })
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.inspect(path, ev.position, cx);
                    }),
                )
        };
        // A rail squeezed by a small window keeps the label and drops the key:
        // the tooltip still names it. A label longer than the English
        // "Settings", as in many languages, needs the room too.
        let longer = name
            .chars()
            .count()
            .saturating_sub(RAIL_SHORTCUT_LABEL_CHARS) as f32;
        let roomy = self.rail_width() >= RAIL_SHORTCUT_MIN_W + longer * RAIL_SHORTCUT_CHAR_W;
        let shortcut = |p: &Piece| {
            piece_shortcut(p).filter(|_| shortcuts && roomy).map(|s| {
                div()
                    .ty(Type::Caption)
                    .font_weight(FontWeight::NORMAL)
                    .text_color(theme::text_faint())
                    .child(crate::platform::shortcut_label(s))
                    .into_any_element()
            })
        };
        let limits = usage_card::Limits {
            five_hour: item.shows(Opt::FiveHour),
            weekly: item.shows(Opt::Weekly),
        };
        let (picture_on, name_on, via_on) = (
            item.shows(Opt::Picture) || narrow,
            item.shows(Opt::Name) && !narrow,
            item.shows(Opt::SignIn),
        );
        let el = match &item.piece {
            Piece::View { view } => {
                let view = *view;
                let pill = badge.map(badge_pill);
                let row = row(pill.map(|p| p.into_any_element()))
                    // Narrowed, a count shows as a dot on the icon.
                    .when(narrow && badge.is_some(), |d| {
                        d.relative().child(
                            div()
                                .absolute()
                                .top(px(5.))
                                .right(px(if in_row { 5. } else { 10. }))
                                .size(px(7.))
                                .rounded_full()
                                .bg(badge.map_or(theme::text_faint(), |b| b.color())),
                        )
                    })
                    .when(open && (!narrow || in_row), |d| {
                        d.bg(theme::fill_selected()).text_color(theme::content())
                    })
                    .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                        this.open_view(view, ev.position(), window, cx)
                    }));
                row.into_any_element()
            }
            // A menu button: named for screen readers, which never see the
            // icon-only rail's text, and reached with Tab.
            Piece::Help if !narrow && self.help_beside_settings(path.0) => return None,
            Piece::Help => row(None)
                .map(|d| ui::labelled(d, gpui::Role::Button, name.clone()))
                .map(ui::focusable)
                .on_click(cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                    this.menu = Some(ContextMenu {
                        target: MenuTarget::Help,
                        at: ev.position(),
                    });
                    cx.notify();
                }))
                .into_any_element(),
            Piece::Running => {
                let (count, _) = self.running_total();
                let count = if item.shows(Opt::Count) { count } else { 0 };
                let open = self.running_open();
                let end = (count > 0).then(|| {
                    ui::text(
                        crate::ui::Type::Caption,
                        theme::text_faint(),
                        count.to_string(),
                    )
                    .font_family(theme::FONT_MONO)
                    .into_any_element()
                });
                row(end)
                    .relative()
                    .map(|d| ui::labelled(d, gpui::Role::Button, name.clone()))
                    .map(ui::focusable)
                    .when(open, |d| {
                        d.bg(theme::fill_selected()).text_color(theme::content())
                    })
                    // Narrowed to its icon, the count goes on the corner.
                    .when(narrow && count > 0, |d| d.child(running_mark(count)))
                    .on_click(cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                        this.open_running(ev.position(), cx)
                    }))
                    .into_any_element()
            }
            Piece::Settings if help.is_some() => {
                let end = div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(4.))
                    .children(shortcut(&item.piece))
                    .children(help.take());
                row(Some(end.into_any_element()))
                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx)))
                    .into_any_element()
            }
            Piece::Settings => row(shortcut(&item.piece))
                .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx)))
                .into_any_element(),
            Piece::Sessions => {
                let open = self.rail_strip() && self.rail_body_shown();
                row(None)
                    .aria_expanded(open)
                    .when(open, |d| {
                        d.bg(theme::fill_selected()).text_color(theme::content())
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_rail(cx)))
                    .into_any_element()
            }
            Piece::NewSession => row(None)
                .on_click(cx.listener(|this, _, window, cx| {
                    let _ = this.run_action(Act::NewSession, Caller::Person, None, window, cx);
                }))
                .into_any_element(),
            // Narrowed, Chats stays among the project tiles; with profiles,
            // All projects lists it.
            Piece::WorkChats if narrow || self.sidebar.profiles() => return None,
            Piece::WorkChats => self.render_work_chats_tabs(cx),
            Piece::Search => {
                if narrow {
                    row(None)
                        .on_click(cx.listener(|this, _, window, cx| this.open_switcher(window, cx)))
                        .into_any_element()
                } else {
                    row(shortcut(&item.piece))
                        .bg(theme::fill_hover())
                        .my(px(2.))
                        .tooltip(ui::tip_text(crate::platform::shortcut_label(&t!(
                            "sidebar-search-tip"
                        ))))
                        .on_click(cx.listener(|this, _, window, cx| this.open_switcher(window, cx)))
                        .into_any_element()
                }
            }
            // Signed out of GitHub: the row signs in, as Teams needs.
            Piece::User if self.teams.read(cx).ready() && !self.teams.read(cx).signed_in() => div()
                .id(gpui::ElementId::Name(row_id.clone()))
                .map(|d| ui::labelled(d, gpui::Role::Button, t!("sidebar-sign-in")))
                .group("rail-row")
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .h(px(style.row_h()))
                .px(crate::ui::sp(8.))
                .rounded(crate::ui::rad(8.))
                .w_full()
                .when(in_row, |d| d.w(px(style.row_h())).flex_none())
                .ty(Type::Body)
                .text_color(theme::text())
                .cursor_pointer()
                .hover(|s| s.text_color(theme::content()))
                .child(ui::hover_fill(
                    ui::motion::Fills::hover(theme::fill_selected()),
                    crate::ui::rad(8.),
                ))
                // Outlined like a button, so signing in doesn't read as a
                // gray label among the rows.
                .when(!narrow, |d| {
                    d.border_1()
                        .border_color(theme::border())
                        .font_weight(FontWeight::MEDIUM)
                })
                // Arranging, every piece has an outline already.
                .when(self.arranging(), |d| {
                    d.border_color(gpui::transparent_black())
                })
                .when(narrow, |d| {
                    let d = d.justify_center().px(crate::ui::sp(0.));
                    if in_row {
                        return ui::pointed_name(d, t!("sidebar-sign-in"));
                    }
                    d.tooltip(ui::tip_text(t!("sidebar-sign-in")))
                })
                .child(icon("user", 15.).text_color(theme::text_muted()))
                .when(!narrow, |d| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(t!("sidebar-sign-in")),
                    )
                })
                .on_click(cx.listener(|this, _, window, cx| this.open_teams_sign_in(window, cx)))
                // As on every rail row: hide it or edit it from Customize.
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.inspect(path, ev.position, cx);
                    }),
                )
                .into_any_element(),
            // Signed in: the account, with its GitHub picture when it has one.
            Piece::User if self.teams.read(cx).me().is_some() => {
                let teams = self.teams.read(cx);
                let login = teams.me().map(|m| m.login.clone()).unwrap_or_default();
                let via = crate::arakun_teams::signed_in_with(&login);
                let redacted = crate::redact::on();
                let picture = teams
                    .picture(&login)
                    .filter(|_| !redacted)
                    .map(|p| p.to_path_buf());
                let shown = if redacted {
                    t!("sidebar-you").to_string()
                } else {
                    login
                };
                div()
                    .id(gpui::ElementId::Name(row_id.clone()))
                    .map(|d| ui::labelled(d, gpui::Role::Button, shown.clone()))
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .p(crate::ui::sp(6.))
                    .rounded(crate::ui::rad(8.))
                    .cursor_pointer()
                    .child(ui::hover_fill(
                        ui::motion::Fills::hover(theme::fill_selected()),
                        crate::ui::rad(8.),
                    ))
                    .when(narrow, |d| {
                        let d = d.justify_center();
                        if in_row {
                            return ui::pointed_name(d, shown.clone());
                        }
                        d.tooltip(ui::tip_text(shown.clone()))
                    })
                    .when(picture_on, |d| {
                        d.child(ui::avatar_image(
                            &shown,
                            picture.as_deref(),
                            if narrow { 26. } else { 28. },
                        ))
                    })
                    .when(name_on, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .ty(Type::Body)
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(shown.clone()),
                                )
                                .when(via_on, |d| {
                                    d.child(
                                        div()
                                            .truncate()
                                            .ty(Type::Caption)
                                            .text_color(theme::text_faint())
                                            .child(via),
                                    )
                                }),
                        )
                        .child(icon("unfold-more", 12.).text_color(theme::text_subtle()))
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.open_profile(window, cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.inspect(path, ev.position, cx);
                        }),
                    )
                    .into_any_element()
            }
            Piece::User => {
                let git_name = &self.git_identity.name;
                let email = crate::redact::value(&self.git_identity.email);
                // The avatar's letter would give the name away too.
                let shown: String = if crate::redact::on() || git_name.is_empty() {
                    t!("sidebar-you").to_string()
                } else {
                    git_name.clone()
                };
                div()
                    .id(gpui::ElementId::Name(row_id.clone()))
                    .map(|d| ui::labelled(d, gpui::Role::Button, shown.clone()))
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .p(crate::ui::sp(6.))
                    .rounded(crate::ui::rad(8.))
                    .cursor_pointer()
                    .child(ui::hover_fill(
                        ui::motion::Fills::hover(theme::fill_selected()),
                        crate::ui::rad(8.),
                    ))
                    .when(narrow, |d| {
                        let d = d.justify_center();
                        if in_row {
                            return ui::pointed_name(d, shown.clone());
                        }
                        d.tooltip(ui::tip_text(shown.clone()))
                    })
                    .when(picture_on, |d| {
                        d.child(avatar(&shown, if narrow { 26. } else { 28. }))
                    })
                    .when(name_on, |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .ty(Type::Body)
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(shown.clone()),
                                )
                                .when(via_on && !email.is_empty(), |d| {
                                    d.child(
                                        div()
                                            .truncate()
                                            .ty(Type::Caption)
                                            .text_color(theme::text_faint())
                                            .child(email.clone()),
                                    )
                                }),
                        )
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.open_profile(window, cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.inspect(path, ev.position, cx);
                        }),
                    )
                    .into_any_element()
            }
            // Narrowed, plan usage is a tile whose tooltip says it.
            Piece::Usage { .. } if narrow => {
                let percent = {
                    let now = usage.as_ref()?;
                    in_row.then(|| now.first_percent())
                };
                row(None)
                    .when_some(percent, |d, pct| {
                        d.w_auto()
                            .px(crate::ui::sp(6.))
                            .gap(crate::ui::sp(6.))
                            .child(
                                div()
                                    .ty(Type::Caption)
                                    .font_family(theme::FONT_MONO)
                                    .text_color(if pct >= 70. {
                                        usage_card::bar_color(pct)
                                    } else {
                                        theme::text_subtle()
                                    })
                                    .child(format!("{:.0}%", pct.ceil())),
                            )
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.open_usage_tab(window, cx)))
                    .into_any_element()
            }
            Piece::Usage { line: true } => self.render_usage_line(path, limits, cx)?,
            Piece::MoreViews => {
                let dot = more_dot?;
                let mark = || div().size(px(7.)).rounded_full().flex_none();
                let more_open = matches!(
                    self.menu,
                    Some(ContextMenu {
                        target: MenuTarget::MoreViews,
                        ..
                    })
                );
                row(dot
                    .filter(|_| !narrow)
                    .map(|c| mark().bg(c).into_any_element()))
                .relative()
                .map(ui::focusable)
                .aria_expanded(more_open)
                .when_some(dot.filter(|_| narrow), |d, c| {
                    d.child(
                        mark()
                            .absolute()
                            .top(px(5.))
                            .right(px(if in_row { 5. } else { 10. }))
                            .bg(c),
                    )
                })
                .when(more_open, |d| {
                    d.bg(theme::fill_selected()).text_color(theme::content())
                })
                .on_click(cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                    this.menu = Some(ContextMenu {
                        target: MenuTarget::MoreViews,
                        at: ev.position(),
                    });
                    cx.notify();
                }))
                .into_any_element()
            }
            Piece::Usage { line: false } => div()
                .mt(px(4.))
                .children(self.render_usage_block(path, limits, cx))
                .into_any_element(),
            Piece::Projects {
                envs,
                changes,
                only_open,
                profiles,
            } => {
                if narrow {
                    self.render_project_tiles(cx)
                } else if *profiles {
                    let list = self.render_profiles(cx);
                    self.with_bots(list, cx)
                } else if self.work_chats_tabs_drawn() {
                    let titled = self
                        .sidebar
                        .sections
                        .get(path.0)
                        .is_some_and(|s| s.show_title || self.arranging());
                    let tabs = self.rail.motion.tabs(self.rail.chats_tab);
                    tabs.draw("rail-list", |chats| {
                        if chats {
                            self.render_chats(!titled, cx)
                        } else if crate::tab_layout::current().tree() {
                            let list = self.render_session_tree(false, !titled, cx);
                            self.with_bots(list, cx)
                        } else {
                            let list = self.render_projects_block(*envs, *changes, *only_open, cx);
                            self.with_bots(list.into_any_element(), cx)
                        }
                    })
                } else if crate::tab_layout::current().tree() {
                    // A segment that shows its title heads the tree already.
                    let titled = self
                        .sidebar
                        .sections
                        .get(path.0)
                        .is_some_and(|s| s.show_title || self.arranging());
                    let list = self.render_session_tree(false, !titled, cx);
                    self.with_bots(list, cx)
                } else {
                    let list = self.render_projects_block(*envs, *changes, *only_open, cx);
                    self.with_bots(list.into_any_element(), cx)
                }
            }
            Piece::ProfileBar if narrow || !self.sidebar.profiles() => return None,
            Piece::ProfileBar => self.render_profile_bar(item, cx),
            Piece::Active => {
                // The Profiles layout has Needs you under the profile's name.
                if narrow || self.profiles_on() {
                    return None;
                }
                // With the tree, what runs stays in its project: only what
                // needs the user goes up.
                if crate::tab_layout::current().tree() {
                    if !self.needs_list_shown() {
                        return None;
                    }
                    self.render_needs_you(cx)?
                } else {
                    self.render_active_block(cx)?
                }
            }
            Piece::Mascot => div()
                .flex()
                .items_center()
                .justify_center()
                .h(px(40.))
                // Keeps its place, empty while the main view shows a raccoon.
                .when(self.rail_shows_raccoon(&self.inbox_items(), cx), |d| {
                    d.child(self.rail_mascot.clone())
                })
                .into_any_element(),
        };
        Some(el)
    }

    /// The work list, with the Bots section under it in builds with bots.
    fn with_bots(&self, list: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        #[cfg(feature = "bots")]
        return self.bots_after(list, cx);
        #[cfg(not(feature = "bots"))]
        {
            let _ = cx;
            list
        }
    }

    /// Search with Inbox as a square button at its end, for when the user
    /// put the two next to each other.
    fn render_search_with_inbox(
        &self,
        search: AnyElement,
        path: crate::sidebar::Path,
        inbox: &Item,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(6.))
            .child(div().flex_1().min_w_0().child(search))
            .children(self.render_inbox_button(path, inbox, cx))
            .into_any_element()
    }

    /// The Inbox as a button the height of a rail row, with its count on
    /// the corner.
    fn render_inbox_button(
        &self,
        path: crate::sidebar::Path,
        item: &Item,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let style = self.sidebar.style;
        let badge = if style.badges && item.shows(Opt::Count) {
            self.view_badge(View::Inbox, cx)
        } else {
            None
        };
        let open = matches!(
            self.menu,
            Some(ContextMenu {
                target: MenuTarget::Inbox,
                ..
            })
        );
        let lead = icon(item.piece.icon(), 15.).text_color(if open {
            theme::content()
        } else {
            theme::text_subtle()
        });
        let mark = badge.map(|b| self.inbox_mark(b));
        Some(
            div()
                .id(view_id(View::Inbox))
                .map(|d| ui::labelled(d, gpui::Role::Button, item.name()))
                .aria_selected(open)
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(style.row_h()))
                .rounded(crate::ui::rad(8.))
                .bg(if open {
                    theme::fill_selected()
                } else {
                    theme::fill_hover()
                })
                .cursor_pointer()
                .hover(|s| s.bg(theme::fill_selected()))
                // Open, the tooltip would sit over the Inbox's own title.
                .when(!open, |d| d.tooltip(ui::tip_text(item.name())))
                .child(lead)
                .children(mark)
                .on_click(cx.listener(|this, ev: &gpui::ClickEvent, window, cx| {
                    this.open_view(View::Inbox, ev.position(), window, cx)
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.inspect(path, ev.position, cx);
                    }),
                )
                .into_any_element(),
        )
    }

    /// The Inbox in the bar at the top, with a dot while it has something.
    pub(super) fn render_bar_inbox(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let badge = self
            .view_badge(View::Inbox, cx)
            .filter(|b| self.sidebar.style.badges && b.count > 0);
        let ground = self.rail_ground();
        ui::pointed_icon_button("rail-inbox", "inbox", 14., t!("sidebar-view-inbox"))
            .children(badge.map(|b| {
                div()
                    .absolute()
                    .top(px(1.))
                    .right(px(1.))
                    .size(px(9.))
                    .rounded_full()
                    .border_2()
                    .border_color(ground)
                    .bg(b.color())
            }))
            // action: none, it opens the Inbox beside this button; the action has no place for it.
            .on_click(cx.listener(|this, ev: &gpui::ClickEvent, window, cx| {
                this.open_view(View::Inbox, ev.position(), window, cx)
            }))
    }

    /// The Inbox button's badge: a filled count on its top-right corner,
    /// ringed in the rail's ground so it stands off the button.
    fn inbox_mark(&self, b: Badge) -> gpui::Div {
        let ground = self.rail_ground();
        let mark = div()
            .absolute()
            .rounded_full()
            .border_2()
            .border_color(ground)
            .bg(b.color());
        mark.top(px(-5.))
            .right(px(-5.))
            .flex()
            .items_center()
            .justify_center()
            .h(px(17.))
            .min_w(px(17.))
            .px(crate::ui::sp(3.))
            .font_family(theme::FONT_MONO)
            .ty(Type::Caption)
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if b.color == Some(theme::needs_you()) {
                theme::on_accent()
            } else {
                theme::background()
            })
            .child(inbox_count_label(b.count))
    }

    /// The rail's own color, which a mark on a corner is ringed in.
    pub(super) fn rail_ground(&self) -> Hsla {
        let ground = match self.sidebar.style.variant {
            crate::sidebar::Variant::Flush => theme::window_bg(),
            _ => theme::sidebar(),
        };
        match self.sidebar.style.tint {
            Some(tint) => ui::motion::mix(ground, tint.color(), TINT),
            None => ground,
        }
    }

    fn render_usage_block(
        &self,
        path: crate::sidebar::Path,
        limits: usage_card::Limits,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let seats = crate::agent::plan::latest_seats();
        usage_card::rail_card(
            self.account.read(cx),
            seats.as_ref(),
            crate::agent::opencode_plan::latest().as_ref(),
            crate::agent::devin_plan::latest().as_ref(),
            limits,
            cx.listener(|this, _, window, cx| this.open_usage_tab(window, cx)),
            {
                let shell = cx.entity().downgrade();
                move |at, _, cx| {
                    let _ = shell.update(cx, |this, cx| this.inspect(path, at, cx));
                }
            },
        )
    }

    fn usage_now(&self, cx: &App) -> Option<usage_card::Now> {
        usage_card::now(
            self.account.read(cx),
            crate::agent::plan::latest_seats().as_ref(),
            crate::agent::opencode_plan::latest().as_ref(),
            crate::agent::devin_plan::latest().as_ref(),
        )
    }

    /// Plan usage as one row, for beside Settings.
    fn render_usage_line(
        &self,
        path: crate::sidebar::Path,
        limits: usage_card::Limits,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let seats = crate::agent::plan::latest_seats();
        usage_card::rail_line(
            self.account.read(cx),
            seats.as_ref(),
            crate::agent::opencode_plan::latest().as_ref(),
            crate::agent::devin_plan::latest().as_ref(),
            limits,
            self.sidebar.style.row_h(),
            cx.listener(|this, _, window, cx| this.open_usage_tab(window, cx)),
            {
                let shell = cx.entity().downgrade();
                move |at, _, cx| {
                    let _ = shell.update(cx, |this, cx| this.inspect(path, at, cx));
                }
            },
        )
    }

    /// The views More views lists: turned on, without a row of their own.
    pub(super) fn more_views(&self, cx: &App) -> Vec<View> {
        let views = if self.rail_narrow() {
            self.sidebar.folded_views()
        } else {
            self.sidebar.hidden_views()
        };
        views
            .into_iter()
            .filter(|v| self.rail_shows(&Piece::view(*v), cx))
            .collect()
    }

    /// More views' menu: each view by name, with its count.
    pub(super) fn render_more_views_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut panel = ui::menu_panel("more-views-menu", 220.);
        for view in self.more_views(cx) {
            let pill = self
                .view_badge(view, cx)
                .filter(|_| self.sidebar.style.badges)
                .map(badge_pill);
            panel = panel.child(
                ui::menu_item(
                    SharedString::from(format!("more-{}", view_id(view))),
                    view.icon(),
                    view.label(),
                    false,
                    true,
                )
                .children(pill)
                .on_click(cx.listener(
                    move |this, ev: &gpui::ClickEvent, window, cx| {
                        this.menu = None;
                        this.open_view(view, ev.position(), window, cx);
                    },
                )),
            );
        }
        panel.into_any_element()
    }

    /// The menu of the rail itself, from a segment's title or its empty part.
    pub(super) fn render_rail_section_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        ui::menu_panel("rail-section-menu", 220.)
            .children(self.rail_menu_rows(cx))
            .into_any_element()
    }

    /// What a right-click on the rail offers wherever it lands.
    pub(super) fn rail_menu_rows(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let at = self.menu.as_ref().map_or_else(Point::default, |m| m.at);
        let mut rows = Vec::new();
        if self.sidebar.has(&Piece::projects()) {
            rows.push(
                ui::menu_item("rsm-list", "folder01", t!("sidebar-menu-list"), false, true)
                    // action: none, opens the options of this list, beside it.
                    .on_click(cx.listener(move |this, _, _, cx| this.inspect_projects(at, cx)))
                    .into_any_element(),
            );
        }
        rows.push(
            ui::menu_item(
                "rsm-arrange",
                "drag-drop-vertical",
                t!("arrange-sidebar"),
                false,
                true,
            )
            .on_click(cx.listener(|this, _, window, cx| {
                this.menu = None;
                let _ = this.run_action(Act::CustomizeSidebar, Caller::Person, None, window, cx);
            }))
            .into_any_element(),
        );
        if self.has_projects() && self.sidebar.style.collapse != Collapse::Never {
            rows.push(
                ui::menu_item(
                    "rsm-hide",
                    "sidebar-left",
                    t!("sidebar-hide-name"),
                    false,
                    true,
                )
                .child(ui::shortcut(&["Ctrl", "B"]))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.menu = None;
                    let _ = this.run_action(Act::ToggleSidebar, Caller::Person, None, window, cx);
                }))
                .into_any_element(),
            );
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_says_what_its_sessions_do_and_skips_zeros() {
        assert_eq!(sessions_line(0, 0, 0, 0), None);
        assert_eq!(
            sessions_line(2, 0, 3, 0).as_deref(),
            Some("2 need you · 3 working")
        );
        assert_eq!(
            sessions_line(0, 1, 0, 1).as_deref(),
            Some("1 failed · 1 notice")
        );
    }

    #[test]
    fn the_inbox_count_stops_at_nine() {
        assert_eq!(inbox_count_label(1), "1");
        assert_eq!(inbox_count_label(9), "9");
        assert_eq!(inbox_count_label(10), "9+");
    }
}
