//! Publish a widget: an author gives a GitHub repository and a tag, Check
//! runs the checks an install runs on those files (or on a folder they pick)
//! and draws the preview from `sample.json`, and Submit sends the repository
//! and tag to Arakun, which lists the version as Not verified. My widgets
//! lists what the account published and where each version stands.
//!
//! The service side is `POST /widgets/submit` and `GET /widgets/mine`
//! (`crate::cloud`). It fetches the tag and checks it again: the local check
//! only saves the author a round trip.

use std::path::Path;
use std::time::SystemTime;

use gpui::MouseButton;

use super::widget_index::Card;
use super::*;
use crate::cloud::{self, MyWidget, MyWidgetVersion, Stamp, WidgetReview, WidgetSubmitted};
use crate::widget::blocks::Block;
use crate::widget::manifest::{self, Files, Manifest};
use crate::widget::{sandbox, store};
use crate::widget_blocks;

const DIALOG_W: f32 = 560.;

/// Where Check reads a widget from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Origin {
    /// The files at a tag of a GitHub repository, as Arakun will read them.
    Tag { repository: String, tag: String },
    /// A folder on this computer, with the tag it will be published as when
    /// one was typed.
    Folder { dir: PathBuf, tag: Option<String> },
}

/// A widget that passed the checks, with what the dialog shows of it.
#[derive(Clone, Debug)]
pub(super) struct Checked {
    pub manifest: Manifest,
    /// All its files together, in bytes.
    pub bytes: usize,
    /// The size the preview is drawn in.
    pub size: String,
    pub preview: Block,
}

/// The dialog and My widgets.
#[derive(Default)]
pub(super) struct PublishState {
    pub(super) open: bool,
    repo: Option<Entity<TextInput>>,
    tag: Option<Entity<TextInput>>,
    folder: Option<PathBuf>,
    checking: bool,
    /// What the last Check read, and what it found.
    checked: Option<(Origin, Result<Checked, SharedString>)>,
    submitting: bool,
    submitted: Option<Result<WidgetSubmitted, SharedString>>,
    /// What the account published, read when the Widgets page opens signed in.
    pub(super) mine: Loadable<Vec<MyWidget>, SharedString>,
    /// The service and session to call it with, as the shell last said.
    account: Option<(String, String)>,
    /// The keyring has been read, so no session means signed out.
    account_ready: bool,
    _subs: Vec<Subscription>,
}

impl ExtensionsView {
    /// The account the shell signed in with, or none. A new account reads
    /// My widgets again.
    pub fn set_account(
        &mut self,
        ready: bool,
        account: Option<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        let changed = self.ps.account != account;
        self.ps.account_ready = ready;
        if changed {
            self.ps.account = account;
            self.ps.mine.reset();
            if self.market == Market::Widgets {
                self.load_mine(cx);
            }
        }
        cx.notify();
    }

    /// Reads My widgets once per account. Signed out, there is nothing to read.
    pub(super) fn load_mine(&mut self, cx: &mut Context<Self>) {
        let Some((base, session)) = self.ps.account.clone() else {
            return;
        };
        if self.ps.mine.data.is_some() || self.ps.mine.error.is_some() {
            return;
        }
        self.ps.mine.start(
            cx,
            |this| &mut this.ps.mine,
            async move { cloud::my_widgets(&base, &session).map_err(|e| e.to_string()) },
            |this, found, _| this.ps.mine.settle(found.map_err(SharedString::from)),
        );
    }

    fn reload_mine(&mut self, cx: &mut Context<Self>) {
        self.ps.mine.cancel();
        self.ps.mine.data = None;
        self.ps.mine.error = None;
        self.load_mine(cx);
    }

