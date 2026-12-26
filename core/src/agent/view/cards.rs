//! Cards that wait on the user inside the transcript: permissions, spec plans,
//! questions, secrets and rewinds.

use super::*;
use crate::agent::PermissionOption;
use crate::ui::Type;

impl ThreadView {
    /// Confirmation for going back to before a prompt: what happens to the files.
    pub(super) fn rewind_card(
        &self,
        plan: &RewindPlan,
        cwd: &Path,
        cx: &Context<Self>,
    ) -> AnyElement {
        const SHOWN: usize = 8;
        let rel = |p: &str| {
            Path::new(p)
                .strip_prefix(cwd)
                .map(|r| r.display().to_string())
                .unwrap_or_else(|_| p.to_string())
        };
        // Each file, and whether the rewind deletes it rather than restores it.
        let mut rows: Vec<(bool, String)> = plan
            .restore_paths()
            .map(|p| (false, rel(p)))
            .chain(plan.delete_paths().map(|p| (true, rel(p))))
            .collect();
        let hidden = rows.len().saturating_sub(SHOWN);
        rows.truncate(SHOWN);
        let summary = if plan.loading {
            t!("agent-view-cards-rewind-checking").to_string()
        } else if plan.restore.is_empty() && plan.delete.is_empty() {
            t!("agent-view-cards-rewind-no-files").to_string()
        } else {
            t!("agent-view-cards-rewind-files").to_string()
        };
        let busy = plan.loading || plan.running;
        div()
            .id("rewind")
            .mx(px(16.))
            .mb(px(12.))
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .p(crate::ui::sp(12.))
            .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
            .border_1()
            .border_color(amber().opacity(0.35))
            .bg(theme::raised())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .child(icon("undo", 14.).text_color(amber()))
                    .child(
                        div()
                            .ty(Type::Body)
                            .text_color(theme::text_muted())
                            .child(t!("agent-view-cards-rewind-title")),
                    ),
            )
            .child(
                div()
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(if plan.in_place {
                        t!("agent-view-cards-rewind-body-in-place", summary = summary)
                    } else if plan.message_id.is_empty() && plan.entry > 0 {
                        // Nothing to fork at, and not the first prompt: the
                        // new session knows none of what was said before.
                        t!("agent-view-cards-rewind-body-fresh", summary = summary)
                    } else {
                        t!("agent-view-cards-rewind-body", summary = summary)
                    }),
            )
            .when(!rows.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .px(crate::ui::sp(8.))
                        .py(crate::ui::sp(6.))
                        .rounded(crate::ui::rad(12.))
                        .bg(theme::fill_hover())
                        .font_family(theme::FONT_MONO)
                        .ty(Type::Mono)
                        .line_height(px(20.))
                        .children(rows.into_iter().map(|(delete, path)| {
                            div()
                                .flex()
                                .gap(crate::ui::sp(8.))
                                .child(
                                    div()
                                        .w(px(56.))
                                        .flex_none()
                                        .text_color(if delete {
                                            theme::text_faint()
                                        } else {
                                            theme::text_subtle()
                                        })
                                        .child(if delete {
                                            t!("agent-view-tool-rows-delete")
                                        } else {
                                            t!("agent-view-cards-rewind-restore")
                                        }),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_color(theme::text_muted())
                                        .child(path),
                                )
                        }))
                        .when(hidden > 0, |d| {
                            d.child(
                                div()
                                    .text_color(theme::text_subtle())
                                    .child(t!("agent-view-cards-rewind-more", count = hidden)),
                            )
                        }),
                )
            })
            .when(!plan.evicted.is_empty(), |d| {
                let names: Vec<String> = plan.evicted.iter().map(|(p, _)| rel(p)).collect();
                d.child(div().ty(Type::Label).text_color(amber()).child(t!(
                    "agent-view-cards-rewind-no-snapshot",
                    files = names.join(", ")
                )))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .when(!plan.running, |d| {
                        d.child(
                            crate::ui::button(
                                "rewind-cancel",
                                t!("agent-view-cards-rewind-cancel"),
                                crate::ui::ButtonKind::Outline,
                                true,
                            )
                            // action: none, answers this session's rewind card.
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.thread.update(cx, |t, cx| t.cancel_rewind(cx))
                            })),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        crate::ui::button(
                            "rewind-go",
                            if plan.running {
                                t!("agent-view-cards-rewind-running")
                            } else {
                                t!("agent-view-cards-rewind-go")
                            },
                            crate::ui::ButtonKind::Primary,
                            !busy,
                        )
                        .when(!busy, |d| {
                            // action: none, answers this session's rewind card.
                            d.on_click(cx.listener(|this, _, _, cx| {
                                this.thread.update(cx, |t, cx| t.confirm_rewind(cx))
                            }))
                        }),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn permission_card(
        &self,
        p: &PermissionRequest,
        tool: Option<&ToolCall>,
        cwd: &Path,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let focused = self.focus.is_focused(window);
        if let Some(plan) = &p.plan {
            return self.plan_permission_card(p, plan, focused, cx);
        }
        let agent = self.thread.read(cx).kind().label();
        let question = match &p.keychain {
            Some(name) => t!("agent-keychain-asks", name = name).to_string(),
            None => permission_title(agent, tool, cwd),
        };
        let why: Option<SharedString> = match &p.secret {
            Some(file) => Some(crate::agent::secret_reads::why(file).into()),
            None => p.keychain.as_ref().map(|_| t!("agent-keychain-asks-why")),
        };
        let mono = |id: &'static str, text: &str| {
            Self::reveal_handle(cx)
                .text(
                    div()
                        .id(id)
                        .max_h(px(128.))
                        .overflow_hidden()
                        .px(crate::ui::sp(8.))
                        .py(crate::ui::sp(8.))
                        .rounded(crate::ui::rad(12.))
                        .bg(theme::fill_hover())
                        .font_family(theme::FONT_MONO)
                        .ty(Type::Mono)
                        .line_height(px(20.))
                        .text_color(theme::text_muted()),
                    text,
                )
                .into_any_element()
        };
        let preview: Option<AnyElement> = tool
            .and_then(|t| {
                t.content.iter().find_map(|c| match c {
                    ToolContent::Diff {
                        path,
                        old_text,
                        new_text,
                    } => Some(diff_card(
                        path,
                        old_text.as_deref(),
                        new_text,
                        cwd,
                        &Self::reveal_handle(cx),
                    )),
                    _ => None,
                })
            })
            .or_else(|| {
                // Its title is for devices that show no more than that.
                if p.keychain.is_some() {
                    return None;
                }
                permission_asks(tool, &p.title).map(|what| mono("permission-command", &what))
            });
        div()
            .id("permission")
            .mt(px(6.))
            .mb(px(6.))
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .p(crate::ui::sp(12.))
            // Raised off the sheet; the amber hairline says it waits on you.
            .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
            .border_1()
            .border_color(amber().opacity(if focused { 0.45 } else { 0.22 }))
            .bg(theme::raised())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .child(icon("shield-alert", 14.).text_color(amber()))
                    .child(
                        Self::reveal_handle(cx).text(
                            div()
                                .id("permission-question")
                                .flex_1()
                                .min_w_0()
                                .ty(Type::Body)
                                .text_color(theme::text_muted()),
                            &question,
                        ),
                    ),
            )
            .when_some(preview, |d, p| d.child(p))
            .when_some(why, |d, why| {
                d.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(crate::ui::sp(8.))
                        .ty(Type::Caption)
                        .text_color(theme::text_muted())
                        .child(icon("square-lock02", 14.).flex_none().text_color(amber()))
                        .child(div().flex_1().min_w_0().child(why)),
                )
            })
            .child(self.permission_options(
                p,
                "perm-opt",
                t!("agent-view-cards-permission-keys"),
                focused,
                cx,
            ))
            // a11y: a click anywhere on the card gives it the keyboard; its buttons are the controls.
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// The answers to a request: the ones that reject on the left, the ones
    /// that allow on the right, ending with the one Enter picks. Each keeps
    /// the digit of its place in the agent's list, so 1 answers what it did.
    fn permission_options(
        &self,
        p: &PermissionRequest,
        id: &'static str,
        keys: SharedString,
        focused: bool,
        cx: &Context<Self>,
    ) -> Div {
        let order = option_order(&p.options);
        let primary = order.last().copied().filter(|&i| p.options[i].is_allow());
        let first_allow = order
            .iter()
            .position(|&i| p.options[i].is_allow())
            .unwrap_or(order.len());
        let button = |i: usize| {
            let o = &p.options[i];
            let is_primary = Some(i) == primary;
            let opt = o.id.clone();
            crate::ui::button(
                (id, i),
                o.name.clone(),
                if is_primary {
                    crate::ui::ButtonKind::Primary
                } else {
                    crate::ui::ButtonKind::Outline
                },
                true,
            )
            .when(i < 9, |d| {
                d.child(
                    div()
                        .font_family(theme::FONT_MONO)
                        .ty(Type::Caption)
                        .opacity(0.6)
                        .child(format!("{}", i + 1)),
                )
            })
            // action: none, answers this session's permission request.
            .on_click(cx.listener(move |this, _, window, cx| {
                let opt = opt.clone();
                this.thread
                    .update(cx, |t, cx| t.respond_permission(&opt, cx));
                this.after_permission(window, cx);
            }))
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(crate::ui::sp(6.))
            .children(order[..first_allow].iter().map(|&i| button(i)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .px(crate::ui::sp(6.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(if focused {
                        keys
                    } else {
                        t!("agent-view-cards-click-for-keyboard")
                    }),
            )
            .children(order[first_allow..].iter().map(|&i| button(i)))
    }

    /// What the session waits on, in a few words for the jump button.
    pub(super) fn asks_for(&self, cx: &App) -> SharedString {
        let t = self.thread.read(cx);
        let Some(p) = t.pending_permission() else {
            return t!("agent-view-jump-ask-secret");
        };
        if p.plan.is_some() {
            return t!("agent-view-jump-ask-plan");
        }
        if p.keychain.is_some() {
            return t!("agent-view-jump-ask-keychain");
        }
        let tool = t.entries().iter().find_map(|e| match &**e {
            Entry::Tool(tool) if tool.id == p.tool_call_id => Some(tool),
            _ => None,
        });
        wants_short(wants(tool, t.shown_cwd()))
    }

    /// Spec mode's exit request: the plan, then Approve / Keep planning.
    pub(super) fn plan_permission_card(
        &self,
        p: &PermissionRequest,
        plan: &crate::agent::thread::SpecPlan,
        focused: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let blocks = self.plan_blocks(&plan.plan);
        let title = if plan.title.trim().is_empty() {
            t!("agent-view-cards-plan-ready").to_string()
        } else {
            plan.title.clone()
        };
        div()
            .id("spec-plan")
            .mt(px(6.))
            .mb(px(6.))
            .flex()
            .flex_col()
            // Raised off the sheet; the amber hairline says it waits on you.
            .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
            .border_1()
            .border_color(amber().opacity(if focused { 0.45 } else { 0.22 }))
            .bg(theme::raised())
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .px(crate::ui::sp(12.))
                    .py(crate::ui::sp(8.))
                    .child(icon("note01", 14.).text_color(amber()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ty(Type::Body)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_muted())
                            .child(title),
                    )
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(
                                if self.thread.read(cx).kind() == crate::agent::AgentKind::Droid {
                                    t!("agent-view-cards-spec")
                                } else {
                                    t!("agent-view-cards-plan")
                                },
                            ),
                    ),
            )
            .child(
                div()
                    .id("spec-plan-body")
                    .max_h(px(360.))
                    .overflow_y_scroll()
                    .px(crate::ui::sp(12.))
                    .py(crate::ui::sp(4.))
                    .child(self.surface_of(PLAN_SURFACE, &blocks, MdStyle::reply(), cx)),
            )
            .child(div().px(crate::ui::sp(12.)).py(crate::ui::sp(8.)).child(
                self.permission_options(
                    p,
                    "plan-opt",
                    t!("agent-view-cards-plan-keys"),
                    focused,
                    cx,
                ),
            ))
            // a11y: a click anywhere on the card gives it the keyboard; its buttons are the controls.
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// AskUser: each question with its options as toggles plus a free-text field.
    pub(super) fn question_card(&self, req: &AskUserRequest, cx: &Context<Self>) -> AnyElement {
        let ready = self.answers(req, cx).is_some();
        let ask = self.ask.as_ref();
        div()
            .id("ask-user")
            .mt(px(6.))
            .mb(px(6.))
            .flex()
            .flex_col()
            .gap(crate::ui::sp(12.))
            .p(crate::ui::sp(12.))
            .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
            .border_1()
            .border_color(amber().opacity(0.35))
            .bg(theme::raised())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .children(req.questions.iter().enumerate().map(|(qi, q)| {
                let picked: &[usize] = ask
                    .and_then(|a| a.picked.get(qi))
                    .map_or(&[], Vec::as_slice);
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(8.))
                            .child(icon("help-circle", 14.).text_color(amber()))
                            .when(!q.topic.is_empty(), |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .px(crate::ui::sp(6.))
                                        .rounded(crate::ui::rad(4.))
                                        .bg(theme::fill_hover())
                                        .ty(Type::Caption)
                                        .text_color(theme::text_subtle())
                                        .child(crate::redact::chat_text(&q.topic).0.into_owned()),
                                )
                            })
                            .child(
                                Self::reveal_handle(cx).text(
                                    div()
                                        .id(("ask-question", qi))
                                        .flex_1()
                                        .min_w_0()
                                        .ty(Type::Body)
                                        .text_color(theme::text_muted()),
                                    &q.question,
                                ),
                            )
                            .when(q.multi, |d| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .ty(Type::Caption)
                                        .text_color(theme::text_faint())
                                        .child(t!("agent-view-cards-question-pick-any")),
                                )
                            })
                            .when(qi == 0 && req.asked > 0, |d| d.child(asked_at(req.asked))),
                    )
                    .when(!q.options.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(crate::ui::sp(6.))
                                .pl(crate::ui::sp(22.))
                                .children(q.options.iter().enumerate().map(|(oi, label)| {
                                    let on = picked.contains(&oi);
                                    let multi = q.multi;
                                    div()
                                        .id(("ask-opt", qi * 100 + oi))
                                        .flex()
                                        .items_center()
                                        .gap(crate::ui::sp(6.))
                                        .h(px(24.))
                                        .px(crate::ui::sp(8.))
                                        .rounded(crate::ui::rad(8.))
                                        .ty(Type::Label)
                                        .cursor_pointer()
                                        .map(|d| {
                                            if on {
                                                d.bg(theme::content())
                                                    .text_color(theme::background())
                                                    .hover(|s| s.bg(theme::mix(0.8)))
                                            } else {
                                                d.bg(theme::fill_selected())
                                                    .text_color(theme::text_muted())
                                                    .hover(|s| s.bg(theme::mix(0.18)))
                                            }
                                        })
                                        .when(on, |d| {
                                            d.child(
                                                icon("tick02", 12.).text_color(theme::background()),
                                            )
                                        })
                                        // A click picks the option, so a secret in
                                        // it stays hidden.
                                        .child(crate::redact::chat_text(label).0.into_owned())
                                        .role(gpui::Role::Button)
                                        .aria_label(crate::redact::chat_text(label).0.into_owned())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_pick(qi, oi, multi, cx)
                                        }))
                                })),
                        )
                    })
                    .when_some(ask.and_then(|a| a.inputs.get(qi)).cloned(), |d, input| {
                        if q.secret {
                            let shown = ask
                                .and_then(|a| a.revealed.get(qi))
                                .copied()
                                .unwrap_or(false);
                            return d.child(div().ml(px(22.)).child(masked_field(
                                ("ask-reveal", qi),
                                Some(input),
                                shown,
                                cx.listener(move |this, _, _, cx| this.toggle_ask_reveal(qi, cx)),
                            )));
                        }
                        d.child(
                            div()
                                .ml(px(22.))
                                .h(px(28.))
                                .flex()
                                .items_center()
                                .px(crate::ui::sp(8.))
                                .rounded(crate::ui::rad(8.))
                                .border_1()
                                .border_color(theme::border_strong())
                                .bg(theme::fill_raised())
                                .ty(Type::Body)
                                .child(input),
                        )
                    })
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .pl(crate::ui::sp(22.))
                    .child(
                        div()
                            .id("ask-submit")
                            .flex()
                            .items_center()
                            .h(px(24.))
                            .px(crate::ui::sp(8.))
                            .rounded(crate::ui::rad(8.))
                            .ty(Type::Label)
                            .bg(theme::content())
                            .text_color(theme::background())
                            .when(ready, |d| {
                                d.cursor_pointer().hover(|s| s.bg(theme::mix(0.8)))
                            })
                            .when(!ready, |d| d.opacity(0.4))
                            .role(gpui::Role::Button)
                            .aria_label(t!("agent-view-cards-ask-answer"))
                            .child(t!("agent-view-cards-ask-answer"))
                            .when(ready, |d| {
                                d.on_click(cx.listener(|this, _, _, cx| this.submit_answers(cx)))
                            }),
                    )
                    .child(
                        div()
                            .id("ask-skip")
                            .flex()
                            .items_center()
                            .h(px(24.))
                            .px(crate::ui::sp(8.))
                            .rounded(crate::ui::rad(8.))
                            .ty(Type::Label)
                            .cursor_pointer()
                            .bg(theme::fill_selected())
                            .text_color(theme::text_muted())
                            .hover(|s| s.bg(theme::mix(0.18)))
                            .child(t!("agent-view-cards-ask-skip"))
                            .role(gpui::Role::Button)
                            .aria_label(t!("agent-view-cards-ask-skip"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                // A server's question keeps its answers until
                                // the server says it is gone.
                                if !this.thread.read(cx).is_remote() {
                                    this.ask = None;
                                }
                                this.thread.update(cx, |t, cx| t.skip_question(cx));
                                this.remeasure_last();
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(t!("agent-view-cards-question-enter-sends")),
                    ),
            )
            .into_any_element()
    }
}

