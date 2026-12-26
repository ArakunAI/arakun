//! Who wrote each line, beside the lines of a file or diff tab.

use super::*;
use std::path::PathBuf;
use std::rc::Rc;

use crate::actions::Refusal;
use crate::t;
use crate::vcs::authorship::{Line, Writer};

/// The bar's width.
const BAR: f32 = 3.;

/// The file a tab's lines come from, as git names it from the environment's
/// folder. A diff of a file git does not follow has no writers yet.
pub(super) fn blamed(tab: &Tab) -> Option<(PathBuf, String)> {
    let env = tab.env.clone()?;
    let path = match &tab.kind {
        TabKind::File { path } => path.strip_prefix(&env).ok()?.to_str()?.replace('\\', "/"),
        TabKind::Diff {
            path,
            untracked: false,
        } => path.clone(),
        _ => return None,
    };
    Some((env, path))
}

/// A person's name out of `Name <email>`.
fn person_name(who: &str) -> &str {
    who.split(" <").next().unwrap_or(who).trim()
}

/// The agent's name as the window shows it; a tool Arakun does not know
/// keeps the name its note gave it.
fn agent_name(tool: &str) -> SharedString {
    match crate::agent::AgentKind::parse(tool) {
        Some(kind) => kind.label().into(),
        None => SharedString::from(tool.to_string()),
    }
}

fn writer_name(writer: &Writer) -> SharedString {
    match writer {
        Writer::Agent(agent) => agent_name(&agent.tool),
        Writer::Person(who) => SharedString::from(person_name(who).to_string()),
        Writer::NotRecorded => t!("authorship-not-recorded"),
        Writer::NotCommitted => t!("authorship-not-committed"),
    }
}

/// Each writer's part of the lines in percent, the largest first.
pub(super) fn shares(lines: &[Line]) -> Vec<(SharedString, u32)> {
    let mut counts: Vec<(SharedString, usize)> = Vec::new();
    for line in lines {
        let name = writer_name(&line.writer);
        match counts.iter_mut().find(|(n, _)| *n == name) {
            Some((_, count)) => *count += 1,
            None => counts.push((name, 1)),
        }
    }
    // A stable sort: writers with as many lines stay in the file's order.
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    let all = lines.len().max(1);
    counts
        .into_iter()
        .map(|(name, count)| (name, (count * 100 + all / 2) as u32 / all as u32))
        .collect()
}

/// The header's line: every writer with their part.
pub(super) fn summary(lines: &[Line]) -> SharedString {
    let parts: Vec<String> = shares(lines)
        .into_iter()
        .map(|(who, percent)| {
            t!("authorship-share", who = who.as_ref(), percent = percent).to_string()
        })
        .collect();
    parts.join(" · ").into()
}

/// What hovering a line's bar says, or nothing for a line without a writer.
fn tip(line: &Line) -> Option<SharedString> {
    let commit = line.commit.as_deref().map_or("", |c| &c[..c.len().min(8)]);
    let committed = if line.commit.is_some() { "yes" } else { "no" };
    match &line.writer {
        Writer::Agent(agent) => {
            let name = agent_name(&agent.tool);
            Some(t!(
                "authorship-tip-agent",
                agent = name.as_ref(),
                model = if agent.model.is_empty() {
                    "none"
                } else {
                    agent.model.as_str()
                },
                committed = committed,
                commit = commit
            ))
        }
        Writer::Person(who) => Some(t!(
            "authorship-tip-person",
            name = person_name(who),
            committed = committed,
            commit = commit
        )),
        Writer::NotRecorded | Writer::NotCommitted => None,
    }
}

/// The bar beside row `ix`: the agent's color, a quiet one for a person and
/// none where no writer is recorded. A click opens the agent's session when
/// the environment still has it.
pub(super) fn bar(
    line: Option<&Line>,
    ix: usize,
    env: Option<PathBuf>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let color = line.and_then(|l| match l.writer {
        Writer::Agent(_) => Some(theme::accent()),
        Writer::Person(_) => Some(theme::text_subtle()),
        Writer::NotRecorded | Writer::NotCommitted => None,
    });
    let session = line.and_then(|l| match &l.writer {
        Writer::Agent(agent) => Some(SharedString::from(agent.id.clone())),
        _ => None,
    });
    let cell = div()
        .id(("doc-author", ix))
        .flex()
        .flex_none()
        .w(crate::ui::sp(12.))
        .h_full()
        .when_some(color, |d, color| {
            d.child(div().w(px(BAR)).h_full().bg(color))
        })
        .when_some(line.and_then(tip), |d, tip| d.tooltip(ui::tip_text(tip)));
    match session.zip(env) {
        Some((id, env)) => cell
            .cursor_pointer()
            .map(|d| ui::labelled(d, gpui::Role::Button, t!("authorship-open-session")))
            .on_click(cx.listener(move |this, _, window, cx| {
                let act = Act::OpenSession {
                    env: env.clone(),
                    id: id.clone(),
                };
                // The session may be gone: then the bar only says who wrote it.
                let _ = this.run_action(act, Caller::Person, None, window, cx);
            }))
            .into_any_element(),
        None => cell.into_any_element(),
    }
}