    /// Opens the dialog, with the repository filled in for a new version of
    /// one already published.
    pub(super) fn open_publish(
        &mut self,
        repository: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let repo = self.ps.repo.get_or_insert_with(|| {
            cx.new(|cx| TextInput::new("https://github.com/you/your-widget", cx))
        });
        let repo = repo.clone();
        let tag = self
            .ps
            .tag
            .get_or_insert_with(|| cx.new(|cx| TextInput::new("v0.1.0", cx)))
            .clone();
        if self.ps._subs.is_empty() {
            for input in [&repo, &tag] {
                self.ps._subs.push(
                    cx.subscribe(input, |this, _, ev: &InputEvent, cx| match ev {
                        // What was checked or sent was for the old text.
                        InputEvent::Changed => {
                            this.ps.submitted = None;
                            cx.notify();
                        }
                        InputEvent::Submit => this.check_widget(cx),
                        InputEvent::Cancel => this.close_publish(cx),
                        _ => {}
                    }),
                );
            }
        }
        if let Some(r) = repository {
            repo.update(cx, |i, cx| i.set_text(r.to_string(), cx));
            tag.update(cx, |i, cx| i.set_text("", cx));
            self.ps.folder = None;
            self.ps.checked = None;
        }
        self.ps.submitted = None;
        self.ps.open = true;
        let first = if repository.is_some() { &tag } else { &repo };
        window.focus(&first.focus_handle(cx), cx);
        cx.notify();
    }

    fn close_publish(&mut self, cx: &mut Context<Self>) {
        self.ps.open = false;
        cx.notify();
    }

    fn input_text(input: &Option<Entity<TextInput>>, cx: &App) -> String {
        input
            .as_ref()
            .map(|i| i.read(cx).text().trim().to_string())
            .unwrap_or_default()
    }

    /// What Check would read now, or what is missing for it.
    fn origin(&self, cx: &App) -> Result<Origin, String> {
        let tag = Self::input_text(&self.ps.tag, cx);
        if let Some(dir) = &self.ps.folder {
            return Ok(Origin::Folder {
                dir: dir.clone(),
                tag: (!tag.is_empty()).then_some(tag),
            });
        }
        let repository = repository(&Self::input_text(&self.ps.repo, cx))?;
        if tag.is_empty() {
            return Err("Type the tag to publish, like v0.1.0".into());
        }
        Ok(Origin::Tag { repository, tag })
    }