impl ThreadView {
    /// `request_secret`: masked inputs the agent never sees, with Save and
    /// Decline. What is typed goes to `secret::keep`, and the agent gets a
    /// handle, or to `secret::file` after the card said so, and it gets a path.
    pub(super) fn secret_card(&self, req: &SecretRequest, cx: &Context<Self>) -> AnyElement {
        // A server reached over plain http: only Decline, nothing to type.
        let private = self.thread.read(cx).secret_private();
        let ready = private && self.secret_ready(cx);
        let state = self.secret.as_ref().filter(|s| s.id == req.id);
        let error = state.and_then(|s| s.error.clone());
        let can_keep = private && self.thread.read(cx).can_keep_secrets();
        let keep = state.is_some_and(|s| s.keep);
        let manager = state.is_some_and(|s| s.manager);
        let reading = state.is_some_and(|s| s.reading);
        let note = state.and_then(|s| s.note.clone());
        let keychain = state.and_then(|s| s.keychain.as_ref());
        let to_keychain = keychain.is_some_and(|k| k.on);
        // A cloud environment's: the value stays out of it.
        let cloud = to_keychain && self.thread.read(cx).is_remote();
        let button = |id: &'static str, label: &'static str, primary: bool, on: bool| {
            crate::ui::labelled(div().id(id), gpui::Role::Button, label)
                .flex()
                .items_center()
                .h(px(24.))
                .px(crate::ui::sp(8.))
                .rounded(crate::ui::rad(8.))
                .ty(Type::Label)
                .map(|d| {
                    if primary {
                        d.bg(theme::content()).text_color(theme::background())
                    } else {
                        d.bg(theme::fill_selected()).text_color(theme::text_muted())
                    }
                })
                .when(on, |d| {
                    d.cursor_pointer().hover(move |s| {
                        s.bg(if primary {
                            theme::mix(0.8)
                        } else {
                            theme::mix(0.18)
                        })
                    })
                })
                .when(!on, |d| d.opacity(0.4))
                .child(label)
        };
        div()
            .id("secret-card")
            .mt(px(6.))
            .mb(px(6.))
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .p(crate::ui::sp(12.))
            .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
            .border_1()
            .border_color(amber().opacity(0.35))
            .bg(theme::raised())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .child(icon("square-lock02", 14.).text_color(amber()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ty(Type::Body)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::text_muted())
                            .child(req.label.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .child(t!("agent-view-cards-secret-private")),
                    ),
            )
            .child(
                div()
                    .pl(crate::ui::sp(22.))
                    .ty(Type::Caption)
                    .text_color(theme::text_subtle())
                    .child(req.reason.clone()),
            )
            .when_some(req.url.clone(), |d, url| {
                d.child(
                    crate::ui::labelled(div().id("secret-url"), gpui::Role::Link, url.clone())
                        .ml(crate::ui::sp(22.))
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(4.))
                        .ty(Type::Label)
                        .text_color(theme::link())
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .child(icon("link-square02", 12.).text_color(theme::link()))
                        .child(url.clone())
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
            })
            .when(req.deliver == crate::agent::secret::Deliver::File, |d| {
                d.child(
                    div()
                        .pl(crate::ui::sp(22.))
                        .ty(Type::Label)
                        .text_color(amber())
                        .child(crate::t!("agent-secret-file-notice")),
                )
            })
            .when(!private, |d| {
                d.child(
                    div()
                        .pl(crate::ui::sp(22.))
                        .ty(Type::Label)
                        .text_color(theme::danger())
                        .child(crate::t!("agent-secret-not-private")),
                )
            })
            .when(private && state.is_some(), |d| {
                d.child(
                    div()
                        .pl(crate::ui::sp(22.))
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(8.))
                        .child(
                            crate::ui::segmented().children(
                                [
                                    (false, t!("agent-view-cards-secret-value")),
                                    (true, t!("agent-view-cards-secret-manager")),
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(i, (on, label))| {
                                    crate::ui::segment(
                                        ("secret-source", i),
                                        None,
                                        label,
                                        on == manager,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| this.set_secret_manager(on, cx),
                                    ))
                                }),
                            ),
                        )
                        .when(manager, |d| {
                            d.child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .ty(Type::Caption)
                                    .text_color(theme::text_faint())
                                    .child(t!("agent-view-cards-secret-manager-hint")),
                            )
                        }),
                )
            })
            .children(
                req.fields
                    .iter()
                    .enumerate()
                    .filter(|_| private)
                    .map(|(i, field)| {
                        let input = state.and_then(|s| s.inputs.get(i)).cloned();
                        let shown = state
                            .and_then(|s| s.revealed.get(i))
                            .copied()
                            .unwrap_or(false);
                        div()
                            .pl(crate::ui::sp(22.))
                            .flex()
                            .flex_col()
                            .gap(crate::ui::sp(4.))
                            .child(
                                div()
                                    .ty(Type::Caption)
                                    .text_color(theme::text_subtle())
                                    .child(field.label.clone()),
                            )
                            .map(|d| {
                                if manager {
                                    // A reference is not a secret: no Show.
                                    d.child(
                                        div()
                                            .h(px(28.))
                                            .flex()
                                            .items_center()
                                            .px(crate::ui::sp(8.))
                                            .rounded(crate::ui::rad(8.))
                                            .border_1()
                                            .border_color(theme::border_strong())
                                            .bg(theme::fill_raised())
                                            .ty(Type::Body)
                                            .children(input),
                                    )
                                } else {
                                    d.child(masked_field(
                                        ("secret-reveal", i),
                                        input,
                                        shown,
                                        cx.listener(move |this, _, _, cx| {
                                            this.toggle_reveal(i, cx)
                                        }),
                                    ))
                                }
                            })
                    }),
            )
            .when(can_keep, |d| {
                d.child(
                    save_switch("secret-keep", t!("agent-view-cards-secret-keep"), keep)
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_keep_secret(cx))),
                )
            })
            .when(keychain.is_some() && !manager, |d| {
                let label = t!("agent-view-cards-secret-keychain");
                d.child(
                    save_switch("secret-keychain", label, to_keychain)
                        // action: none, a switch on this session's secret card.
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_secret_to_keychain(cx))),
                )
            })
            .when_some(state.filter(|_| keep || to_keychain), |d, s| {
                d.child(labelled_field(
                    t!("agent-view-cards-secret-name"),
                    s.name.clone(),
                ))
            })
            .when_some(keychain.filter(|k| k.on), |d, k| {
                d.child(labelled_field(t!("keychain-hosts"), k.hosts.clone()))
                    .child(
                        labelled_field(t!("keychain-variable-label"), k.variable.clone()).child(
                            div()
                                .ty(Type::Caption)
                                .text_color(theme::text_faint())
                                .child(t!("agent-view-cards-secret-keychain-hint")),
                        ),
                    )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .pl(crate::ui::sp(22.))
                    .child(button("secret-save", "Save", true, ready).when(ready, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.save_secret(cx)))
                    }))
                    .child(
                        button("secret-decline", "Decline", false, true)
                            .on_click(cx.listener(|this, _, _, cx| this.decline_secret(cx))),
                    )
                    .when(manager && private, |d| {
                        d.child(button("secret-check", "Check", false, !reading).when(
                            !reading,
                            |d| {
                                d.on_click(
                                    cx.listener(|this, _, _, cx| this.check_secret_references(cx)),
                                )
                            },
                        ))
                        .child(
                            button("secret-refresh", "Refresh", false, !reading).when(
                                !reading,
                                |d| {
                                    d.on_click(cx.listener(|this, _, _, cx| {
                                        this.refresh_secret_references(cx)
                                    }))
                                },
                            ),
                        )
                    })
                    .child(div().flex_1())
                    .child(div().min_w_0().ty(Type::Caption).map(|d| {
                        match (&error, &note) {
                            (Some(e), _) => d.text_color(theme::danger()).child(e.clone()),
                            _ if reading && to_keychain => d
                                .text_color(theme::text_faint())
                                .child(t!("agent-view-cards-secret-keychain-saving")),
                            _ if reading => d
                                .text_color(theme::text_faint())
                                .child(t!("agent-view-cards-secret-reading")),
                            (None, Some(n)) => d.text_color(theme::success()).child(n.clone()),
                            _ if !private => d,
                            _ if manager && keep => d
                                .text_color(theme::text_faint())
                                .child(t!("agent-view-cards-secret-keeps-reference")),
                            _ if cloud => d
                                .text_color(theme::text_faint())
                                .child(t!("agent-view-cards-secret-placeholder")),
                            _ => d
                                .text_color(theme::text_faint())
                                .child(t!("agent-view-cards-secret-handle")),
                        }
                    })),
            )
            .into_any_element()
    }
}

