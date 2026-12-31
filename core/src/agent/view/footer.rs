//! What sits on the composer: the session's footer, the queue and the banners above it.

use super::*;
use crate::agent::Folder;
use crate::ui::Type;

/// Queued messages shown before the queue scrolls: five rows.
const QUEUE_LIST_H: f32 = 5. * 28.;

/// A step this long says how long it has taken.
const SHOW_SECONDS: Duration = Duration::from_secs(3);
/// Steps this long say why, or that they take longer than they should.
const SLOW_FOLDER: Duration = Duration::from_secs(10);
const SLOW_AGENT: Duration = Duration::from_secs(20);

/// A step of a session's start: its mark, what it does and for how long.
fn step_row(mark: AnyElement, label: SharedString, took: Duration) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(8.))
        .ty(Type::Body)
        .text_color(theme::text_subtle())
        .child(mark)
        .child(label)
        .when(took >= SHOW_SECONDS, |d| {
            d.child(
                div()
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    .child(fmt_elapsed(took.as_millis() as u64)),
            )
        })
}

impl ThreadView {
    pub(super) fn render_footer(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.thread.read(cx);
        match t.status() {
            _ if t.is_starting() => self.render_opening(t),
            ThreadStatus::Connecting => div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(8.))
                .px(crate::ui::sp(16.))
                .py(crate::ui::sp(8.))
                .ty(Type::Body)
                .text_color(theme::text_subtle())
                .child(spinner(self.active, 14., theme::mix(0.45)))
                .child(
                    t.status_detail()
                        .unwrap_or_else(|| format!("Starting {}…", t.kind().label()).into()),
                )
                .into_any_element(),
            ThreadStatus::Error(_) if t.needs_install().is_some() => self.render_install(cx),
            ThreadStatus::Error(message) => {
                let mut lines = message.lines();
                let headline = lines.next().unwrap_or("").to_string();
                let rest: Vec<&str> = lines.collect();
                // A server's session runs there: retrying it, or its log, would
                // be this computer's. The server says when to sign in there.
                let here = !t.is_remote();
                // Git said why there is no folder; the agent never ran.
                let no_folder = matches!(t.opening_folder(), Some(Folder::Failed(_)));
                let log = (here && !no_folder).then(|| launch::log_path(t.kind()));
                // A registry agent offers the ways it lists, not a CLI's sign-in.
                let methods = t.sign_in_methods();
                let registry = matches!(t.kind(), AgentKind::Registry(_)) && here;
                let needs_login = (t.needs_login() && !registry) || t.remote_sign_in().is_some();
                let key_form = self.key_form.as_ref().filter(|_| t.needs_login());
                div()
                    .px(crate::ui::sp(16.))
                    .pt(crate::ui::sp(8.))
                    .pb(crate::ui::sp(40.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(crate::ui::sp(8.))
                            .p(crate::ui::sp(12.))
                            .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
                            .border_1()
                            .border_color(red().opacity(0.3))
                            .bg(red().opacity(0.06))
                            .child(
                                div()
                                    .flex()
                                    .items_start()
                                    .gap(crate::ui::sp(8.))
                                    .child(
                                        div()
                                            .pt(crate::ui::sp(4.))
                                            .child(icon("alert-circle", 14.).text_color(red())),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .ty(Type::Body)
                                            .line_height(px(20.))
                                            .text_color(theme::text_muted())
                                            .child(headline),
                                    ),
                            )
                            .when(!rest.is_empty(), |d| {
                                d.child(
                                    div()
                                        .pl(crate::ui::sp(22.))
                                        .font_family(theme::FONT_MONO)
                                        .ty(Type::Caption)
                                        .line_height(px(17.))
                                        .text_color(theme::text_subtle())
                                        .child(rest.join("\n")),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(crate::ui::sp(8.))
                                    .pl(crate::ui::sp(22.))
                                    .when(here, |row| {
                                        row.child(
                                            div()
                                                .id("retry")
                                                .flex()
                                                .items_center()
                                                .gap(crate::ui::sp(6.))
                                                .h(px(24.))
                                                .px(crate::ui::sp(8.))
                                                .rounded(crate::ui::rad(8.))
                                                .bg(theme::content())
                                                .text_color(theme::background())
                                                .ty(Type::Label)
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::mix(0.8)))
                                                .child(
                                                    icon("refresh01", 12.)
                                                        .text_color(theme::background()),
                                                )
                                                .child("Retry")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.thread.update(cx, |t, cx| t.retry(cx))
                                                })),
                                        )
                                    })
                                    .when(t.is_opening(), |row| {
                                        row.child(
                                            crate::ui::labelled(
                                                div().id("edit-unsent"),
                                                gpui::Role::Button,
                                                t!("opening-edit-message"),
                                            )
                                            .flex()
                                            .items_center()
                                            .h(px(24.))
                                            .px(crate::ui::sp(8.))
                                            .rounded(crate::ui::rad(8.))
                                            .bg(theme::fill_selected())
                                            .text_color(theme::text_muted())
                                            .ty(Type::Label)
                                            .cursor_pointer()
                                            .hover(|s| s.bg(theme::mix(0.18)))
                                            .child(t!("opening-edit-message"))
                                            // action: none, Stop does the same while it starts.
                                            .on_click(
                                                cx.listener(|_, _, _, cx| {
                                                    cx.emit(ThreadViewEvent::EditUnsent)
                                                }),
                                            ),
                                        )
                                    })
                                    .when(needs_login, |d| {
                                        d.child(
                                            div()
                                                .id("sign-in")
                                                .flex()
                                                .items_center()
                                                .gap(crate::ui::sp(6.))
                                                .h(px(24.))
                                                .px(crate::ui::sp(8.))
                                                .rounded(crate::ui::rad(8.))
                                                .bg(theme::fill_selected())
                                                .text_color(theme::text_muted())
                                                .ty(Type::Label)
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::mix(0.18)))
                                                .child(
                                                    icon("square-lock02", 12.)
                                                        .text_color(theme::text_muted()),
                                                )
                                                .child(t!("agent-view-footer-sign-in-terminal"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.thread
                                                        .update(cx, |t, cx| t.request_login(cx))
                                                })),
                                        )
                                    })
                                    .children(methods.into_iter().enumerate().map(|(i, m)| {
                                        let name = m.name.clone();
                                        crate::ui::labelled(
                                            div().id(("sign-in-method", i)),
                                            gpui::Role::Button,
                                            name.clone(),
                                        )
                                        .flex()
                                        .items_center()
                                        .gap(crate::ui::sp(6.))
                                        .h(px(24.))
                                        .px(crate::ui::sp(8.))
                                        .rounded(crate::ui::rad(8.))
                                        .bg(theme::fill_selected())
                                        .text_color(theme::text_muted())
                                        .ty(Type::Label)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::mix(0.18)))
                                        .child(
                                            icon("square-lock02", 12.)
                                                .text_color(theme::text_muted()),
                                        )
                                        .child(name)
                                        // action: none, a method this agent listed for this chat.
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.choose_sign_in(&m, cx)
                                            }),
                                        )
                                    }))
                                    // The shell hides it when nothing can be sent.
                                    .when(self.can_tell_us && !no_folder, |row| {
                                        row.child(
                                            div()
                                                .id("tell-us")
                                                .flex()
                                                .items_center()
                                                .h(px(24.))
                                                .px(crate::ui::sp(8.))
                                                .rounded(crate::ui::rad(8.))
                                                .bg(theme::fill_selected())
                                                .text_color(theme::text_muted())
                                                .ty(Type::Label)
                                                .cursor_pointer()
                                                .hover(|s| s.bg(theme::mix(0.18)))
                                                .child(t!("agent-view-footer-tell-us"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let t = this.thread.read(cx);
                                                    let ev = ThreadViewEvent::TellUs {
                                                        error_event: t
                                                            .error_event()
                                                            .map(str::to_string),
                                                        agent: t.kind().id().to_string(),
                                                    };
                                                    cx.emit(ev);
                                                })),
                                        )
                                    })
                                    .when_some(log, |row, log| {
                                        row.child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .ty(Type::Caption)
                                                .text_color(theme::text_faint())
                                                .child(format!("Log: {}", log.display())),
                                        )
                                    }),
                            )
                            .when_some(key_form, |d, form| d.child(self.render_key_form(form, cx))),
                    )
                    .into_any_element()
            }
            _ if t.remote_sign_in().is_some() => self.render_remote_sign_in(cx),
            // Room for the raccoon perched on the composer.
            _ => div().h(px(40.)).into_any_element(),
        }
    }

    /// What the first prompt waits on, under it: its folder, then its agent.
    fn render_opening(&self, t: &Thread) -> AnyElement {
        let step = t.opening_elapsed();
        let agent = t.kind().label();
        let mut rows = div().flex().flex_col().gap(crate::ui::sp(6.));
        let making = match t.opening_folder() {
            Some(Folder::Making { copying }) => Some(*copying),
            Some(Folder::Made(took)) => {
                let name = t.cwd().file_name().unwrap_or_default().to_string_lossy();
                rows = rows.child(
                    step_row(
                        icon("tick02", 14.)
                            .text_color(theme::success())
                            .into_any_element(),
                        t!("opening-env-made"),
                        *took,
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::FONT_MONO)
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(name.into_owned()),
                    ),
                );
                None
            }
            _ => None,
        };
        let label = match making {
            Some(_) => t!("opening-env-making"),
            None => t!("opening-agent-starting", agent = agent),
        };
        let why = match making {
            Some(false) => (step >= SLOW_FOLDER).then(|| t!("opening-slow-server")),
            Some(true) => (step >= SLOW_FOLDER).then(|| t!("opening-slow-copy")),
            None => t
                .opening_detail()
                .or_else(|| (step >= SLOW_AGENT).then(|| t!("opening-slow-agent", agent = agent))),
        };
        rows.child(step_row(
            spinner(self.active, 14., theme::mix(0.45)),
            label,
            step,
        ))
        .when_some(why, |d, why| {
            d.child(
                div()
                    .flex()
                    .gap(crate::ui::sp(8.))
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    // Under the label, past the spinner.
                    .child(div().flex_none().w(px(14.)))
                    .child(div().flex_1().min_w_0().child(why)),
            )
        })
        .px(crate::ui::sp(16.))
        .pt(crate::ui::sp(8.))
        // Room for the raccoon perched on the composer.
        .pb(crate::ui::sp(32.))
        .into_any_element()
    }

    /// The key a registry agent's key method takes: one masked field per
    /// variable, and Save, which keeps it and signs in.
    fn render_key_form(&self, form: &KeyForm, cx: &Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            // Under the headline, past the icon, like the buttons above.
            .ml(px(22.))
            .children(
                form.fields
                    .iter()
                    .enumerate()
                    .map(|(i, (_, label, input, shown))| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(crate::ui::sp(4.))
                            .child(
                                div()
                                    .ty(Type::Caption)
                                    .text_color(theme::text_subtle())
                                    .child(label.clone()),
                            )
                            .child(super::cards::masked_field(
                                ("key-reveal", i),
                                Some(input.clone()),
                                *shown,
                                cx.listener(move |this, _, _, cx| this.toggle_key_reveal(i, cx)),
                            ))
                    }),
            )
            .when_some(form.error.clone(), |d, e| {
                d.child(div().ty(Type::Caption).text_color(red()).child(e))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .child(
                        crate::ui::button_with(
                            "save-key",
                            None,
                            t!("agent-view-footer-key-save"),
                            crate::ui::ButtonKind::Primary,
                            true,
                        )
                        // action: none, the key is in this footer's fields.
                        .on_click(cx.listener(|this, _, _, cx| this.save_key(cx))),
                    )
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(t!("agent-view-footer-key-where")),
                    ),
            )
            .into_any_element()
    }

    /// A session on a server whose agent is not signed in there: the server
    /// shows no error of its own here, so this says it and offers the sign-in,
    /// in a terminal on that server.
    fn render_remote_sign_in(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.thread.read(cx);
        div()
            .px(crate::ui::sp(16.))
            .pt(crate::ui::sp(8.))
            .pb(crate::ui::sp(40.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(8.))
                    .p(crate::ui::sp(12.))
                    .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
                    .border_1()
                    .border_color(theme::border_subtle())
                    .bg(theme::raised())
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(crate::ui::sp(8.))
                            .child(
                                div().pt(crate::ui::sp(4.)).child(
                                    icon("square-lock02", 14.).text_color(theme::text_subtle()),
                                ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .ty(Type::Body)
                                    .line_height(px(20.))
                                    .text_color(theme::text_muted())
                                    .child(t!(
                                        "agent-view-footer-server-not-signed-in",
                                        agent = t.kind().label()
                                    )),
                            ),
                    )
                    .child(
                        div().flex().pl(crate::ui::sp(22.)).child(
                            crate::ui::button_with(
                                "sign-in-on-server",
                                Some("square-lock02"),
                                t!("agent-view-footer-sign-in-terminal"),
                                crate::ui::ButtonKind::Primary,
                                true,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.thread.update(cx, |t, cx| t.request_login(cx))
                            })),
                        ),
                    ),
            )
            .into_any_element()
    }

    /// Asks before the first npm install of the agent's adapter: what, where and
    /// the command, which the user can also copy and run themselves.
    fn render_install(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.thread.read(cx);
        let Some(plan) = t.needs_install() else {
            return div().into_any_element();
        };
        let command = plan.command();
        let copied = markdown::was_copied(&command);
        let rows = [
            (
                t!("agent-view-footer-install-package"),
                plan.package.to_string(),
            ),
            (
                t!("agent-view-footer-install-folder"),
                plan.dir.display().to_string(),
            ),
            (t!("agent-view-footer-install-command"), command.clone()),
        ];
        // The design system's buttons: one primary action, the rest outlined.
        let button = |id: &'static str, glyph: &'static str, label: SharedString, primary: bool| {
            let kind = if primary {
                crate::ui::ButtonKind::Primary
            } else {
                crate::ui::ButtonKind::Outline
            };
            crate::ui::button_with(id, Some(glyph), label, kind, true)
        };
        div()
            .px(crate::ui::sp(16.))
            .pt(crate::ui::sp(8.))
            .pb(crate::ui::sp(40.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(8.))
                    .p(crate::ui::sp(12.))
                    .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
                    .border_1()
                    .border_color(theme::border_subtle())
                    .bg(theme::raised())
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(crate::ui::sp(8.))
                            .child(
                                div().pt(crate::ui::sp(4.)).child(
                                    icon("download04", 14.).text_color(theme::text_subtle()),
                                ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .ty(Type::Body)
                                    .line_height(px(20.))
                                    .text_color(theme::text_muted())
                                    .child(if t.kind().registry_id().is_some() {
                                        t!(
                                            "agent-view-footer-registry-needed",
                                            agent = t.kind().label()
                                        )
                                    } else {
                                        t!(
                                            "agent-view-footer-adapter-needed",
                                            agent = t.kind().label()
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("install-plan")
                            .flex()
                            .flex_col()
                            .gap(crate::ui::sp(2.))
                            .pl(crate::ui::sp(22.))
                            .ty(Type::Caption)
                            .line_height(px(17.))
                            .children(rows.into_iter().map(|(label, value)| {
                                div()
                                    .flex()
                                    .gap(crate::ui::sp(8.))
                                    .child(
                                        div()
                                            .w(px(60.))
                                            .flex_none()
                                            .text_color(theme::text_faint())
                                            .child(label),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_family(theme::FONT_MONO)
                                            .text_color(theme::text_subtle())
                                            .child(value),
                                    )
                            })),
                    )
                    .child(
                        div()
                            .pl(crate::ui::sp(22.))
                            .ty(Type::Caption)
                            .line_height(px(17.))
                            .text_color(theme::text_faint())
                            .child(if plan.kind.registry_id().is_some() {
                                t!("agent-view-footer-registry-yourself")
                            } else {
                                t!(
                                    "agent-view-footer-adapter-yourself",
                                    variable = plan.override_var()
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(8.))
                            .pl(crate::ui::sp(22.))
                            .child(
                                button(
                                    "install-adapter",
                                    "download04",
                                    t!("agent-view-footer-install"),
                                    true,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.thread.update(cx, |t, cx| t.install_adapter(cx))
                                    },
                                )),
                            )
                            .child(
                                button(
                                    "install-copy",
                                    if copied { "tick02" } else { "copy01" },
                                    // One label, so the buttons beside it stay put.
                                    t!("agent-view-footer-copy-command"),
                                    false,
                                )
                                .on_click(move |_, window, cx| {
                                    markdown::copy_with_feedback(&command, window, cx)
                                }),
                            )
                            .child(
                                button(
                                    "install-retry",
                                    "refresh01",
                                    t!("agent-view-footer-retry"),
                                    false,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| this.thread.update(cx, |t, cx| t.retry(cx)),
                                )),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// How tall `render_queue`'s card is, 0 without one: the raccoon sits on
    /// top of it. Its rows are 28 px unless their text wraps.
    pub fn queue_height(&self, cx: &App) -> f32 {
        let t = self.thread.read(cx);
        // The queued messages scroll past five rows (`QUEUE_LIST_H`).
        let rows = t.queued().len().min(5)
            + usize::from(t.limit_due().is_some())
            + usize::from(t.stuck().is_some())
            + usize::from(t.check_offer().is_some())
            + usize::from(t.watch_offer().is_some());
        if rows == 0 {
            return 0.;
        }
        // Padding top and bottom (it follows the Spacing setting, as in
        // `render_queue`), and the top border.
        (rows + usize::from(t.queue_paused())) as f32 * 28. + 2. * f32::from(crate::ui::sp(4.)) + 1.
    }

    pub(super) fn render_queue(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.thread.read(cx);
        let queue = t.queued();
        let stuck = t.stuck().map(|s| s.message());
        let offer = t.check_offer().map(str::to_string);
        let watch = t.watch_offer().map(watch_label);
        let limit = t.limit_due().map(crate::when::clock);
        if queue.is_empty()
            && limit.is_none()
            && stuck.is_none()
            && offer.is_none()
            && watch.is_none()
        {
            return None;
        }
        let paused = t.queue_paused();
        let busy = t.is_busy();
        // Prompts sent now go next; they need no button for it.
        let now = t.sending_now();
        let button = |id: &'static str, glyph: Option<&'static str>, label: SharedString| {
            crate::ui::labelled(div().id(id), gpui::Role::Button, label.clone())
                .flex()
                .flex_none()
                .items_center()
                .gap(crate::ui::sp(6.))
                .h(px(24.))
                .px(crate::ui::sp(6.))
                .rounded(crate::ui::rad(8.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::fill_selected()).text_color(theme::content()))
                .when_some(glyph, |d, g| {
                    d.child(icon(g, 14.).text_color(theme::text_subtle()))
                })
                .child(label)
        };
        Some(
            div()
                .w_full()
                .flex()
                .justify_center()
                .child(
                    div()
                        .w_full()
                        .max_w(px(COLUMN_W))
                        .px(crate::ui::sp(12.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .px(crate::ui::sp(8.))
                                .py(crate::ui::sp(4.))
                                .rounded_t(crate::ui::rad(10.))
                                .bg(theme::raised())
                                .ty(Type::Caption)
                                .text_color(theme::text_subtle())
                                .when_some(limit, |d, time| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(crate::ui::sp(8.))
                                            .min_h(px(28.))
                                            .when(
                                                stuck.is_some()
                                                    || offer.is_some()
                                                    || watch.is_some()
                                                    || paused
                                                    || !queue.is_empty(),
                                                |d| {
                                                    d.border_b_1()
                                                        .border_color(theme::border_subtle())
                                                },
                                            )
                                            .child(
                                                icon("clock01", 14.)
                                                    .text_color(theme::text_subtle()),
                                            )
                                            .child(
                                                div()
                                                    .id("limit-wait-message")
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_color(theme::text_muted())
                                                    .child(t!(
                                                        "agent-view-footer-limit-waiting",
                                                        time = time
                                                    )),
                                            )
                                            .child(
                                                button(
                                                    "limit-continue-now",
                                                    Some("play"),
                                                    t!("agent-view-footer-continue-now"),
                                                )
                                                // action: none, answers this session's wait for its usage limit.
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.thread.update(cx, |t, cx| {
                                                        t.continue_after_limit(true, cx)
                                                    })
                                                })),
                                            )
                                            .child(
                                                button(
                                                    "limit-dont-continue",
                                                    None,
                                                    t!("agent-view-footer-dont-continue"),
                                                )
                                                // action: none, answers this session's wait for its usage limit.
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.thread
                                                        .update(cx, |t, cx| t.dont_continue(cx))
                                                })),
                                            )
                                            // The buttons stay by the words, clear of the raccoon on the right.
                                            .child(div().flex_1()),
                                    )
                                })
                                .when_some(stuck, |d, message| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(crate::ui::sp(8.))
                                            .min_h(px(28.))
                                            .when(!queue.is_empty(), |d| {
                                                d.border_b_1().border_color(theme::border_subtle())
                                            })
                                            .child(
                                                icon("alert-circle", 14.).text_color(theme::warn()),
                                            )
                                            .child(
                                                div()
                                                    .id("stuck-message")
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_color(theme::text_muted())
                                                    .child(message),
                                            )
                                            .child(
                                                button(
                                                    "stuck-rethink",
                                                    Some("rotate-ccw"),
                                                    t!("agent-view-footer-rethink"),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.thread.update(cx, |t, cx| t.rethink(cx))
                                                })),
                                            )
                                            .child(
                                                button(
                                                    "stuck-keep",
                                                    None,
                                                    t!("agent-view-footer-keep-going"),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.thread.update(cx, |t, cx| t.keep_going(cx))
                                                })),
                                            ),
                                    )
                                })
                                .when_some(offer, |d, command| {
                                    let answer = |answer: CheckAnswer| {
                                        cx.listener(move |this, _, _, cx| {
                                            this.thread.update(cx, |t, cx| {
                                                t.answer_check_offer(answer, cx)
                                            })
                                        })
                                    };
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(crate::ui::sp(8.))
                                            .min_h(px(28.))
                                            .when(
                                                watch.is_some() || !queue.is_empty() || paused,
                                                |d| {
                                                    d.border_b_1()
                                                        .border_color(theme::border_subtle())
                                                },
                                            )
                                            .child(
                                                icon("checkmark-circle02", 14.)
                                                    .text_color(theme::text_subtle()),
                                            )
                                            .child(
                                                div()
                                                    .id("check-offer-message")
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_color(theme::text_muted())
                                                    .child(t!(
                                                        "agent-view-footer-check-offer",
                                                        command = command.as_str()
                                                    )),
                                            )
                                            .child(
                                                button(
                                                    "check-offer-use",
                                                    None,
                                                    t!("agent-view-footer-check-use"),
                                                )
                                                .on_click(answer(CheckAnswer::Use)),
                                            )
                                            .child(
                                                button(
                                                    "check-offer-edit",
                                                    None,
                                                    t!("agent-view-footer-check-edit"),
                                                )
                                                .on_click(answer(CheckAnswer::Edit)),
                                            )
                                            .child(
                                                button(
                                                    "check-offer-never",
                                                    None,
                                                    t!("agent-view-footer-check-never"),
                                                )
                                                .on_click(answer(CheckAnswer::Never)),
                                            ),
                                    )
                                })
                                .when_some(watch, |d, label| {
                                    let answer = |watch: bool| {
                                        cx.listener(move |this, _, _, cx| {
                                            this.thread
                                                .update(cx, |t, cx| t.answer_watch_offer(watch, cx))
                                        })
                                    };
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(crate::ui::sp(8.))
                                            .min_h(px(28.))
                                            .when(!queue.is_empty() || paused, |d| {
                                                d.border_b_1().border_color(theme::border_subtle())
                                            })
                                            .child(
                                                icon("git-pull-request", 14.)
                                                    .text_color(theme::text_subtle()),
                                            )
                                            .child(
                                                div()
                                                    .id("watch-offer-message")
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_color(theme::text_muted())
                                                    .child(t!(
                                                        "agent-view-footer-watch-offer",
                                                        target = label.as_str()
                                                    )),
                                            )
                                            .child(
                                                button(
                                                    "watch-offer-yes",
                                                    None,
                                                    t!("agent-view-footer-watch"),
                                                )
                                                .on_click(answer(true)),
                                            )
                                            .child(
                                                button(
                                                    "watch-offer-no",
                                                    None,
                                                    t!("agent-view-footer-watch-not-now"),
                                                )
                                                .on_click(answer(false)),
                                            ),
                                    )
                                })
                                .when(paused, |d| {
                                    d.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(crate::ui::sp(8.))
                                            .h(px(28.))
                                            .border_b_1()
                                            .border_color(theme::border_subtle())
                                            .child(
                                                icon("pause", 14.).text_color(theme::text_subtle()),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .child(t!("agent-view-footer-queue-paused")),
                                            )
                                            .child(
                                                div()
                                                    .id("queue-resume")
                                                    .flex()
                                                    .items_center()
                                                    .gap(crate::ui::sp(6.))
                                                    .h(px(24.))
                                                    .px(crate::ui::sp(6.))
                                                    .rounded(crate::ui::rad(8.))
                                                    .cursor_pointer()
                                                    .hover(|s| {
                                                        s.bg(theme::fill_selected())
                                                            .text_color(theme::content())
                                                    })
                                                    .child(
                                                        icon("play", 14.)
                                                            .text_color(theme::text_subtle()),
                                                    )
                                                    .child("Resume")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.thread
                                                            .update(cx, |t, cx| t.resume_queue(cx))
                                                    })),
                                            ),
                                    )
                                })
                                // A long queue scrolls in place: the transcript above keeps its room.
                                .child(
                                    div()
                                        .id("queue-list")
                                        .flex()
                                        .flex_col()
                                        .max_h(px(QUEUE_LIST_H))
                                        .overflow_y_scroll()
                                        .children(queue.iter().enumerate().map(|(i, text)| {
                                            // By its text too: a server's queue may move before the click gets there.
                                            let (sent, dropped) = (text.clone(), text.clone());
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(crate::ui::sp(8.))
                                                .min_h(px(28.))
                                                .when(i > 0, |d| {
                                                    d.border_t_1()
                                                        .border_color(theme::border_subtle())
                                                })
                                                .child(
                                                    icon(
                                                        if i < now {
                                                            "arrow-up01"
                                                        } else {
                                                            "list-end"
                                                        },
                                                        14.,
                                                    )
                                                    .text_color(theme::text_subtle()),
                                                )
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .truncate()
                                                        .text_color(theme::text_muted())
                                                        .child(queued_line(text)),
                                                )
                                                .when(i >= now, |d| {
                                                    d.child(
                                                    div()
                                                        .id(("queue-now", i))
                                                        .group("queue-now")
                                                        .size(px(24.))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .rounded(crate::ui::rad(8.))
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(theme::fill_selected()))
                                                        .tooltip(crate::ui::tip_text(if busy {
                                                            t!("agent-view-footer-interrupt-send")
                                                        } else {
                                                            t!("agent-view-footer-send-now")
                                                        }))
                                                        .child(hover_icon(
                                                            "arrow-up01",
                                                            14.,
                                                            theme::text_subtle(),
                                                            theme::content(),
                                                            "queue-now",
                                                        ))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.thread.update(cx, |t, cx| {
                                                                    t.unqueue(i, &sent, true, cx)
                                                                })
                                                            },
                                                        )),
                                                )
                                                })
                                                .child(
                                                    div()
                                                        .id(("queue-del", i))
                                                        .group("queue-del")
                                                        .size(px(24.))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .rounded(crate::ui::rad(8.))
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(theme::fill_selected()))
                                                        .child(hover_icon(
                                                            "delete02",
                                                            14.,
                                                            theme::text_subtle(),
                                                            theme::content(),
                                                            "queue-del",
                                                        ))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.thread.update(cx, |t, cx| {
                                                                    t.unqueue(
                                                                        i, &dropped, false, cx,
                                                                    )
                                                                })
                                                            },
                                                        )),
                                                )
                                        })),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }
}

/// A queued prompt on its line.
fn queued_line(text: &str) -> String {
    #[cfg(feature = "bots")]
    return asides::queued(text);
    #[cfg(not(feature = "bots"))]
    text.replace('\n', " ")
}

/// `#41` of a pull request's address, or the address when it names none.
fn watch_label(url: &str) -> String {
    match url.rsplit('/').next().filter(|n| n.parse::<u64>().is_ok()) {
        Some(n) => format!("#{n}"),
        None => url.to_string(),
    }
}