    fn check_widget(&mut self, cx: &mut Context<Self>) {
        if self.ps.checking {
            return;
        }
        let origin = match self.origin(cx) {
            Ok(o) => o,
            Err(e) => {
                self.ps.checked = None;
                self.ps.submitted = Some(Err(e.into()));
                cx.notify();
                return;
            }
        };
        self.ps.checking = true;
        self.ps.submitted = None;
        cx.notify();
        let task = cx.background_spawn({
            let origin = origin.clone();
            async move { check_origin(&origin) }
        });
        cx.spawn(async move |this, cx| {
            let found = task.await;
            let _ = this.update(cx, |this, cx| {
                this.ps.checking = false;
                this.ps.checked = Some((origin, found.map_err(SharedString::from)));
                cx.notify();
            });
        })
        .detach();
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Check this widget".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = rx
                .await
                .ok()
                .and_then(|r| r.ok())
                .flatten()
                .unwrap_or_default();
            if let Some(dir) = picked.into_iter().next() {
                let _ = this.update(cx, |this, cx| {
                    this.ps.folder = Some(dir);
                    this.ps.checked = None;
                    this.ps.submitted = None;
                    this.check_widget(cx);
                });
            }
        })
        .detach();
    }

    /// The repository and tag Submit sends, once Check passed for them.
    fn ready_to_submit(&self, cx: &App) -> Option<(String, String)> {
        let (_, Ok(checked)) = self.ps.checked.as_ref()? else {
            return None;
        };
        let repo = repository(&Self::input_text(&self.ps.repo, cx)).ok()?;
        let tag = Self::input_text(&self.ps.tag, cx);
        manifest::check_tag(&checked.manifest.widget.version, &tag).ok()?;
        // What was checked must be what is sent: the same repository and tag,
        // or a folder checked against that tag.
        let same = match &self.ps.checked.as_ref()?.0 {
            Origin::Tag {
                repository,
                tag: checked_tag,
            } => *repository == repo && *checked_tag == tag,
            Origin::Folder { tag: t, .. } => t.as_deref() == Some(tag.as_str()),
        };
        same.then_some((repo, tag))
    }

    fn submit_widget(&mut self, cx: &mut Context<Self>) {
        if self.ps.submitting {
            return;
        }
        let Some((base, session)) = self.ps.account.clone() else {
            return;
        };
        let Some((repo, tag)) = self.ready_to_submit(cx) else {
            return;
        };
        self.ps.submitting = true;
        self.ps.submitted = None;
        cx.notify();
        let task = cx.background_spawn(async move {
            cloud::submit_widget(&base, &session, &repo, &tag).map_err(|e| match e {
                cloud::Error::SignedOut => "Your sign-in ended. Sign in again to publish.".into(),
                e => e.to_string(),
            })
        });
        cx.spawn(async move |this, cx| {
            let sent = task.await;
            let _ = this.update(cx, |this, cx| {
                this.ps.submitting = false;
                let ok = sent.is_ok();
                this.ps.submitted = Some(sent.map_err(SharedString::from));
                if ok {
                    this.reload_mine(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The Publish a widget button, for the Widgets page and its empty state.
    pub(super) fn publish_button(&self, id: &'static str, cx: &mut Context<Self>) -> AnyElement {
        ui::button_with(
            id,
            Some("cloud-upload"),
            "Publish a widget",
            ButtonKind::Outline,
            true,
        )
        .tooltip(ui::tip_text(
            "List a widget from a tag of your GitHub repository",
        ))
        .on_click(cx.listener(|this, _, window, cx| this.open_publish(None, window, cx)))
        .into_any_element()
    }

    /// My widgets on the Widgets page: each widget with its versions and
    /// where each stands. Nothing while signed out or with none published.
    pub(super) fn render_mine(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.ps.account.as_ref()?;
        let mine = &self.ps.mine;
        let body: AnyElement = match (&mine.data, &mine.error) {
            (None, Some(e)) => {
                note(format!("Your widgets can't be read: {e}"), Tone::Danger).into_any_element()
            }
            (None, None) if mine.loading() => {
                ui::loading("Reading your widgets…").into_any_element()
            }
            (None, None) => return None,
            (Some(list), _) if list.is_empty() => return None,
            (Some(list), _) => {
                let mut col = div().flex().flex_col().gap(ui::sp(10.));
                for (i, w) in list.iter().enumerate() {
                    col = col.child(self.my_widget(i, w, cx));
                }
                col.into_any_element()
            }
        };
        Some(
            div()
                .flex()
                .flex_col()
                .gap(ui::sp(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui::sp(10.))
                        .child(
                            div()
                                .flex_none()
                                .ty(Type::Heading)
                                .text_color(theme::text())
                                .child("My widgets"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .ty(Type::Caption)
                                .text_color(theme::text_faint())
                                .child("What you published, and where each version stands."),
                        ),
                )
                .child(body),
        )
    }

    fn my_widget(&self, i: usize, w: &MyWidget, cx: &mut Context<Self>) -> Div {
        let repository = w.repository.clone();
        let name = if w.name.is_empty() {
            w.id.clone()
        } else {
            w.name.clone()
        };
        let mut rows = div().flex().flex_col();
        for (j, v) in w.versions.iter().enumerate() {
            rows = rows.child(version_row((i, j), &w.repository, v));
        }
        if w.versions.is_empty() {
            rows = rows.child(
                div()
                    .py(ui::sp(6.))
                    .ty(Type::Caption)
                    .text_color(theme::text_faint())
                    .child("No versions yet."),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(6.))
            .p(ui::sp(12.))
            .rounded(ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border())
            .bg(theme::background())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui::sp(10.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .ty(Type::Label)
                                    .text_color(theme::text())
                                    .child(name),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .ty(Type::Caption)
                                    .text_color(theme::text_subtle())
                                    .child(format!(
                                        "{} · {}",
                                        w.id,
                                        w.repository.trim_start_matches("https://")
                                    )),
                            ),
                    )
                    .child(
                        ui::button_with(
                            ("widget-new-version", i),
                            Some("add01"),
                            "Publish a new version",
                            ButtonKind::Ghost,
                            true,
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.open_publish(Some(&repository), window, cx)
                            },
                        )),
                    ),
            )
            .child(rows)
    }

    /// The dialog over the Marketplace, while it is open.
    pub(super) fn render_publish(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.ps.open {
            return None;
        }
        let (Some(repo), Some(tag)) = (self.ps.repo.clone(), self.ps.tag.clone()) else {
            return None;
        };
        let signed_out = self.ps.account_ready && self.ps.account.is_none();
        let ready = self.ready_to_submit(cx);
        let can_submit = ready.is_some()
            && self.ps.account.is_some()
            && !self.ps.submitting
            && !matches!(self.ps.submitted, Some(Ok(_)));

        let folder_line = self.ps.folder.as_ref().map(|dir| {
            div()
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .child(icon("folder01", 13.).text_color(theme::text_subtle()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .ty(Type::Mono)
                        .text_color(theme::text_subtle())
                        .child(short_path(dir)),
                )
                .child(
                    ui::icon_button(
                        "widget-publish-folder-clear",
                        "cancel01",
                        12.,
                        "Read the tag instead",
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ps.folder = None;
                        this.ps.checked = None;
                        cx.notify();
                    })),
                )
        });

        let result: Option<AnyElement> = if self.ps.checking {
            Some(
                busy(match &self.ps.folder {
                    Some(_) => "Reading the folder and drawing the sample…".to_string(),
                    None => format!(
                        "Reading {} at {} and drawing the sample…",
                        Self::input_text(&self.ps.repo, cx).trim_start_matches("https://"),
                        Self::input_text(&self.ps.tag, cx)
                    ),
                })
                .into_any_element(),
            )
        } else {
            self.ps.checked.as_ref().map(|(origin, found)| match found {
                Ok(c) => checked_view(origin, c).into_any_element(),
                Err(e) => note(e.clone(), Tone::Danger).into_any_element(),
            })
        };

        let outcome: Option<Div> = if self.ps.submitting {
            Some(busy("Sending it to Arakun…".to_string()))
        } else {
            match &self.ps.submitted {
                Some(Ok(s)) => Some(note(
                    format!(
                        "Listed {} {} at {}. It shows as Not verified until a person at Arakun reviews it.",
                        s.id,
                        s.version,
                        &s.commit[..7.min(s.commit.len())]
                    ),
                    Tone::Success,
                )),
                Some(Err(e)) => Some(note(e.clone(), Tone::Danger)),
                None => None,
            }
        };

        let why_not = if signed_out {
            None
        } else if ready.is_none() && matches!(self.ps.checked, Some((_, Ok(_)))) {
            Some("Submit sends a repository and a tag: type the ones you checked.")
        } else if self.ps.checked.is_none() {
            Some("Check it first: Arakun runs the same checks when you submit.")
        } else {
            None
        };

        let sign_in = signed_out.then(|| {
            div()
                .flex()
                .items_center()
                .gap(ui::sp(10.))
                .px(ui::sp(12.))
                .py(ui::sp(10.))
                .rounded(ui::rad(ui::RADIUS))
                .border_1()
                .border_color(theme::border())
                .child(icon("user", 14.).text_color(theme::text_subtle()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ty(Type::Body)
                        .text_color(theme::text_subtle())
                        .child("Sign in to publish. You can check a widget without it."),
                )
                .child(
                    ui::button(
                        "widget-publish-sign-in",
                        "Sign in",
                        ButtonKind::Primary,
                        true,
                    )
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(ExtensionsEvent::SignIn))),
                )
        });

        let done = matches!(self.ps.submitted, Some(Ok(_)));
        let panel = ui::modal_panel("widget-publish", DIALOG_W, "Publish a widget")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(ui::modal_header(
                "Publish a widget",
                Some(
                    "Arakun lists a version from a tag of your GitHub repository, as Not verified until a person reviews it."
                        .into(),
                ),
                ui::close_button("widget-publish-close")
                    .on_click(cx.listener(|this, _, _, cx| this.close_publish(cx))),
            ))
            .child(
                div()
                    .id("widget-publish-body")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .gap(ui::sp(12.))
                    .p(ui::sp(16.))
                    .overflow_y_scroll()
                    .children(sign_in)
                    .child(labelled_input("Repository", repo))
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap(ui::sp(8.))
                            .child(div().flex_1().child(labelled_input("Tag", tag)))
                            .child(
                                ui::button(
                                    "widget-publish-check",
                                    "Check",
                                    ButtonKind::Outline,
                                    !self.ps.checking,
                                )
                                .tooltip(ui::tip_text(
                                    "Read the files and run the checks an install runs",
                                ))
                                .on_click(cx.listener(|this, _, _, cx| this.check_widget(cx))),
                            )
                            .child(
                                ui::button_with(
                                    "widget-publish-folder",
                                    Some("folder01"),
                                    "Check a folder…",
                                    ButtonKind::Ghost,
                                    !self.ps.checking,
                                )
                                .tooltip(ui::tip_text(
                                    "Check the files in a folder on this computer before you tag them",
                                ))
                                .on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx))),
                            ),
                    )
                    .children(folder_line)
                    .children(result)
                    .children(outcome),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(ui::sp(8.))
                    .px(ui::sp(16.))
                    .pb(ui::sp(14.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .ty(Type::Caption)
                            .text_color(theme::text_faint())
                            .children(why_not),
                    )
                    .child(
                        ui::button(
                            "widget-publish-cancel",
                            if done { "Done" } else { "Cancel" },
                            ButtonKind::Ghost,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.close_publish(cx))),
                    )
                    .when(!done, |d| {
                        d.child(
                            ui::button(
                                "widget-publish-submit",
                                "Submit",
                                ButtonKind::Primary,
                                can_submit,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.submit_widget(cx))),
                        )
                    }),
            );

        Some(
            // a11y: the backdrop only closes the dialog, which has its own
            // Close and Cancel.
            div()
                .id("widget-publish-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p(ui::sp(24.))
                .bg(gpui::black().opacity(0.4))
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.close_publish(cx)),
                )
                .child(panel)
                .into_any_element(),
        )
    }
}