/// Whether every task of a plan is done: then a settled turn folds its card.
pub(super) fn plan_done(entries: &[PlanEntry]) -> bool {
    !entries.is_empty() && entries.iter().all(|e| e.status == PlanStatus::Completed)
}

/// The Tasks card's first line. `fold` is whether it is open, for a card
/// that folds: it then says "5 of 5 done" and ends in a chevron.
pub(super) fn plan_head(entries: &[PlanEntry], fold: Option<bool>) -> Div {
    let done = entries
        .iter()
        .filter(|e| e.status == PlanStatus::Completed)
        .count();
    let count = match fold {
        Some(_) => t!("agent-view-tasks-done", done = done, total = entries.len()).to_string(),
        None => format!("{done}/{}", entries.len()),
    };
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(8.))
        .px(crate::ui::sp(8.))
        .py(crate::ui::sp(8.))
        .child(icon("list-end", 16.).text_color(theme::text_subtle()))
        .child(
            div()
                .font_family(theme::FONT_MONO)
                .ty(Type::Mono)
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::text_muted())
                .child(t!("agent-view-tasks")),
        )
        .child(
            div()
                .px(crate::ui::sp(8.))
                .py(crate::ui::sp(1.))
                .rounded_full()
                .bg(theme::fill_hover())
                .font_family(theme::FONT_MONO)
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(count),
        )
        .child(div().flex_1())
        .when_some(fold, |d, open| {
            d.child(super::chevron(
                "tasks-chevron",
                open,
                icon("arrow-right01", 12.).text_color(theme::text_faint()),
            ))
        })
}

