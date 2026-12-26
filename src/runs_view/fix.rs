//! The fix button of a failed run: it names the agent it starts, with a menu
//! beside it to start another one.

use gpui::{Anchor, AppContext as _};

use super::*;

/// Where the button is: how it looks, and which way its menu opens.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FixPlace {
    /// The run page's header.
    Header,
    /// The graph's bottom bar.
    Footer,
}

impl RunsView {
    /// The agent the fix button, its key and `fix-run` start: the one picked
    /// last anywhere, unless it can't run here.
    pub fn fix_agent(&self) -> AgentKind {
        pick_agent(model::default_agent(), self.runnable.as_deref())
    }

    /// Looks up the agents that can run here, off the UI thread: it searches
    /// the disk for each one's program.
    pub(super) fn find_agents(&mut self, cx: &mut Context<Self>) {
        self.finding_agents = Some(cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(crate::guard::task(async { crate::agent::runnable() }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.runnable = Some(found);
                cx.notify();
            });
        }));
    }

    pub(super) fn render_fix(&self, run: u64, place: FixPlace, cx: &Context<Self>) -> AnyElement {
        let header = place == FixPlace::Header;
        let kind = if header {
            ui::ButtonKind::Primary
        } else {
            ui::ButtonKind::Outline
        };
        let agent = self.fix_agent();
        let open = self.fix_menu;
        let button = ui::button_with(
            "run-fix",
            Some("sparkles"),
            t!("runs-fix-with", agent = agent.label()),
            kind,
            true,
        )
        .when(header, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_w(px(16.))
                    .h(px(16.))
                    .rounded(crate::ui::rad(ui::RADIUS_SM))
                    .bg(gpui::hsla(0., 0., 0., 0.12))
                    .ty(Type::Caption)
                    .child("F"),
            )
        })
        // action: none, the window starts the fix as `fix-run` does.
        .on_click(cx.listener(move |this, _, _, cx| this.fix_with(run, agent, cx)));
        let more = ui::button_lead(
            "run-fix-more",
            Some(
                icon("arrow-down01", 14.)
                    .text_color(if header {
                        theme::background()
                    } else {
                        theme::text_muted()
                    })
                    .into_any_element(),
            ),
            "",
            kind,
            true,
        )
        .gap_0()
        .px(crate::ui::sp(6.))
        .aria_label(t!("runs-fix-other-agent"))
        .aria_expanded(open)
        // While the menu is open, a press here is outside it and closes it; a
        // click as well would open it again.
        .when(!open, |d| {
            // action: none, opens this view's agent menu.
            d.tooltip(ui::tip_text(t!("runs-fix-other-agent")))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.fix_menu = true;
                    // An agent installed since the last look shows up.
                    this.find_agents(cx);
                    cx.notify();
                }))
        });
        div()
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(crate::ui::sp(2.))
            .font_sans()
            .child(button)
            .child(more)
            .when(open, |d| {
                let (corner, anchor, from) = if header {
                    (div().top_full(), Anchor::TopRight, ui::motion::From::Above)
                } else {
                    (div().top_0(), Anchor::BottomRight, ui::motion::From::Below)
                };
                d.child(
                    corner.absolute().right_0().child(gpui::deferred(
                        gpui::anchored()
                            .anchor(anchor)
                            .snap_to_window_with_margin(px(8.))
                            .child(ui::motion::enter(
                                div()
                                    .py(crate::ui::sp(4.))
                                    .child(self.render_fix_menu(run, cx)),
                                "run-fix-menu-in",
                                from,
                                4.,
                                ui::motion::FAST,
                            )),
                    )),
                )
            })
            .into_any_element()
    }

    fn render_fix_menu(&self, run: u64, cx: &Context<Self>) -> impl IntoElement {
        let agents = menu_agents(
            self.runnable.as_deref().unwrap_or_default(),
            &self.used_agents,
            self.fix_agent(),
        );
        ui::menu_panel("run-fix-menu", 220.)
            .aria_label(t!("runs-fix-menu"))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.fix_menu = false;
                cx.notify();
            }))
            .child(ui::menu_heading(&t!("runs-fix-menu")))
            .children(agents.into_iter().enumerate().map(|(i, agent)| {
                ui::menu_item_lead(
                    ("run-fix-agent", i),
                    agent.icon(14.),
                    agent.label(),
                    false,
                    true,
                )
                // action: none, the window starts the fix, on the agent of this row.
                .on_click(cx.listener(move |this, _, _, cx| {
                    // The next fix, and new environments, start on it too.
                    model::set_default_agent(agent);
                    this.fix_with(run, agent, cx);
                }))
            }))
    }

    fn fix_with(&mut self, run: u64, agent: AgentKind, cx: &mut Context<Self>) {
        self.fix_menu = false;
        if let Some(root) = self.root.clone() {
            cx.emit(RunsEvent::Fix { root, run, agent });
        }
        cx.notify();
    }
}

/// `usual` when it can run here or that is not known yet, else the first agent
/// that can.
fn pick_agent(usual: AgentKind, runnable: Option<&[AgentKind]>) -> AgentKind {
    match runnable {
        Some(can) if !can.contains(&usual) => can.first().copied().unwrap_or(usual),
        _ => usual,
    }
}

/// The agents in the menu, in their usual order. With npm every agent of the
/// registry can run, dozens of them, so only those in `used` and `current` show.
fn menu_agents(runnable: &[AgentKind], used: &[AgentKind], current: AgentKind) -> Vec<AgentKind> {
    let mut agents: Vec<AgentKind> = runnable
        .iter()
        .copied()
        .filter(|a| a.registry_id().is_none() || used.contains(a) || *a == current)
        .collect();
    if !agents.contains(&current) {
        agents.insert(0, current);
    }
    agents
}

#[cfg(test)]
mod tests {
    use super::*;
    use AgentKind::*;

    fn registry(id: &str) -> AgentKind {
        Registry(crate::agent::RegistryId::new(id))
    }

    #[test]
    fn the_usual_agent_fixes_unless_it_cannot_run_here() {
        assert_eq!(pick_agent(Droid, None), Droid);
        assert_eq!(pick_agent(Droid, Some(&[Claude, Droid])), Droid);
        assert_eq!(pick_agent(Droid, Some(&[Claude, Codex])), Claude);
        assert_eq!(pick_agent(Droid, Some(&[])), Droid);
    }

    #[test]
    fn the_menu_has_the_built_ins_and_the_used_registry_agents() {
        let (cline, goose) = (registry("cline"), registry("goose"));
        let can = [Claude, Codex, cline, goose];
        assert_eq!(menu_agents(&can, &[], Claude), [Claude, Codex]);
        assert_eq!(menu_agents(&can, &[goose], Claude), [Claude, Codex, goose]);
        assert_eq!(menu_agents(&can, &[], cline), [Claude, Codex, cline]);
        // Before the look-up ends there is still something to pick.
        assert_eq!(menu_agents(&[], &[], Droid), [Droid]);
    }
}