/// A GitHub repository as typed, made the address Arakun takes:
/// `https://github.com/owner/repo`. `owner/repo` and `github.com/owner/repo`
/// are taken too.
pub(super) fn repository(typed: &str) -> Result<String, String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err("Type the repository, like https://github.com/you/your-widget".into());
    }
    let full = if typed.starts_with("https://") {
        typed.to_string()
    } else if let Some(rest) = typed.strip_prefix("http://") {
        format!("https://{rest}")
    } else if typed.starts_with("github.com/") {
        format!("https://{typed}")
    } else {
        format!("https://github.com/{typed}")
    };
    store::github_slug(&full).map(|slug| format!("https://github.com/{slug}"))
}

/// Off the main thread: reads the files from where they are and checks them.
fn check_origin(origin: &Origin) -> Result<Checked, String> {
    match origin {
        Origin::Tag { repository, tag } => {
            let files = store::download_tag(repository, tag)?;
            check(&files, Some(tag))
        }
        Origin::Folder { dir, tag } => {
            let files = store::read_dir(dir)?;
            check(&files, tag.as_deref())
        }
    }
}

/// The checks an install runs (the files, the manifest, every size drawing
/// its sample), and that the tag names the version.
pub(super) fn check(files: &Files, tag: Option<&str>) -> Result<Checked, String> {
    let m = store::validate(files)?;
    if let Some(tag) = tag {
        manifest::check_tag(&m.widget.version, tag)?;
    }
    if m.widget.blocks > manifest::BLOCKS {
        return Err(format!(
            "It draws with blocks version {}; this Arakun draws version {}",
            m.widget.blocks,
            manifest::BLOCKS
        ));
    }
    let size = Card::preview_size(&m).to_string();
    let text = |name: &str| String::from_utf8_lossy(&files[name]).into_owned();
    let preview = sandbox::preview(m.clone(), &text("main.rhai"), &text("sample.json"), &size)?;
    Ok(Checked {
        bytes: files.values().map(Vec::len).sum(),
        manifest: m,
        size,
        preview,
    })
}