/// The Tasks card whole and open, for where it never folds.
pub(super) fn plan_card(entries: &[PlanEntry]) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
        .bg(theme::raised())
        .overflow_hidden()
        .child(plan_head(entries, None))
        .child(plan_rows(entries))
        .into_any_element()
}

/// The tasks of a plan, a row each.
pub(super) fn plan_rows(entries: &[PlanEntry]) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .py(crate::ui::sp(4.))
        .children(entries.iter().map(|e| {
            let (color, strike) = match e.status {
                PlanStatus::Completed => (theme::mix(0.4), true),
                PlanStatus::InProgress => (theme::mix(0.85), false),
                PlanStatus::Pending | PlanStatus::Unknown => (theme::mix(0.6), false),
            };
            let state: AnyElement = match e.status {
                PlanStatus::Completed => div()
                    .size(px(16.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(Hsla::from(theme::success()).opacity(0.2))
                    .child(icon("tick02", 10.).text_color(theme::success()))
                    .into_any_element(),
                PlanStatus::InProgress => icon("loading03", 16.)
                    .text_color(theme::link())
                    .into_any_element(),
                PlanStatus::Pending | PlanStatus::Unknown => div()
                    .size(px(16.))
                    .rounded_full()
                    .border_1()
                    .border_color(theme::mix(0.25))
                    .into_any_element(),
            };
            div()
                .flex()
                .items_start()
                .gap(crate::ui::sp(8.))
                .px(crate::ui::sp(8.))
                .py(crate::ui::sp(6.))
                .child(div().flex_none().pt(crate::ui::sp(1.)).child(state))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ty(Type::Body)
                        .line_height(px(18.))
                        .text_color(color)
                        .when(strike, |d| d.line_through())
                        .child(e.content.clone()),
                )
        }))
        .into_any_element()
}

