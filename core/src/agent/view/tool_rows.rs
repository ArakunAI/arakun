//! Tool calls in the transcript: their labels, rows and the output they show when opened.

use super::arakun_cmd;
use super::*;
use crate::ui::Type;
use std::borrow::Cow;

#[derive(Default)]
pub(super) struct ToolLabel {
    pub(super) action: SharedString,
    pub(super) target: String,
    pub(super) file: bool,
    /// An `arakun` command, shown with this icon in front of what it does.
    pub(super) arakun: Option<&'static str>,
    /// The target is words, set in the text font rather than mono.
    pub(super) prose: bool,
}

/// A tool call read as action and target: `Read src/main.rs`, `Ran cargo test`.
pub(super) fn tool_label(t: &ToolCall, cwd: &Path, running: bool, asking: bool) -> ToolLabel {
    let path = t.locations.first().cloned().or_else(|| {
        t.content.iter().find_map(|c| match c {
            ToolContent::Diff { path, .. } => Some(path.clone()),
            _ => None,
        })
    });
    let mut title = t.title.trim().replace('`', "");
    // Droid appends the risk level it assessed: "`rm x` (medium)".
    for risk in [" (low)", " (medium)", " (high)"] {
        if let Some(stripped) = title.strip_suffix(risk) {
            title = stripped.to_string();
        }
    }
    let strip = |title: &str, words: &[&str]| -> String {
        for w in words {
            if let Some(rest) = title.strip_prefix(w)
                && rest.starts_with(' ')
            {
                return rest.trim().to_string();
            }
        }
        title.to_string()
    };
    let file_target = |fallback: String| match &path {
        Some(p) => (rel_path(p, cwd), true),
        None => (fallback, false),
    };
    let input = |key: &str| {
        t.raw_input
            .as_ref()
            .and_then(|i| i.get(key))
            .and_then(|v| v.as_str())
            .map(str::to_string)
    };
    if t.is_subagent() && t.tool_name.is_some() {
        return ToolLabel {
            action: if running {
                t!("agent-view-tool-rows-running-agent")
            } else {
                t!("agent-view-tool-rows-agent")
            },
            target: title,
            file: false,
            ..Default::default()
        };
    }
    match t.kind.as_str() {
        "read" => {
            let (target, file) = file_target(strip(&title, &["Read", "read"]));
            ToolLabel {
                action: t!("agent-view-tool-rows-read"),
                target,
                file,
                ..Default::default()
            }
        }
        "edit" => {
            let creating = t.content.iter().any(|c| {
                matches!(c, ToolContent::Diff { old_text, .. } if old_text.as_deref().is_none_or(str::is_empty))
            }) || title.to_lowercase().starts_with("write");
            let (target, file) = file_target(strip(&title, &["Edit", "Write", "edit", "write"]));
            ToolLabel {
                action: if creating {
                    t!("agent-view-tool-rows-write")
                } else {
                    t!("agent-view-tool-rows-edit")
                },
                target,
                file,
                ..Default::default()
            }
        }
        "delete" => {
            let (target, file) = file_target(strip(&title, &["Delete", "delete"]));
            ToolLabel {
                action: t!("agent-view-tool-rows-delete"),
                target,
                file,
                ..Default::default()
            }
        }
        "move" => ToolLabel {
            action: t!("agent-view-tool-rows-move"),
            target: strip(&title, &["Move", "move"]),
            file: false,
            ..Default::default()
        },
        "search" => ToolLabel {
            action: t!("agent-view-tool-rows-search"),
            target: strip(
                &title,
                &["Search", "search", "Grep", "grep", "Find", "find"],
            ),
            file: false,
            ..Default::default()
        },
        "execute" => {
            let ran = if asking {
                t!("agent-view-tool-rows-run")
            } else if running {
                t!("agent-view-tool-rows-running")
            } else {
                t!("agent-view-tool-rows-ran")
            };
            let command = input("command").unwrap_or_else(|| strip(&title, &["Run", "Bash"]));
            // A permission question names the command as typed: the user
            // decides on what will run, not on our reading of it.
            match (!asking).then(|| arakun_cmd::parse(&command)).flatten() {
                // `arakun shrink` only trims the output: the row is the command it ran.
                Some(call) if call.shell => ToolLabel {
                    action: ran,
                    target: call.target,
                    ..Default::default()
                },
                Some(call) => ToolLabel {
                    action: call.action,
                    target: call.target,
                    arakun: Some(call.icon),
                    prose: !call.mono,
                    ..Default::default()
                },
                None => ToolLabel {
                    action: ran,
                    target: command,
                    ..Default::default()
                },
            }
        }
        "fetch" => ToolLabel {
            action: t!("agent-view-tool-rows-fetch"),
            target: input("url").unwrap_or(title),
            file: false,
            ..Default::default()
        },
        "think" => ToolLabel {
            action: t!("agent-view-tool-rows-think"),
            target: title,
            file: false,
            ..Default::default()
        },
        "switch_mode" => ToolLabel {
            action: t!("agent-view-tool-rows-mode"),
            target: title,
            file: false,
            ..Default::default()
        },
        _ => ToolLabel {
            action: SharedString::default(),
            target: if title.is_empty() {
                t!("agent-view-tool-rows-tool").to_string()
            } else {
                title
            },
            file: false,
            ..Default::default()
        },
    }
}