impl Shell {
    /// Shows or hides who wrote each line of the file or diff tab `id`.
    pub(super) fn toggle_authorship(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.strip.tabs.iter_mut().find(|t| t.id == id) else {
            return;
        };
        if tab.authorship.take().is_none() && blamed(tab).is_some() {
            // Empty until git answers.
            tab.authorship = Some(Rc::default());
            self.load_authorship(id, cx);
        }
        cx.notify();
    }

    /// The same for the tab in front, for the action.
    pub(super) fn toggle_authorship_in_front(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Result<(), Refusal> {
        let tab = self.strip.tabs.get(self.strip.active_tab);
        match tab.filter(|t| blamed(t).is_some()) {
            Some(tab) => {
                self.toggle_authorship(tab.id, cx);
                Ok(())
            }
            None => Err(Refusal::NotFound(
                // l10n: CLI reply to `arakun action`, printed in a terminal.
                "the tab in front shows no file or diff git follows".into(),
            )),
        }
    }

    /// Asks git who wrote the lines of tab `id`, when the tab shows that.
    pub(super) fn load_authorship(&mut self, id: u64, cx: &mut Context<Self>) {
        let shown = |t: &&Tab| t.id == id && t.authorship.is_some();
        let Some((env, path)) = self.strip.tabs.iter().find(shown).and_then(blamed) else {
            return;
        };
        let at = self.git_at(&env);
        cx.spawn(async move |this, cx| {
            let lines = cx
                .background_spawn(crate::guard::task(async move {
                    at.blame(&path).unwrap_or_default()
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                let tab = this.strip.tabs.iter_mut().find(|t| t.id == id);
                // Hidden again while git ran: stay hidden.
                if let Some(tab) = tab.filter(|t| t.authorship.is_some()) {
                    tab.authorship = Some(Rc::new(lines));
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vcs::note::AgentId;

    fn line(n: u32, writer: Writer) -> Line {
        Line {
            n,
            commit: Some("0123456789abcdef".into()),
            writer,
            text: String::new(),
        }
    }

    fn claude() -> Writer {
        Writer::Agent(AgentId {
            tool: "claude".into(),
            id: "s1".into(),
            model: "opus".into(),
        })
    }

    #[test]
    fn the_summary_names_every_writer_with_their_part() {
        let me = || Writer::Person("Ada Lovelace <ada@example.com>".into());
        let lines = [
            line(1, claude()),
            line(2, claude()),
            line(3, me()),
            line(4, Writer::NotRecorded),
        ];
        let shares = shares(&lines);
        assert_eq!(shares[0].1, 50);
        assert_eq!(
            shares[1..]
                .iter()
                .map(|(who, percent)| (who.to_string(), *percent))
                .collect::<Vec<_>>(),
            [
                ("Ada Lovelace".to_string(), 25),
                ("Not recorded".to_string(), 25)
            ]
        );
        assert!(summary(&lines).contains("Ada Lovelace 25%"));
        assert!(summary(&[]).is_empty());
    }

    #[test]
    fn only_a_line_with_a_writer_has_something_to_say() {
        let said = tip(&line(1, claude())).unwrap();
        assert!(said.contains("opus") && said.contains("01234567"), "{said}");
        let mut fresh = line(2, claude());
        fresh.commit = None;
        assert!(!tip(&fresh).unwrap().contains("commit 0"));
        assert!(tip(&line(3, Writer::NotRecorded)).is_none());
        assert!(tip(&line(4, Writer::NotCommitted)).is_none());
    }

    #[test]
    fn a_file_and_a_followed_diff_can_show_their_writers() {
        let env = PathBuf::from("/work/app");
        let file = Tab::of(
            &env,
            "a",
            TabKind::File {
                path: env.join("src/a.rs"),
            },
        );
        assert_eq!(blamed(&file), Some((env.clone(), "src/a.rs".into())));
        let diff = |untracked| {
            let kind = TabKind::Diff {
                path: "src/a.rs".into(),
                untracked,
            };
            blamed(&Tab::of(&env, "a", kind))
        };
        assert!(diff(false).is_some());
        assert!(diff(true).is_none());
        let outside = Tab::of(
            &env,
            "b",
            TabKind::File {
                path: "/etc/hosts".into(),
            },
        );
        assert!(blamed(&outside).is_none());
    }
}