/// A masked input with a Show/Hide toggle, for a secret the user types: the
/// secret card's fields and a question's password field.
pub(super) fn masked_field(
    id: impl Into<gpui::ElementId>,
    input: Option<Entity<TextInput>>,
    shown: bool,
    on_toggle: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .h(px(28.))
        .flex()
        .items_center()
        .gap(crate::ui::sp(6.))
        .px(crate::ui::sp(8.))
        .rounded(crate::ui::rad(8.))
        .border_1()
        .border_color(theme::border_strong())
        .bg(theme::fill_raised())
        .ty(Type::Body)
        .child(div().flex_1().min_w_0().children(input))
        .child(
            crate::ui::labelled(
                div().id(id),
                gpui::Role::Button,
                if shown { "Hide" } else { "Show" },
            )
            .group("secret-reveal")
            .flex_none()
            .cursor_pointer()
            .child(hover_icon(
                if shown { "view-off" } else { "view" },
                14.,
                theme::text_faint(),
                theme::text_muted(),
                "secret-reveal",
            ))
            .on_click(on_toggle),
        )
}

/// The order a card shows its options in: rejecting ones, then allowing
/// ones, with the one Enter picks last. The values index `options`.
fn option_order(options: &[PermissionOption]) -> Vec<usize> {
    let enter = options
        .iter()
        .position(|o| o.kind == "allow_once")
        .or_else(|| options.iter().position(|o| o.is_allow()));
    let mut order: Vec<usize> = (0..options.len())
        .filter(|&i| !options[i].is_allow())
        .collect();
    order.extend((0..options.len()).filter(|&i| options[i].is_allow() && Some(i) != enter));
    order.extend(enter);
    order
}