/// How long a command may run: a plain `sleep` waits exactly that long,
/// and Claude's Bash takes a `timeout` in milliseconds.
pub(super) fn wait_limit(t: &ToolCall) -> Option<Wait> {
    if t.kind != "execute" {
        return None;
    }
    let input = t.raw_input.as_ref()?;
    if let Some(secs) = input
        .get("command")
        .and_then(|c| c.as_str())
        .and_then(sleep_secs)
        .and_then(|secs| Duration::try_from_secs_f64(secs).ok())
    {
        return Some(Wait::Sleep(secs));
    }
    let ms = input.get("timeout").and_then(|v| v.as_u64())?;
    (ms > 0).then(|| Wait::Timeout(Duration::from_millis(ms)))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Wait {
    /// The command only waits: it ends when the time is up.
    Sleep(Duration),
    /// The command is stopped if it runs this long.
    Timeout(Duration),
}

/// The seconds `sleep 30`, `sleep 1.5` or `sleep 2m` waits; None for anything
/// that does more than sleep.
fn sleep_secs(cmd: &str) -> Option<f64> {
    let mut words = cmd.split_whitespace();
    if words.next()? != "sleep" {
        return None;
    }
    let mut total = 0.;
    let mut any = false;
    for w in words {
        let (num, unit) = match w.char_indices().last()? {
            (i, c @ ('s' | 'm' | 'h' | 'd')) => (&w[..i], c),
            _ => (w, 's'),
        };
        let n: f64 = num
            .parse()
            .ok()
            .filter(|n: &f64| n.is_finite() && *n >= 0.)?;
        total += n * match unit {
            'm' => 60.,
            'h' => 3600.,
            'd' => 86400.,
            _ => 1.,
        };
        any = true;
    }
    (any && total > 0.).then_some(total)
}

/// The timer at the end of a running call: the time so far, the time left of
/// a sleep, or the time against the command's timeout with a bar that fills.
fn run_timer(ix: usize, elapsed: Duration, wait: Option<Wait>) -> AnyElement {
    let ms = elapsed.as_millis() as u64;
    let (text, fraction) = match wait {
        Some(Wait::Sleep(total)) => {
            let left = total.saturating_sub(elapsed);
            let text = if left.is_zero() {
                t!("agent-view-tool-rows-done-waiting").to_string()
            } else {
                t!(
                    "agent-view-tool-rows-time-left",
                    time = fmt_elapsed(left.as_millis() as u64)
                )
                .to_string()
            };
            (text, Some(elapsed.as_secs_f32() / total.as_secs_f32()))
        }
        Some(Wait::Timeout(limit)) => (
            format!(
                "{} of {}",
                fmt_elapsed(ms),
                fmt_elapsed(limit.as_millis() as u64)
            ),
            Some(elapsed.as_secs_f32() / limit.as_secs_f32()),
        ),
        None => (fmt_elapsed(ms), None),
    };
    // Close to the timeout reads as a warning: the command may be cut off.
    let late = matches!(wait, Some(Wait::Timeout(_))) && fraction.is_some_and(|f| f >= 0.8);
    let fill = if late { amber() } else { theme::working() };
    div()
        .id(("tool-timer", ix))
        .flex()
        .flex_none()
        .items_center()
        .gap(crate::ui::sp(6.))
        .ty(Type::Caption)
        .text_color(if late { amber() } else { theme::text_faint() })
        .when_some(fraction, |d, f| {
            d.child(
                div()
                    .w(px(36.))
                    .h(px(3.))
                    .rounded(crate::ui::rad(2.))
                    .bg(theme::fill_hover())
                    .child(
                        div()
                            .h_full()
                            .rounded(crate::ui::rad(2.))
                            .bg(fill)
                            .w(px(36. * f.clamp(0., 1.))),
                    ),
            )
        })
        .child(text)
        .into_any_element()
}

impl ThreadView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn activity_row(
        &mut self,
        ix: usize,
        entry: &Entry,
        cwd: &Path,
        live: bool,
        permission: Option<&PermissionRequest>,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let open = self.open.contains(&ix);
        let row = match entry {
            Entry::Thought { text } | Entry::Agent { text } => {
                let thought = matches!(entry, Entry::Thought { .. });
                let summary = markdown::summary(text);
                let unnamed = summary.is_empty();
                let summary = if unnamed {
                    t!("agent-view-thinking-row").to_string()
                } else {
                    summary
                };
                let row_name = summary.clone();
                let color = if thought {
                    theme::text_subtle()
                } else {
                    theme::text_muted()
                };
                let streaming = thought && live && ix + 1 == self.thread.read(cx).entries().len();
                let group: SharedString = format!("row-{ix}").into();
                let label = div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .ty(Type::Body)
                    .text_color(color)
                    .group_hover(group.clone(), |s| s.text_color(theme::text()))
                    .child(if open && thought || streaming && unnamed {
                        t!("agent-view-thinking").to_string()
                    } else {
                        summary
                    });
                let mut row = div().flex().flex_col().min_w_0().child(
                    div()
                        .id(("row", ix))
                        .group(group)
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(6.))
                        .py(crate::ui::sp(4.))
                        .cursor_pointer()
                        .child(if streaming {
                            pulse(self.active, label)
                        } else {
                            label.into_any_element()
                        })
                        .role(gpui::Role::Button)
                        .aria_label(row_name)
                        .aria_expanded(open)
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(ix, cx))),
                );
                if open || self.shutting(Fold::Row, ix, cx) {
                    let st = if thought {
                        MdStyle::muted()
                    } else {
                        MdStyle::reply()
                    };
                    let body = div()
                        .min_w_0()
                        .pb(crate::ui::sp(8.))
                        .child(self.surface(ix, text, st, cx))
                        .into_any_element();
                    row = row.child(self.unfold(Fold::Row, ix, body, cx));
                }
                row.into_any_element()
            }
            Entry::Tool(tool) => {
                let asking = permission.filter(|p| p.tool_call_id == tool.id);
                let mut col = div().flex().flex_col().min_w_0().child(self.tool_row(
                    ix,
                    tool,
                    cwd,
                    live,
                    asking.is_some(),
                    cx,
                ));
                // A secret file's call keeps its pictures hidden with its output.
                let hidden = tool.secret.is_some() && !self.revealed.contains(&tool.id);
                if asking.is_none() && !hidden {
                    col = col.children(self.tool_images(ix, tool, cx));
                }
                if let Some(p) = asking {
                    col = col.child(
                        self.waiting_card(self.permission_card(p, Some(tool), cwd, window, cx), cx),
                    );
                } else if open || self.shutting(Fold::Row, ix, cx) {
                    let details = match &tool.secret {
                        Some(file) if !self.revealed.contains(&tool.id) => {
                            self.secret_output(ix, tool.id.clone(), file, cx)
                        }
                        _ => tool_details(tool, cwd, &Self::reveal_handle(cx)),
                    };
                    col = col.child(self.unfold(Fold::Row, ix, details, cx));
                }
                col.into_any_element()
            }
            Entry::Plan { entries } => div()
                .py(crate::ui::sp(4.))
                .child(plan_card(entries))
                .into_any_element(),
            Entry::Notice {
                text,
                error,
                places,
                ..
            } => div()
                .py(crate::ui::sp(4.))
                .ty(Type::Body)
                .text_color(if *error {
                    red().opacity(0.85)
                } else {
                    theme::text_subtle()
                })
                .child(text.clone())
                .children(self.notice_places(ix, places, cx))
                .into_any_element(),
            Entry::Compacted {
                removed,
                before,
                after,
            } => compaction_divider(*removed, *before, *after),
            Entry::User { .. } | Entry::AutoTurn { .. } | Entry::Unknown(_) => {
                div().into_any_element()
            }
        };
        self.arrive(ix, row, cx)
    }

    /// The pictures a tool returned, such as a screenshot, as thumbnails
    /// under its row; a click opens one in the image viewer or beside. A server's session shows
    /// the copies that came, by the path the server named.
    fn tool_images(&self, ix: usize, tool: &ToolCall, cx: &Context<Self>) -> Option<AnyElement> {
        if tool.images.is_empty() {
            return None;
        }
        let thread = self.thread.read(cx);
        let files: Vec<PathBuf> = if thread.is_remote() {
            let fetched = thread.fetched_images();
            tool.images
                .iter()
                .filter_map(|p| fetched.get(p.to_string_lossy().as_ref()).cloned())
                .collect()
        } else {
            tool.images.clone()
        };
        if files.is_empty() {
            return None;
        }
        let count = files.len();
        let thumbs = files.into_iter().enumerate().map(|(n, path)| {
            let (max_w, max_h) = (240., 140.);
            let name = if count == 1 {
                t!("agent-view-tool-rows-open-image").to_string()
            } else {
                t!(
                    "agent-view-tool-rows-open-image-of",
                    index = n + 1,
                    count = count
                )
                .to_string()
            };
            let open = path.clone();
            crate::ui::labelled(
                div().id(("tool-image", ix * 64 + n)),
                gpui::Role::Button,
                name,
            )
            .map(|d| match thumb_size(&path, max_w, max_h) {
                Some((w, h)) => d.w(px(w)).h(px(h)),
                // Unknown size: a box the image fits inside.
                None => d.h(px(max_h)).max_w(px(max_w)).min_w(px(48.)),
            })
            .flex_none()
            .rounded(crate::ui::rad(8.))
            .overflow_hidden()
            .border_1()
            .border_color(theme::border())
            .bg(theme::fill_hover())
            .cursor_pointer()
            .hover(|s| s.border_color(theme::border_strong()))
            .child(
                gpui::img(path)
                    .object_fit(gpui::ObjectFit::Contain)
                    .size_full()
                    .with_fallback(|| {
                        div()
                            .p(crate::ui::sp(8.))
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(t!("agent-view-image-not-found"))
                            .into_any_element()
                    }),
            )
            .on_click(cx.listener(move |this, ev: &gpui::ClickEvent, window, cx| {
                cx.stop_propagation();
                let image = crate::image_viewer::ViewerImage::file(open.clone());
                this.click_image(image, &ev.modifiers(), window, cx);
            }))
        });
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(crate::ui::sp(6.))
                .pl(crate::ui::sp(16.))
                .pb(crate::ui::sp(6.))
                .children(thumbs)
                .into_any_element(),
        )
    }

    /// Stands for the output of a call that read a secret file, until the
    /// user shows it.
    fn secret_output(&self, ix: usize, id: String, file: &str, cx: &Context<Self>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .pt(crate::ui::sp(2.))
            .pb(crate::ui::sp(6.))
            .min_w_0()
            .child(icon("view-off", 14.).text_color(theme::text_subtle()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .ty(Type::Caption)
                    .text_color(theme::text_muted())
                    .child(t!("agent-view-tool-rows-secret-hidden", file = file)),
            )
            .child(
                div()
                    .id(("secret-show", ix))
                    .map(|d| {
                        crate::ui::labelled(
                            d,
                            gpui::Role::Button,
                            t!("agent-view-tool-rows-show-secret"),
                        )
                    })
                    .flex_none()
                    .h(px(24.))
                    .px(crate::ui::sp(8.))
                    .flex()
                    .items_center()
                    .rounded(crate::ui::rad(8.))
                    .ty(Type::Label)
                    .bg(theme::fill_selected())
                    .text_color(theme::text_muted())
                    .hover(|s| s.bg(theme::mix(0.18)))
                    .cursor_pointer()
                    .child(t!("agent-view-tool-rows-show"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.revealed.insert(id.clone());
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    pub(super) fn tool_row(
        &self,
        ix: usize,
        tool: &ToolCall,
        cwd: &Path,
        live: bool,
        asking: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        // A subagent runs on in the background after the turn that started it.
        let subagent = tool
            .subagent_id()
            .and_then(|id| self.thread.read(cx).subagent(id))
            .map(|s| (s.id.clone(), s.state));
        let background = subagent.as_ref().is_some_and(|(_, s)| s.is_running());
        let live = live || background;
        let running = live && matches!(tool.status, ToolStatus::Pending | ToolStatus::InProgress);
        // A subagent keeps its own clock; it outlives the turn's.
        let timer = if !running || asking {
            None
        } else if background {
            tool.subagent_id()
                .and_then(|id| self.thread.read(cx).subagent(id))
                .map(|s| Duration::from_secs(s.elapsed_secs()))
        } else {
            self.thread.read(cx).tool_elapsed(&tool.id)
        }
        .filter(|d| d.as_secs() >= 1)
        .map(|d| run_timer(ix, d, wait_limit(tool)));
        let failed = tool.status == ToolStatus::Failed;
        let label = tool_label(tool, cwd, running, asking);
        let has_output = tool.content.iter().any(|c| match c {
            ToolContent::Text { text } => !text.trim().is_empty(),
            ToolContent::Diff { .. } => true,
            ToolContent::Terminal { .. } => false,
        }) || tool
            .raw_output
            .as_ref()
            .is_some_and(|o| !o.trim().is_empty())
            || !tool.terminal_output.trim().is_empty();
        let compact = matches!(tool.kind.as_str(), "read" | "search") && !failed;
        let expandable = !asking && !compact && (has_output || tool.kind == "execute");
        let open = self.open.contains(&ix);
        let target_color = if failed { red() } else { theme::mix(0.85) };
        let group: SharedString = format!("tool-{ix}").into();
        // The file a read or edit touched, to open from its name.
        let file = label
            .file
            .then(|| {
                tool.locations.first().or_else(|| {
                    tool.content.iter().find_map(|c| match c {
                        ToolContent::Diff { path, .. } => Some(path),
                        _ => None,
                    })
                })
            })
            .flatten()
            .map(|p| {
                if p.is_relative() {
                    cwd.join(p)
                } else {
                    p.clone()
                }
            });
        // A server's session names files on the server: the app shows its
        // artifacts from a copy, so there is nothing here to look for.
        let remote = self.thread.read(cx).is_remote();
        let named = file.clone().filter(|_| remote);
        let file = file.filter(|p| p.is_file());
        // A page the agent wrote for the Artifacts tab opens there too, once
        // the write is done: before, the page may be half written.
        let artifact = file.clone().or(named).filter(|f| {
            tool.kind == "edit"
                && tool.status == ToolStatus::Completed
                && crate::artifact::is_page(cwd, f)
        });

        let status_icon = if failed {
            Some(icon("cancel01", 14.).text_color(red()).into_any_element())
        } else if matches!(tool.status, ToolStatus::Pending | ToolStatus::InProgress)
            && (live || asking)
        {
            Some(if asking {
                icon("circle-dashed", 14.)
                    .text_color(theme::text_faint())
                    .into_any_element()
            } else {
                spinner(self.active, 14., theme::mix(0.4))
            })
        } else {
            None
        };

        let spoken = tool_spoken(&label, failed, tool.added, tool.removed);
        div()
            .id(("tool", ix))
            .map(|d| {
                if expandable {
                    crate::ui::labelled(d, gpui::Role::Button, spoken).aria_expanded(open)
                } else {
                    crate::ui::article(d, t!("agent-view-tool-rows-tool-call"), spoken)
                }
            })
            .group(group.clone())
            .when(self.going_to == Some(ix), |d| {
                let spot = self.spot.clone();
                d.relative().child(
                    gpui::canvas(move |at, _, _| spot.set(Some(at)), |_, _, _, _| {})
                        .absolute()
                        .size_full(),
                )
            })
            .flex()
            .items_center()
            .gap(crate::ui::sp(6.))
            .py(crate::ui::sp(4.))
            .min_w_0()
            .when(expandable, |d| d.cursor_pointer())
            .when_some(status_icon, |d, i| d.child(i))
            .when_some(label.arakun, |d, name| {
                d.child(icon(name, 14.).text_color(if failed {
                    red()
                } else {
                    theme::text_subtle()
                }))
            })
            .when(!label.action.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .ty(Type::Body)
                        .text_color(if failed { red() } else { theme::text_subtle() })
                        .child(label.action),
                )
            })
            .child(
                div()
                    .id(("tool-file", ix))
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(4.))
                    .min_w_0()
                    .px(crate::ui::sp(4.))
                    .rounded(crate::ui::rad(4.))
                    .when(label.file || label.arakun.is_some(), |d| {
                        d.bg(theme::fill_hover())
                    })
                    .when(label.target.is_empty(), |d| d.hidden())
                    .when_some(file, |d, file| {
                        d.cursor_pointer()
                            .hover(|s| {
                                s.bg(theme::fill_selected())
                                    .text_color(markdown::link_color())
                            })
                            .role(gpui::Role::Button)
                            .aria_label(t!(
                                "agent-view-open-file-named",
                                file = file.display().to_string()
                            ))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.stop_propagation();
                                cx.emit(ThreadViewEvent::OpenFile(file.clone(), None));
                            }))
                    })
                    .font_family(if label.prose {
                        theme::FONT_SANS
                    } else {
                        theme::FONT_MONO
                    })
                    .ty(Type::Body)
                    .text_color(target_color)
                    .when(label.file, |d| {
                        d.child(icon("file01", 12.).text_color(theme::text_subtle()))
                    })
                    .child(Self::reveal_handle(cx).text(
                        div().id("tool-target").min_w_0().truncate(),
                        &label.target.replace('\n', " "),
                    )),
            )
            .when(tool.added > 0 || tool.removed > 0, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_none()
                        .gap(crate::ui::sp(4.))
                        .ty(Type::Caption)
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(tool.added > 0, |d| {
                            d.child(
                                div()
                                    .text_color(theme::diff_add())
                                    .child(format!("+{}", tool.added)),
                            )
                        })
                        .when(tool.removed > 0, |d| {
                            d.child(
                                div()
                                    .text_color(theme::diff_del())
                                    .child(format!("-{}", tool.removed)),
                            )
                        }),
                )
            })
            .child(div().flex_1())
            .when_some(timer, |d, timer| d.child(timer))
            .when_some(artifact, |d, page| {
                d.child(row_button(
                    ("tool-artifact", ix),
                    "artboard",
                    t!("agent-view-artifact-cards-open"),
                    cx.listener(move |_, _, _, cx| {
                        cx.stop_propagation();
                        cx.emit(ThreadViewEvent::OpenArtifact(page.clone()));
                    }),
                ))
            })
            .when_some(subagent, |d, (id, _)| {
                d.child(
                    div()
                        .id(("tool-subagent", ix))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(crate::ui::sp(4.))
                        .h(px(20.))
                        .px(crate::ui::sp(6.))
                        .rounded(crate::ui::rad(4.))
                        .ty(Type::Label)
                        .text_color(theme::text_subtle())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::fill_selected()).text_color(theme::content()))
                        .child(icon("sidebar-right01", 12.).text_color(theme::text_subtle()))
                        .child(t!("agent-view-arakun-cmd-open"))
                        .role(gpui::Role::Button)
                        .aria_label(t!("agent-view-tool-rows-open-subagent"))
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.stop_propagation();
                            cx.emit(ThreadViewEvent::OpenSubagent(Some(id.clone())));
                        })),
                )
            })
            .when(expandable, |d| {
                d.child(chevron(
                    ("tool-chevron", ix),
                    open,
                    icon("arrow-right01", 14.)
                        .text_color(theme::text_faint())
                        .group_hover(group, |s| s.text_color(theme::text_muted())),
                ))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_open(ix, cx)))
            })
            .into_any_element()
    }
}

