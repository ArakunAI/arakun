//! What the row the palette is on shows under its title: a pull request's
//! checks, a session's state, a file's code, a person's numbers.

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, Styled as _, div};

use super::*;
use crate::model::Status;
use crate::t;
use crate::theme;
use crate::ui::icon;
use crate::ui::{self as kit, Type, Typography as _};

fn status_line(
    lead: AnyElement,
    word: impl Into<SharedString>,
    color: gpui::Hsla,
    rest: String,
) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(crate::ui::sp(10.))
        .child(lead)
        .child(
            div()
                .flex()
                .items_center()
                .gap(crate::ui::sp(6.))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(color)
                        .child(word.into()),
                )
                .when(!rest.is_empty(), |d| {
                    d.child(div().text_color(theme::text_faint()).child(rest))
                }),
        )
        .into_any_element()
}

impl Palette {
    pub(super) fn preview_body(&mut self, e: &Entry, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if let Some(card) = &e.card {
            return self.card_preview(card, cx);
        }
        let item = &e.item;
        match &item.preview {
            Preview::Session {
                status,
                age,
                doing,
                added,
                removed,
                files,
                cost,
                quote,
                ..
            } => {
                let (lead, word, color) = match status {
                    Status::Working => (
                        kit::lead_spinner(),
                        t!("palette-status-working"),
                        theme::success().into(),
                    ),
                    Status::NeedsInput => (
                        kit::lead_dot(theme::accent(), true).into_any_element(),
                        t!("palette-status-needs-you"),
                        theme::accent(),
                    ),
                    Status::Error => (
                        kit::lead_dot(theme::error().into(), false).into_any_element(),
                        t!("palette-status-failed"),
                        theme::error().into(),
                    ),
                    Status::Idle => (
                        kit::lead_ring().into_any_element(),
                        t!("palette-status-idle"),
                        theme::text_muted(),
                    ),
                };
                let mut out = vec![status_line(lead, word, color, format!("· {age}"))];
                if let Some(q) = quote.clone().or_else(|| doing.clone()) {
                    out.push(kit::quote(format!("“{q}”")).into_any_element());
                }
                let mut stats = vec![(
                    format!("+{added}"),
                    t!("palette-stat-lines").to_string(),
                    Some(gpui::Hsla::from(theme::success())),
                )];
                if *removed > 0 {
                    stats.push((
                        format!("−{removed}"),
                        t!("palette-stat-removed").to_string(),
                        Some(theme::error().into()),
                    ));
                }
                if let Some(f) = files {
                    stats.push((f.to_string(), t!("palette-stat-files").to_string(), None));
                }
                if let Some(c) = cost {
                    stats.push((c.clone(), t!("palette-stat-cost").to_string(), None));
                }
                stats.truncate(3);
                if *added > 0 || *removed > 0 || cost.is_some() {
                    out.push(kit::stat_grid(&stats).into_any_element());
                }
                out
            }
            Preview::Pull {
                author,
                avatar,
                waiting,
                checks,
                merge,
                changes,
                opened,
                diff,
                ..
            } => {
                let mut out = Vec::new();
                if waiting.is_some() || !opened.is_empty() {
                    out.push(
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(8.))
                            .when_some(waiting.clone(), |d, (w, on_you)| {
                                d.child(kit::palette_pill(
                                    w,
                                    if on_you {
                                        theme::accent()
                                    } else {
                                        theme::text_subtle()
                                    },
                                ))
                            })
                            .when(!opened.is_empty(), |d| {
                                d.child(kit::row_sub(
                                    t!("palette-pull-opened", when = opened.clone()),
                                    true,
                                ))
                            })
                            .into_any_element(),
                    );
                }
                let mut props = kit::props();
                if !author.is_empty() {
                    props = props.child(kit::prop(
                        t!("palette-prop-author"),
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(6.))
                            .child(kit::ringed_avatar(author, avatar.as_deref(), 18.))
                            .child(author.clone()),
                    ));
                }
                if let Some((passed, total, colors)) = checks {
                    let colors: Vec<gpui::Hsla> = colors.iter().map(|t| t.color()).collect();
                    props = props.child(kit::prop(
                        t!("palette-prop-checks"),
                        div()
                            .flex()
                            .items_center()
                            .gap(crate::ui::sp(6.))
                            .child(kit::check_bars(&colors))
                            .child(kit::mono(format!("{passed}/{total}"), theme::text())),
                    ));
                }
                if let Some((text, tint)) = merge {
                    props = props.child(kit::prop(
                        t!("palette-prop-merge"),
                        div().text_color(tint.color()).child(text.clone()),
                    ));
                }
                if let Some((a, d, f)) = changes {
                    props = props.child(kit::prop(
                        t!("palette-prop-changes"),
                        div()
                            .flex()
                            .gap(crate::ui::sp(6.))
                            .child(kit::mono(format!("+{a}"), theme::success().into()))
                            .child(kit::mono(format!("−{d}"), theme::error().into()))
                            .child(kit::mono(
                                t!("palette-changes-files", count = *f),
                                theme::text(),
                            )),
                    ));
                }
                out.push(props.into_any_element());
                if !diff.is_empty() {
                    out.push(
                        kit::code_well()
                            .children(diff.iter().take(8).map(|l| {
                                let color: gpui::Hsla = if l.starts_with('+') {
                                    theme::success().into()
                                } else if l.starts_with('-') {
                                    theme::error().into()
                                } else {
                                    theme::text_subtle()
                                };
                                kit::code_line(None, l.clone(), color)
                            }))
                            .into_any_element(),
                    );
                }
                out
            }
            Preview::Person {
                for_you,
                you_owe,
                theirs,
                ..
            } => vec![
                kit::stat_grid(&[
                    (
                        for_you.to_string(),
                        t!("palette-person-for-you").to_string(),
                        Some(theme::accent()),
                    ),
                    (
                        you_owe.to_string(),
                        t!("palette-person-waiting").to_string(),
                        None,
                    ),
                    (
                        theirs.to_string(),
                        t!("palette-person-open").to_string(),
                        None,
                    ),
                ])
                .into_any_element(),
            ],
            Preview::Run {
                state,
                tint,
                ago,
                duration,
                commit,
                log,
                ..
            } => {
                let mut out = vec![status_line(
                    kit::lead_dot(tint.color(), false).into_any_element(),
                    state.clone(),
                    tint.color(),
                    format!(
                        "· {ago}{}",
                        duration
                            .as_ref()
                            .map(|d| format!(" · {d}"))
                            .unwrap_or_default()
                    ),
                )];
                if !log.is_empty() {
                    out.push(
                        kit::code_well()
                            .children(log.iter().take(10).enumerate().map(|(n, l)| {
                                kit::code_line(
                                    None,
                                    l.clone(),
                                    if n == 0 {
                                        theme::error().into()
                                    } else {
                                        theme::text_subtle()
                                    },
                                )
                            }))
                            .into_any_element(),
                    );
                }
                if !commit.is_empty() {
                    let commit = kit::prop(
                        t!("palette-prop-commit"),
                        kit::mono(commit.clone(), theme::text()),
                    );
                    out.push(kit::props().child(commit).into_any_element());
                }
                out
            }
            Preview::File { path, line, .. } => self.file_preview(path, *line, cx),
            Preview::Command { cli, .. } => cli
                .iter()
                .map(|c| {
                    let cli =
                        kit::prop(t!("palette-prop-cli"), kit::mono(c.clone(), theme::text()));
                    kit::props().child(cli).into_any_element()
                })
                .collect(),
            Preview::View { stats, .. } if stats.is_empty() => Vec::new(),
            Preview::View { stats, .. } => {
                let cells: Vec<(String, String, Option<gpui::Hsla>)> = stats
                    .iter()
                    .take(3)
                    .map(|(v, l)| (v.clone(), l.clone(), None))
                    .collect();
                vec![kit::stat_grid(&cells).into_any_element()]
            }
            Preview::Setting { blurb, .. } => {
                vec![kit::preview_text(blurb.clone()).into_any_element()]
            }
            Preview::Profile { id } => self.profile_body(id, cx),
            Preview::Schemes => vec![self.schemes_body(cx)],
            Preview::RailWidth => vec![self.width_body(cx)],
            Preview::Project {
                branch,
                envs,
                sessions,
                ..
            } => vec![
                kit::props()
                    .child(kit::prop(
                        t!("palette-prop-branch"),
                        kit::mono(branch.clone(), theme::text()),
                    ))
                    .child(kit::prop(t!("palette-prop-environments"), envs.to_string()))
                    .child(kit::prop(t!("palette-prop-sessions"), sessions.to_string()))
                    .into_any_element(),
            ],
            Preview::Memory {
                kind,
                body,
                files,
                hits,
                ..
            } => {
                let mut props =
                    kit::props().child(kit::prop(t!("palette-prop-kind"), kind.clone()));
                if !files.is_empty() {
                    props = props.child(kit::prop(
                        t!("palette-prop-files"),
                        kit::mono(files.join(", "), theme::text()),
                    ));
                }
                props = props.child(kit::prop(
                    t!("palette-prop-used"),
                    t!("palette-used-times", count = *hits),
                ));
                vec![
                    kit::preview_text(body.chars().take(420).collect::<String>())
                        .line_clamp(9)
                        .into_any_element(),
                    props.into_any_element(),
                ]
            }
            Preview::Error(e) => error_preview(e),
            Preview::Branch { .. } | Preview::None => Vec::new(),
        }
    }

    fn file_preview(
        &mut self,
        path: &std::path::Path,
        line: Option<u32>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(snip) = self.snippet(path, line, cx) else {
            return vec![kit::palette_note(t!("palette-preview-reading")).into_any_element()];
        };
        match snip {
            Some((lines, _)) if !lines.is_empty() => vec![
                kit::code_well()
                    .children(lines.into_iter().map(|(n, l)| {
                        let at = line == Some(n);
                        kit::code_line(
                            Some(n),
                            l,
                            if at {
                                theme::text()
                            } else {
                                theme::text_subtle()
                            },
                        )
                        .when(at, |d| d.text_color(theme::active()))
                    }))
                    .into_any_element(),
            ],
            _ => vec![kit::palette_note(t!("palette-preview-no-file")).into_any_element()],
        }
    }

    fn card_preview(&mut self, card: &Card, cx: &mut Context<Self>) -> Vec<AnyElement> {
        match card {
            // Their cards say it all.
            Card::Need | Card::Move(_) | Card::Remember(_) => Vec::new(),
            Card::Clip(clip::Clip::Error(e)) => error_preview(e),
            Card::Clip(clip::Clip::GitHub { link, .. }) => {
                let found = self.seed.items.iter().find(|it| match (link, &it.target) {
                    (
                        clip::GitHubLink::Pull { number, repo }
                        | clip::GitHubLink::Issue { number, repo },
                        Target::Pull(r),
                    ) => r.number == *number && r.repo.eq_ignore_ascii_case(repo),
                    _ => false,
                });
                match found.cloned() {
                    Some(it) => self.preview_body(
                        &Entry {
                            item: it,
                            ranges: Vec::new(),
                            card: None,
                        },
                        cx,
                    ),
                    None => vec![
                        kit::preview_text(t!("palette-preview-clip-unknown")).into_any_element(),
                    ],
                }
            }
            // The failed run that goes with the question.
            Card::Ask => match self.failure().filter(|_| self.branch_chip().is_some()) {
                None => Vec::new(),
                Some(f) => vec![
                    div()
                        .flex()
                        .gap(crate::ui::sp(4.))
                        .ty(Type::Label)
                        .text_color(theme::text_subtle())
                        .child(t!("palette-ask-with-failure"))
                        .child(div().text_color(theme::error()).child(f.what.clone()))
                        .into_any_element(),
                    kit::code_well()
                        .children(f.log.iter().take(8).enumerate().map(|(n, l)| {
                            kit::code_line(
                                None,
                                l.clone(),
                                if n == 0 {
                                    theme::error().into()
                                } else {
                                    theme::text_subtle()
                                },
                            )
                        }))
                        .into_any_element(),
                ],
            },
            Card::Answer => {
                let f = self.answer.as_ref().and_then(|a| a.failure.clone());
                match f.and_then(|what| self.seed.failures.iter().find(|x| x.what == what).cloned())
                {
                    Some(f) => vec![
                        status_line(
                            kit::lead_dot(theme::error().into(), false).into_any_element(),
                            t!("palette-status-failed"),
                            theme::error().into(),
                            String::new(),
                        ),
                        kit::code_well()
                            .children(f.log.iter().take(10).enumerate().map(|(n, l)| {
                                kit::code_line(
                                    None,
                                    l.clone(),
                                    if n == 0 {
                                        theme::error().into()
                                    } else {
                                        theme::text_subtle()
                                    },
                                )
                            }))
                            .into_any_element(),
                    ],
                    None => {
                        vec![kit::preview_text(t!("palette-preview-quick-text")).into_any_element()]
                    }
                }
            }
            Card::OfferAnswer => {
                vec![kit::preview_text(t!("palette-preview-quick-offer-text")).into_any_element()]
            }
            Card::OfferRule => vec![
                kit::preview_text(t!("palette-preview-automation-offer-text")).into_any_element(),
            ],
            Card::Rule(d) => {
                let pull = match &d.trigger {
                    automation::Trigger::PrChecksPass { number, repo } | automation::Trigger::PrMerged { number, repo } => self
                        .seed
                        .items
                        .iter()
                        .find(|it| matches!(&it.target, Target::Pull(r) if r.number == *number && r.repo.eq_ignore_ascii_case(repo)))
                        .cloned(),
                    _ => None,
                };
                let mut props = kit::props();
                if let Some(Preview::Pull {
                    checks, waiting, ..
                }) = pull.as_ref().map(|p| &p.preview)
                {
                    if let Some((passed, total, _)) = checks {
                        props = props.child(kit::prop(
                            t!("palette-prop-watching"),
                            t!("palette-watching-checks", total = *total, passed = *passed),
                        ));
                    }
                    if let Some((w, _)) = waiting
                        && d.steps
                            .iter()
                            .any(|s| matches!(s, automation::Step::Merge { .. }))
                    {
                        props = props.child(kit::prop(
                            t!("palette-prop-needs"),
                            div().text_color(theme::accent()).child(w.clone()),
                        ));
                    }
                }
                if let Some(automation::Step::Merge { method }) = d
                    .steps
                    .iter()
                    .find(|s| matches!(s, automation::Step::Merge { .. }))
                {
                    props = props.child(kit::prop(
                        t!("palette-prop-merge-method"),
                        t!("palette-merge-method-default", method = method.to_string()),
                    ));
                }
                props = match &d.trigger {
                    automation::Trigger::At { at } => {
                        props.child(kit::prop(t!("palette-prop-rings"), sentence::clock(*at)))
                    }
                    // The next time shows that nine was read as nine.
                    automation::Trigger::Schedule(schedule) => {
                        let now = crate::memory::now();
                        match schedule.next_after(now) {
                            Some(at) => props.child(kit::prop(
                                t!("palette-prop-next-run"),
                                crate::schedule::when(at, now),
                            )),
                            None => props,
                        }
                    }
                    _ if d.repeat == automation::Repeat::EveryTime => props.child(kit::prop(
                        t!("palette-prop-repeats"),
                        t!("palette-repeats-every-time"),
                    )),
                    _ => props,
                };
                if d.hours > 0 {
                    props = props.child(kit::prop(
                        t!("palette-prop-expires"),
                        t!("palette-expires-in", hours = d.hours),
                    ));
                }
                vec![
                    props.into_any_element(),
                    kit::preview_text(t!("palette-preview-automation-text")).into_any_element(),
                ]
            }
            Card::Todo(_) => {
                vec![kit::preview_text(t!("palette-preview-todo-text")).into_any_element()]
            }
            Card::Cloud(_) => {
                let pilot = self.seed.pilot.clone().unwrap_or_default();
                let place = match pilot.pull.as_ref().filter(|_| self.cloud_to_pull) {
                    Some((n, t)) => {
                        t!("palette-preview-cloud-pull", number = *n, title = t.clone())
                    }
                    None => t!("palette-preview-cloud-branch"),
                };
                vec![
                    kit::preview_text(place).into_any_element(),
                    kit::preview_text(t!("palette-preview-cloud-text")).into_any_element(),
                ]
            }
            Card::Confirm(..) => {
                vec![kit::preview_text(t!("palette-preview-merge-text")).into_any_element()]
            }
        }
    }
}

fn error_preview(e: &clip::ErrorText) -> Vec<AnyElement> {
    let lines: Vec<&str> = e.text.lines().collect();
    vec![
        kit::code_well()
            .children(lines.iter().take(14).enumerate().map(|(n, l)| {
                kit::code_line(
                    None,
                    l.to_string(),
                    if n == 0 || l.trim_start().starts_with('|') && l.contains("here") {
                        theme::error().into()
                    } else {
                        theme::text_subtle()
                    },
                )
            }))
            .into_any_element(),
        div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(6.))
            .child(icon("sparkles", 12.).text_color(theme::text_subtle()))
            .child(kit::row_sub(t!("palette-preview-error-hint"), false))
            .into_any_element(),
    ]
}