/// A switch of the secret card, with its name beside it.
fn save_switch(id: &'static str, label: SharedString, on: bool) -> gpui::Stateful<Div> {
    crate::ui::as_switch(div().id(id), label.clone(), on)
        .ml(crate::ui::sp(22.))
        .flex()
        .items_center()
        .gap(crate::ui::sp(8.))
        .cursor_pointer()
        .ty(Type::Label)
        .text_color(theme::text_muted())
        .child(crate::ui::switch(on))
        .child(label)
}

/// A line of text on the secret card that is not a secret itself.
fn labelled_field(label: SharedString, input: Entity<TextInput>) -> Div {
    div()
        .pl(crate::ui::sp(22.))
        .flex()
        .flex_col()
        .gap(crate::ui::sp(4.))
        .child(
            div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(label),
        )
        .child(
            div()
                .h(px(28.))
                .flex()
                .items_center()
                .px(crate::ui::sp(8.))
                .rounded(crate::ui::rad(8.))
                .border_1()
                .border_color(theme::border_strong())
                .bg(theme::fill_raised())
                .ty(Type::Body)
                .child(input),
        )
}

/// What a request is for.
#[derive(Debug, PartialEq)]
enum Wants {
    Run,
    Write(String),
    Edit(String),
    Delete(String),
    Read(String),
    Move,
    Fetch,
    Tool,
}