/// "a wide card and its own tab", for the sizes a widget names.
pub(super) fn sizes_in_words(sizes: &[String]) -> String {
    let words: Vec<&str> = sizes
        .iter()
        .map(|s| match s.as_str() {
            "small" => "a small card",
            "wide" => "a wide card",
            "tab" => "its own tab",
            "bar" => "a bar",
            other => other,
        })
        .collect();
    match words.as_slice() {
        [] => String::new(),
        [one] => one.to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What a passed check shows: the widget, its size, the preview from
/// `sample.json` and what it needs, in plain words.
fn checked_view(origin: &Origin, c: &Checked) -> Div {
    let m = &c.manifest;
    let from = match origin {
        Origin::Tag { tag, .. } => format!("at {tag}"),
        Origin::Folder { .. } => "in the folder".to_string(),
    };
    let mut needs = div().flex().flex_col().gap(ui::sp(8.));
    let lines = m.needs.lines();
    if lines.is_empty() {
        needs = needs.child(need(
            "Only draw its sample and what it is given",
            "It asks for nothing else.",
        ));
    }
    for (what, why) in lines {
        needs = needs.child(need(&what, &why));
    }
    for s in &m.needs.secret {
        needs = needs.child(need(
            &format!("Use a {} the person adds", s.label),
            &format!("Kept in their keychain, sent only to {}.", s.host),
        ));
    }
    div()
        .flex()
        .flex_col()
        .gap(ui::sp(12.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .child(icon("checkmark-circle02", 14.).text_color(theme::success()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ty(Type::Label)
                        .text_color(theme::text())
                        .child(format!(
                            "{} {} {from} passes the checks",
                            m.widget.id, m.widget.version
                        )),
                ),
        )
        .child(
            div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(format!(
                    "{} · {} KB of {} KB · draws in {}",
                    m.widget.name,
                    c.bytes.div_ceil(1024),
                    manifest::MAX_FILES / 1024,
                    sizes_in_words(&m.widget.sizes)
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(ui::sp(8.))
                .child(ui::overline(&format!("Preview · sample data · {}", c.size)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .max_h(px(220.))
                        .overflow_hidden()
                        .p(ui::sp(14.))
                        .rounded(ui::rad(ui::RADIUS))
                        .bg(theme::sunk())
                        .border_1()
                        .border_color(theme::border_subtle())
                        .child(widget_blocks::render(&c.preview, DIALOG_W - 64.)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(ui::sp(8.))
                .child(ui::overline("It asks to"))
                .child(needs),
        )
}

fn need(what: &str, why: &str) -> Div {
    div()
        .flex()
        .items_start()
        .gap(ui::sp(8.))
        .child(
            icon("checkmark-circle02", 13.)
                .flex_none()
                .text_color(theme::text_subtle()),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .child(
                    div()
                        .ty(Type::Label)
                        .text_color(theme::text())
                        .child(what.to_string()),
                )
                .when(!why.is_empty(), |d| {
                    d.child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(why.to_string()),
                    )
                }),
        )
}

fn labelled_input(label: &str, input: Entity<TextInput>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(ui::sp(4.))
        .child(
            div()
                .ty(Type::Label)
                .text_color(theme::text())
                .child(label.to_string()),
        )
        .child(
            ui::field()
                .border_1()
                .border_color(theme::border_strong())
                .bg(theme::background())
                .ty(Type::Body)
                .child(div().flex_1().min_w_0().child(input)),
        )
}

fn busy(text: String) -> Div {
    div()
        .flex()
        .items_center()
        .gap(ui::sp(6.))
        .ty(Type::Caption)
        .text_color(theme::text_subtle())
        .child(ui::spinner(12., theme::text_faint()))
        .child(text)
}

/// The badge of a version's state, and its reason in words.
pub(super) fn review_badge(state: WidgetReview) -> (&'static str, Tone) {
    match state {
        WidgetReview::NotVerified => ("Not verified", Tone::Warning),
        WidgetReview::Verified => ("Verified", Tone::Success),
        WidgetReview::Rejected => ("Rejected", Tone::Danger),
        WidgetReview::Pulled => ("Pulled", Tone::Neutral),
        WidgetReview::Unknown => ("Unknown", Tone::Neutral),
    }
}

/// One version in My widgets: its number, its state, why, when, and its
/// commit.
fn version_row(key: (usize, usize), repository: &str, v: &MyWidgetVersion) -> Div {
    let (word, tone) = review_badge(v.state);
    let commit = format!("{}/commit/{}", repository.trim_end_matches('/'), v.commit);
    let short = v.commit[..7.min(v.commit.len())].to_string();
    let reason = v.reason.clone().filter(|r| !r.is_empty());
    div()
        .flex()
        .flex_col()
        .gap(ui::sp(2.))
        .py(ui::sp(6.))
        .border_t_1()
        .border_color(theme::border_subtle())
        .child(
            div()
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .child(
                    div()
                        .flex_none()
                        .ty(Type::Mono)
                        .text_color(theme::text())
                        .child(v.version.clone()),
                )
                .child(ui::badge(word, tone))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .ty(Type::Caption)
                        .text_color(theme::text_faint())
                        .children(v.at.as_ref().and_then(stamp_words)),
                )
                .child(
                    ui::button_with(
                        SharedString::from(format!("widget-commit-{}-{}", key.0, key.1)),
                        Some("link-square02"),
                        short,
                        ButtonKind::Ghost,
                        true,
                    )
                    .tooltip(ui::tip_text("Open this commit on GitHub"))
                    .on_click(move |_, _, cx| cx.open_url(&commit)),
                ),
        )
        .children(reason.map(|r| {
            div()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(match v.state {
                    WidgetReview::Rejected => format!("Why it was rejected: {r}"),
                    WidgetReview::Pulled => format!("Why it was pulled: {r}"),
                    _ => r,
                })
        }))
}

/// "today", "3 days ago", or the date the service wrote.
fn stamp_words(at: &Stamp) -> Option<String> {
    let Some(secs) = at.seconds() else {
        let Stamp::Text(t) = at else { return None };
        // An ISO date reads well enough by its day.
        return Some(t.get(..10).unwrap_or(t).to_string());
    };
    let then = SystemTime::UNIX_EPOCH + Duration::from_secs(secs);
    let days = SystemTime::now().duration_since(then).ok()?.as_secs() / 86_400;
    Some(match days {
        0 => "today".into(),
        1 => "yesterday".into(),
        2..=59 => format!("{days} days ago"),
        _ => format!("{} months ago", days / 30),
    })
}

/// A path under the home folder as `~/…`.
fn short_path(p: &Path) -> String {
    super::short_path(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"
[widget]
id = "ana/uptime"
name = "Uptime"
about = "Whether the site answers"
version = "0.1.0"
license = "MIT"
blocks = 1
sizes = ["wide", "small"]
every = "60s"

[[needs.net]]
host = "status.example.com"
why = "The status page of your site"
every = "60s"
"#;

    const SCRIPT: &str = r#"
fn refresh(state) { state }
fn view(state, size) {
    list(state.checks.map(|c| #{ dot: "success", title: c.name, detail: c.state, time: c.at }))
}
"#;

    const SAMPLE: &str = r#"{"checks":[{"name":"example.com","state":"Up","at":"1m"}]}"#;

    fn files() -> Files {
        let mut f = Files::new();
        f.insert("widget.toml".into(), MANIFEST.as_bytes().to_vec());
        f.insert("main.rhai".into(), SCRIPT.as_bytes().to_vec());
        f.insert("sample.json".into(), SAMPLE.as_bytes().to_vec());
        f
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "arakun-widget-publish-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_good_widget_passes_with_its_preview_and_needs() {
        let c = check(&files(), Some("v0.1.0")).unwrap();
        assert_eq!(c.manifest.widget.id, "ana/uptime");
        assert_eq!(c.size, "wide");
        assert!(matches!(&c.preview, Block::List(rows) if rows[0].title == "example.com"));
        assert_eq!(
            c.manifest.needs.lines()[0].1,
            "The status page of your site"
        );
        assert!(c.bytes > 0 && c.bytes < manifest::MAX_FILES);
        // No tag yet: a folder checked before it is tagged.
        assert!(check(&files(), None).is_ok());
    }

    #[test]
    fn a_bad_widget_says_what_is_wrong() {
        let err = |f: Files, tag: Option<&str>| check(&f, tag).unwrap_err();
        assert!(err(files(), Some("v0.2.0")).contains("v0.1.0"));

        let mut missing = files();
        missing.remove("sample.json");
        assert!(err(missing, None).contains("sample.json"));

        let mut extra = files();
        extra.insert("run.sh".into(), b"rm -rf /".to_vec());
        assert!(err(extra, None).contains("run.sh"));

        let mut big = files();
        big.insert("README.md".into(), vec![b'x'; manifest::MAX_FILES]);
        assert!(err(big, None).contains("512 KB"));

        let mut not_semver = files();
        not_semver.insert(
            "widget.toml".into(),
            MANIFEST.replace("0.1.0", "1.0").into_bytes(),
        );
        assert!(err(not_semver, None).contains("semver"));

        // The sample must draw in every size it names.
        let mut broken = files();
        broken.insert("sample.json".into(), br#"{"checks":7}"#.to_vec());
        assert!(check(&broken, None).is_err());
    }

    #[test]
    fn a_folder_is_checked_like_a_tag() {
        let dir = temp("folder");
        for (name, bytes) in files() {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
        let origin = Origin::Folder {
            dir: dir.clone(),
            tag: Some("v0.1.0".into()),
        };
        assert!(check_origin(&origin).is_ok());
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        let found = check_origin(&origin);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(found.unwrap_err().contains("notes.txt"));
    }

    #[test]
    fn a_repository_is_taken_as_typed() {
        let want = Ok("https://github.com/ana/uptime".to_string());
        for typed in [
            "https://github.com/ana/uptime",
            " https://github.com/ana/uptime/ ",
            "https://github.com/ana/uptime.git",
            "github.com/ana/uptime",
            "ana/uptime",
        ] {
            assert_eq!(repository(typed), want, "{typed}");
        }
        assert!(repository("").is_err());
        assert!(repository("https://gitlab.com/ana/uptime").is_err());
        assert!(repository("ana").is_err());
        assert!(repository("ana/uptime/tree/main").is_err());
    }

    #[test]
    fn sizes_and_states_read_in_words() {
        assert_eq!(
            sizes_in_words(&["wide".into(), "small".into(), "tab".into()]),
            "a wide card, a small card and its own tab"
        );
        assert_eq!(sizes_in_words(&["bar".into()]), "a bar");
        assert_eq!(review_badge(WidgetReview::NotVerified).0, "Not verified");
        assert_eq!(review_badge(WidgetReview::Rejected).1, Tone::Danger);
        assert_eq!(
            stamp_words(&Stamp::Text("2026-11-20T10:00:00Z".into())).as_deref(),
            Some("2026-11-20")
        );
    }
}