/// A small labelled button at the end of a tool row.
fn row_button(
    id: impl Into<gpui::ElementId>,
    icon_name: &'static str,
    label: SharedString,
    on_click: impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    crate::ui::labelled(div().id(id), gpui::Role::Button, label.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap(crate::ui::sp(4.))
        .h(px(20.))
        .px(crate::ui::sp(6.))
        .rounded(crate::ui::rad(4.))
        .ty(Type::Label)
        .text_color(theme::text_subtle())
        .cursor_pointer()
        .hover(|s| s.bg(theme::fill_selected()).text_color(theme::content()))
        .child(icon(icon_name, 12.).text_color(theme::text_subtle()))
        .child(label)
        .on_click(on_click)
}

/// A tool call as a screen reader says it: "Edited src/main.rs, 3 lines
/// added, 1 removed", with "failed" when it did.
fn tool_spoken(label: &ToolLabel, failed: bool, added: u32, removed: u32) -> String {
    let mut out = [label.action.as_ref(), label.target.trim()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
        .replace('\n', " ");
    if added > 0 || removed > 0 {
        out.push_str(", ");
        out.push_str(&match (added, removed) {
            (a, 0) => t!("agent-view-tool-rows-spoken-added", count = a),
            (0, r) => t!("agent-view-tool-rows-spoken-removed", count = r),
            (a, r) => t!(
                "agent-view-tool-rows-spoken-changed",
                added = a,
                removed = r
            ),
        });
    }
    if failed {
        out.push_str(", ");
        out.push_str(&t!("agent-view-tool-rows-spoken-failed"));
    }
    out
}

pub(super) fn tool_details(tool: &ToolCall, cwd: &Path, reveal: &Reveal) -> AnyElement {
    let mut col = div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(6.))
        .pt(crate::ui::sp(2.))
        .pb(crate::ui::sp(6.))
        .min_w_0();
    if tool.kind == "execute" {
        return col.child(terminal_card(tool, reveal)).into_any_element();
    }
    let mut any_text = false;
    for (k, c) in tool.content.iter().enumerate() {
        match c {
            ToolContent::Diff {
                path,
                old_text,
                new_text,
            } => col = col.child(diff_card(path, old_text.as_deref(), new_text, cwd, reveal)),
            ToolContent::Text { text } if !text.trim().is_empty() => {
                any_text = true;
                col = col.child(mono_block(k, text, theme::mix(0.55), reveal));
            }
            _ => {}
        }
    }
    // The raw output of an image is its bytes as base64.
    if !any_text
        && tool.images.is_empty()
        && let Some(out) = tool.raw_output.as_ref().filter(|o| !o.trim().is_empty())
        && !tool
            .content
            .iter()
            .any(|c| matches!(c, ToolContent::Diff { .. }))
    {
        col = col.child(mono_block(
            tool.content.len(),
            out,
            theme::mix(0.55),
            reveal,
        ));
    }
    col.into_any_element()
}

/// A command and what it printed, like a terminal: from the `_meta.terminal_output`
/// extension when the agent sends it, else the text it put in the tool's content.
pub(super) fn terminal_card(tool: &ToolCall, reveal: &Reveal) -> AnyElement {
    let cmd = tool
        .raw_input
        .as_ref()
        .and_then(|i| i.get("command"))
        .and_then(|c| c.as_str())
        .map(str::to_string);
    let (output, dropped) = if !tool.terminal_output.trim().is_empty() {
        (
            Cow::Borrowed(tool.terminal_output.as_str()),
            tool.terminal_dropped_lines,
        )
    } else {
        let texts: Vec<&str> = tool
            .content
            .iter()
            .filter_map(|c| match c {
                ToolContent::Text { text } if !text.trim().is_empty() => Some(unfence(text)),
                _ => None,
            })
            .collect();
        let text = if texts.is_empty() {
            Cow::Borrowed(tool.raw_output.as_deref().unwrap_or_default())
        } else {
            Cow::Owned(texts.join("\n"))
        };
        (text, 0)
    };
    // The end of a command's output says the most: how it finished. Only that
    // end is cleaned up, as this runs on every frame while the command prints.
    let (hidden, shown) = output_tail(&output, OUTPUT_LINES);
    let hidden = dropped + hidden;
    let failed = tool.exit_code.is_some_and(|c| c != 0) || tool.status == ToolStatus::Failed;
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
        .bg(theme::sunk())
        .overflow_hidden()
        .font_family(theme::FONT_MONO)
        .ty(Type::Mono)
        .line_height(px(20.))
        .when_some(cmd, |d, cmd| {
            d.child(
                div()
                    .flex()
                    .items_start()
                    .gap(crate::ui::sp(8.))
                    .px(crate::ui::sp(8.))
                    .py(crate::ui::sp(6.))
                    .child(div().flex_none().text_color(theme::text_faint()).child("$"))
                    .child(
                        reveal.text(
                            div()
                                .id("terminal-cmd")
                                .flex_1()
                                .min_w_0()
                                .text_color(theme::text_muted()),
                            &cmd,
                        ),
                    )
                    .child(markdown::copy_button_named(
                        "terminal-copy-cmd",
                        cmd.clone(),
                        t!("agent-view-tool-rows-copy-command"),
                    ))
                    .when(!shown.is_empty(), |d| {
                        d.child(markdown::copy_button_named(
                            "terminal-copy-output",
                            shown.clone(),
                            t!("agent-view-tool-rows-copy-output"),
                        ))
                    }),
            )
        })
        .when(hidden > 0, |d| {
            d.child(
                div()
                    .px(crate::ui::sp(8.))
                    .pt(crate::ui::sp(6.))
                    .text_color(theme::text_faint())
                    .child(t!("agent-view-tool-rows-earlier-lines", count = hidden)),
            )
        })
        .when(!shown.is_empty(), |d| {
            d.child(
                reveal.text(
                    div()
                        .id("terminal-output")
                        .px(crate::ui::sp(8.))
                        .py(crate::ui::sp(6.))
                        .text_color(theme::text_subtle()),
                    &shown,
                ),
            )
        })
        .when(failed, |d| {
            d.child(
                div()
                    .px(crate::ui::sp(8.))
                    .py(crate::ui::sp(4.))
                    .text_color(red().opacity(0.85))
                    .child(match tool.exit_code {
                        Some(code) => t!("agent-view-tool-rows-exited", code = code).to_string(),
                        None => t!("agent-view-tool-rows-failed").to_string(),
                    }),
            )
        })
        .into_any_element()
}

/// The last `n` lines of terminal output without escape sequences, and how
/// many lines come before them. Long lines are cut to their end.
fn output_tail(output: &str, n: usize) -> (u64, String) {
    const SHOWN_MAX: usize = 16 * 1024;
    let output = output.trim_end();
    let mut start = 0;
    let mut seen = 0;
    for (i, _) in output.rmatch_indices('\n') {
        seen += 1;
        if seen == n {
            start = i + 1;
            break;
        }
    }
    let mut from = start.max(output.len().saturating_sub(SHOWN_MAX));
    while !output.is_char_boundary(from) {
        from += 1;
    }
    // Lines the size cut removes whole are hidden too; a line cut through
    // still shows its end.
    let hidden = output[..from].bytes().filter(|&b| b == b'\n').count() as u64;
    (hidden, strip_ansi(&output[from..]).trim_end().to_string())
}

/// The inside of a fenced block, as Claude sends command output without the
/// terminal extension.
pub(super) fn unfence(text: &str) -> &str {
    let t = text.trim();
    match t.strip_prefix("```") {
        Some(rest) => {
            let body = rest.split_once('\n').map_or("", |(_, b)| b);
            body.strip_suffix("```").unwrap_or(body).trim_end()
        }
        None => text,
    }
}

/// Terminal output without its escape sequences (colors, cursor moves) and
/// with carriage-return redraws collapsed to what the line ended as.
pub(super) fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => {
                    while let Some(&n) = chars.peek() {
                        chars.next();
                        if ('@'..='~').contains(&n) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(n) = chars.next() {
                        if n == '\x07' || (n == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' => {
                let line_start = out.rfind('\n').map_or(0, |i| i + 1);
                out.truncate(line_start);
            }
            c => out.push(c),
        }
    }
    out
}

pub(super) fn mono_block(ix: usize, text: &str, color: Hsla, reveal: &Reveal) -> AnyElement {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let more = lines.len().saturating_sub(OUTPUT_LINES);
    let mut shown = lines[..lines.len().min(OUTPUT_LINES)].join("\n");
    if more > 0 {
        shown.push('\n');
        shown.push_str(&t!("agent-view-tool-rows-more-lines", count = more));
    }
    reveal
        .text(
            div()
                .id(("mono-block", ix))
                .min_w_0()
                .px(crate::ui::sp(8.))
                .font_family(theme::FONT_MONO)
                .ty(Type::Mono)
                .line_height(px(20.))
                .text_color(color),
            &shown,
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_output_tail_counts_the_lines_above_it() {
        let output: String = (1..=50)
            .map(|i| format!("\x1b[1mline {i}\x1b[0m\n"))
            .collect();
        let (hidden, shown) = output_tail(&output, 40);
        assert_eq!(hidden, 10);
        assert!(shown.starts_with("line 11\n"));
        assert!(shown.ends_with("line 50"));
        assert_eq!(output_tail("a\nb\n\n", 40), (0, "a\nb".to_string()));
        assert_eq!(output_tail("", 40), (0, String::new()));
    }

    #[test]
    fn a_long_line_is_cut_to_its_end() {
        let line = "é".repeat(20_000);
        let (hidden, shown) = output_tail(&line, 40);
        assert_eq!(hidden, 0);
        assert!(shown.len() <= 16 * 1024 && shown.chars().all(|c| c == 'é'));
        // Forty long lines: the ones cut away by size count as earlier lines.
        let output: String = (0..40).map(|_| format!("{}\n", "y".repeat(1024))).collect();
        let (hidden, shown) = output_tail(&output, 40);
        assert_eq!(hidden as usize + shown.lines().count(), 40);
        assert!(hidden >= 24);
    }

    fn command(cmd: &str, timeout: Option<u64>) -> ToolCall {
        let mut input = serde_json::json!({ "command": cmd });
        if let Some(ms) = timeout {
            input["timeout"] = ms.into();
        }
        serde_json::from_value(serde_json::json!({
            "id": "t", "title": cmd, "kind": "execute", "status": "in_progress",
            "raw_input": input,
        }))
        .unwrap()
    }

    #[test]
    fn a_tool_call_is_said_with_its_changes_and_failure() {
        let label = |action: &'static str, target: &str| ToolLabel {
            action: action.into(),
            target: target.to_string(),
            ..Default::default()
        };
        assert_eq!(
            tool_spoken(&label("Edited", "src/main.rs"), false, 3, 1),
            "Edited src/main.rs, 3 lines added, 1 removed"
        );
        assert_eq!(
            tool_spoken(&label("Edited", "a.rs"), false, 1, 0),
            "Edited a.rs, 1 line added"
        );
        assert_eq!(
            tool_spoken(&label("Ran", "cargo test\n--all"), true, 0, 0),
            "Ran cargo test --all, failed"
        );
        assert_eq!(tool_spoken(&label("", "Thinking"), false, 0, 0), "Thinking");
    }

    #[test]
    fn sleep_reads_its_seconds() {
        assert_eq!(sleep_secs("sleep 30"), Some(30.));
        assert_eq!(sleep_secs("sleep 1.5"), Some(1.5));
        assert_eq!(sleep_secs("sleep 2m 10"), Some(130.));
        assert_eq!(sleep_secs("sleep 1h"), Some(3600.));
        assert_eq!(sleep_secs("sleep"), None);
        assert_eq!(sleep_secs("sleep 0"), None);
        assert_eq!(sleep_secs("sleep 5 && cargo test"), None);
        assert_eq!(sleep_secs("sleepy 5"), None);
    }

    #[test]
    fn a_command_waits_for_its_sleep_or_its_timeout() {
        assert_eq!(
            wait_limit(&command("sleep 30", Some(60_000))),
            Some(Wait::Sleep(Duration::from_secs(30)))
        );
        assert_eq!(
            wait_limit(&command("cargo test", Some(600_000))),
            Some(Wait::Timeout(Duration::from_secs(600)))
        );
        assert_eq!(wait_limit(&command("cargo test", None)), None);
        // Too long for a Duration: falls back to the timeout instead of panicking.
        assert_eq!(
            wait_limit(&command("sleep 1e308d", Some(60_000))),
            Some(Wait::Timeout(Duration::from_secs(60)))
        );
        assert_eq!(wait_limit(&command("sleep 1e308d", None)), None);
        let mut read = command("sleep 30", None);
        read.kind = "read".into();
        assert_eq!(wait_limit(&read), None);
    }
}