fn wants(tool: Option<&ToolCall>, cwd: &Path) -> Wants {
    let Some(t) = tool else {
        return Wants::Tool;
    };
    let file = || {
        let l = tool_label(t, cwd, false, true);
        l.file.then_some(l.target)
    };
    let creating = t.content.iter().any(|c| {
        matches!(c, ToolContent::Diff { old_text, .. } if old_text.as_deref().is_none_or(str::is_empty))
    });
    match (t.kind.as_str(), file()) {
        ("execute", _) => Wants::Run,
        ("edit", Some(file)) if creating => Wants::Write(file),
        ("edit", Some(file)) => Wants::Edit(file),
        ("delete", Some(file)) => Wants::Delete(file),
        ("read", Some(file)) => Wants::Read(file),
        ("move", _) => Wants::Move,
        ("fetch", _) => Wants::Fetch,
        _ => Wants::Tool,
    }
}

/// Who asks and what, in words: "Claude Code wants to run a command". The
/// command itself shows under it, once.
fn permission_title(agent: &str, tool: Option<&ToolCall>, cwd: &Path) -> String {
    match wants(tool, cwd) {
        Wants::Run => t!("agent-view-cards-permission-run", agent = agent),
        Wants::Write(file) => t!(
            "agent-view-cards-permission-write",
            agent = agent,
            file = file
        ),
        Wants::Edit(file) => t!(
            "agent-view-cards-permission-edit",
            agent = agent,
            file = file
        ),
        Wants::Delete(file) => t!(
            "agent-view-cards-permission-delete",
            agent = agent,
            file = file
        ),
        Wants::Read(file) => t!(
            "agent-view-cards-permission-read",
            agent = agent,
            file = file
        ),
        Wants::Move => t!("agent-view-cards-permission-move", agent = agent),
        Wants::Fetch => t!("agent-view-cards-permission-fetch", agent = agent),
        Wants::Tool => t!("agent-view-cards-permission-tool", agent = agent),
    }
    .to_string()
}

/// The same in a few words, for the jump button: "Run a command", "Edit
/// view.rs". The card has the file's whole path.
fn wants_short(wants: Wants) -> SharedString {
    let name = |file: String| {
        let name = Path::new(&file).file_name().map(|n| n.to_string_lossy());
        name.map_or(file.clone(), |n| n.into_owned())
    };
    match wants {
        Wants::Run => t!("agent-view-jump-ask-run"),
        Wants::Write(file) => t!("agent-view-jump-ask-write", file = name(file)),
        Wants::Edit(file) => t!("agent-view-jump-ask-edit", file = name(file)),
        Wants::Delete(file) => t!("agent-view-jump-ask-delete", file = name(file)),
        Wants::Read(file) => t!("agent-view-jump-ask-read", file = name(file)),
        Wants::Move => t!("agent-view-jump-ask-move"),
        Wants::Fetch => t!("agent-view-jump-ask-fetch"),
        Wants::Tool => t!("agent-view-jump-ask-tool"),
    }
}

/// What is asked for, to show in mono under the title: the command, the
/// address, or the tool's own words. None when the title names the file.
pub fn permission_asks(tool: Option<&ToolCall>, title: &str) -> Option<String> {
    let own = |title: &str| {
        let title = title.replace('`', "");
        (!title.trim().is_empty()).then_some(title)
    };
    let Some(t) = tool else {
        return own(title);
    };
    let input = |key: &str| Some(t.raw_input.as_ref()?.get(key)?.as_str()?.to_string());
    let named = !t.locations.is_empty();
    match t.kind.as_str() {
        "execute" => input("command").or_else(|| own(&t.title)),
        "fetch" => input("url").or_else(|| own(&t.title)),
        "edit" | "delete" | "read" if named => None,
        _ => own(&t.title),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(kind: &str) -> PermissionOption {
        PermissionOption {
            id: kind.to_string(),
            name: kind.to_string(),
            kind: kind.to_string(),
        }
    }

    fn tool(kind: &str, title: &str) -> ToolCall {
        serde_json::from_value(serde_json::json!({
            "id": "t", "title": title, "kind": kind, "status": "pending",
        }))
        .unwrap()
    }

    #[test]
    fn deny_comes_first_and_the_one_enter_picks_last() {
        let options = [
            option("allow_once"),
            option("allow_always"),
            option("reject_once"),
        ];
        assert_eq!(option_order(&options), [2, 1, 0]);
        // Without an option that allows once, the first that allows is last.
        let options = [option("reject_once"), option("allow_always")];
        assert_eq!(option_order(&options), [0, 1]);
        assert_eq!(option_order(&[option("reject_once")]), [0]);
    }

    #[test]
    fn the_title_names_who_asks_and_what_without_the_command() {
        let cwd = Path::new("/p");
        let mut run = tool("execute", "npm publish");
        run.raw_input = Some(serde_json::json!({"command": "npm publish"}));
        assert_eq!(
            permission_title("Claude Code", Some(&run), cwd),
            "Claude Code wants to run a command"
        );
        assert_eq!(
            permission_asks(Some(&run), "npm publish").as_deref(),
            Some("npm publish")
        );
        let mut edit = tool("edit", "Edit src/a.ts");
        edit.locations = vec!["/p/src/a.ts".into()];
        assert_eq!(
            permission_title("Codex", Some(&edit), cwd),
            "Codex wants to edit src/a.ts"
        );
        // The title names the file, so nothing repeats it.
        assert_eq!(permission_asks(Some(&edit), "Edit src/a.ts"), None);
    }

    #[test]
    fn a_tool_never_announced_shows_what_the_agent_called_it() {
        assert_eq!(
            permission_title("Claude Code", None, Path::new("/p")),
            "Claude Code wants to use a tool"
        );
        assert_eq!(
            permission_asks(None, "`mcp__db__drop`").as_deref(),
            Some("mcp__db__drop")
        );
    }
}
