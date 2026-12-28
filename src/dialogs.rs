//! "New environment" and "Delete environment" dialogs.

pub mod clean_up;

use crate::ui::{Type, Typography as _};
use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};

use crate::agent::AgentKind;
use crate::env_name;
use crate::git;
use crate::input::{InputEvent, TextInput};
use crate::model::{pretty_path, workspaces_root, worktree_path};
use crate::t;
use crate::theme;
use crate::ui::{self, ButtonKind, icon};

pub enum DialogEvent {
    /// `auto_name`: the branch kept the random name the dialog filled in.
    Created {
        path: PathBuf,
        branch: String,
        auto_name: bool,
    },
    /// The worktree is to be made on a paired server (`shell::servers`):
    /// its id, a folder of the repository there, and the new branch.
    CreateOnServer {
        server: String,
        from: String,
        branch: String,
        auto_name: bool,
    },
    Deleted(PathBuf),
    /// A server's environment is to be deleted there (`shell::servers`); the
    /// dialog waits, busy, for the server's answer.
    DeleteOnServer {
        delete_branch: bool,
    },
    /// A project command (setup script, check) was saved; None clears it.
    Command(Option<String>),
    Dismissed,
}

// ---------------------------------------------------------------------------

/// Where a new environment can be made: this computer, or a paired server
/// with the repository.
#[derive(Clone)]
pub struct Machine {
    /// The server's id and a folder of the repository there; None for this computer.
    pub server: Option<(String, String)>,
    pub label: SharedString,
    /// The repository's folder name on the server, which names the folder
    /// new worktrees go in there. None for this computer, or when not known.
    pub folder: Option<SharedString>,
}

pub struct CreateEnvDialog {
    repo: PathBuf,
    project: SharedString,
    /// Project setup script, shown so the user knows it will run.
    setup: Option<String>,
    input: Entity<TextInput>,
    /// The random name filled in; a branch created with it gets renamed after
    /// the first prompt.
    suggested: String,
    /// Who renames a branch that keeps `suggested`; None when naming is off.
    namer: Option<AgentKind>,
    branches: git::Branches,
    /// What the project's known environments use, and the branches once read.
    used: env_name::Used,
    /// The local branches are read. Until then a random name could match one, which
    /// would be checked out and later renamed.
    branches_loaded: bool,
    /// None = the project's base branch on origin, fetched (`git::new_env_base`).
    /// Some("HEAD") = the local current commit.
    base: Option<String>,
    /// The project's base branch; None for origin's default branch.
    start: Option<String>,
    base_open: bool,
    busy: bool,
    error: Option<SharedString>,
    /// The machines to pick from, and the one picked.
    machines: Vec<Machine>,
    machine: usize,
    _sub: Subscription,
}

impl EventEmitter<DialogEvent> for CreateEnvDialog {}

impl CreateEnvDialog {
    pub fn new(
        repo: PathBuf,
        project: SharedString,
        setup: Option<String>,
        start: Option<String>,
        used: env_name::Used,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let suggested = env_name::random(|n| used.is_taken(n) || folder_taken(&project, n));
        // Selected, so typing a name of your own replaces it.
        let input = cx.new(|cx| {
            let mut i = TextInput::new("feature/my-task", cx).mono();
            i.set_text(suggested.clone(), cx);
            i.select_all_text(cx);
            i
        });
        let sub = cx.subscribe_in(&input, window, |this: &mut Self, _, ev, _, cx| match ev {
            InputEvent::Submit => this.submit(cx),
            InputEvent::Cancel => {
                if this.base_open {
                    this.base_open = false;
                    cx.notify();
                } else if this.dismissable() {
                    cx.emit(DialogEvent::Dismissed);
                }
            }
            InputEvent::Changed => {
                // A new suggestion arrives with the error that explains it; typing clears it.
                if this.name(cx) != this.suggested {
                    this.error = None;
                }
                cx.notify();
            }
            _ => {}
        });
        window.focus(&input.focus_handle(cx), cx);
        let r = repo.clone();
        cx.spawn(async move |this, cx| {
            let branches = cx
                .background_spawn(crate::guard::task_or_default(async move {
                    git::branches(&r).unwrap_or_default()
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.used.add_branches(&branches.local);
                this.used.add_remote_branches(&branches.remote);
                this.branches = branches;
                this.branches_loaded = true;
                let untouched = this.name(cx) == this.suggested;
                if untouched && this.used.is_taken(&this.suggested) {
                    let project = this.project.clone();
                    let used = &this.used;
                    this.suggested =
                        env_name::random(|n| used.is_taken(n) || folder_taken(&project, n));
                    let name = this.suggested.clone();
                    this.input.update(cx, |i, cx| {
                        i.set_text(name, cx);
                        i.select_all_text(cx);
                    });
                }
                cx.notify();
            });
        })
        .detach();
        Self {
            repo,
            project,
            setup,
            input,
            suggested,
            namer: {
                // A new environment's sessions start on the agent picked last.
                let namer = env_name::namer();
                namer
                    .pick(crate::model::default_agent())
                    .map(|(agent, _)| agent)
                    .filter(|a| namer.choice.agent().is_some() || env_name::installed(*a))
            },
            branches: git::Branches::default(),
            used,
            branches_loaded: false,
            base: None,
            start,
            base_open: false,
            busy: false,
            error: None,
            machines: vec![Machine {
                server: None,
                label: t!("dialog-env-this-computer"),
                folder: None,
            }],
            machine: 0,
            _sub: sub,
        }
    }

    /// Offers these machines, with `pick` chosen.
    pub fn with_machines(mut self, machines: Vec<Machine>, pick: usize) -> Self {
        if !machines.is_empty() {
            self.machine = pick.min(machines.len() - 1);
            self.machines = machines;
        }
        self
    }

    /// The server did not make the environment: why, and the name stays to fix.
    pub fn failed(&mut self, why: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(why.into());
        cx.notify();
    }

    /// Whether it can go now: not while a worktree is made here, but while a
    /// server makes one, whose answer the island says once it is gone.
    fn dismissable(&self) -> bool {
        !self.busy || self.on_server().is_some()
    }

    /// The server picked, when it is not this computer.
    fn on_server(&self) -> Option<&Machine> {
        self.machines
            .get(self.machine)
            .filter(|m| m.server.is_some())
    }

    fn name(&self, cx: &App) -> String {
        self.input.read(cx).text().trim().to_string()
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let name = self.name(cx);
        if self.busy || name.is_empty() {
            return;
        }
        // On a server, the server makes it; git there checks the name. This
        // computer's branches have nothing to say about it.
        if let Some((server, from)) = self.on_server().and_then(|m| m.server.clone()) {
            if name.contains(char::is_whitespace) {
                self.error = Some(t!("dialog-env-branch-invalid", name = &name));
                cx.notify();
                return;
            }
            // Open until the server answers, so a name it turns down can be fixed.
            self.busy = true;
            self.error = None;
            cx.notify();
            cx.emit(DialogEvent::CreateOnServer {
                server,
                from,
                auto_name: name == self.suggested,
                branch: name,
            });
            return;
        }
        if !self.branches_loaded {
            return;
        }
        if name.contains(char::is_whitespace) || !git::branch_name_ok(&self.repo, &name) {
            self.error = Some(t!("dialog-env-branch-invalid", name = &name));
            cx.notify();
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let repo = self.repo.clone();
        let path = worktree_path(&self.project, &name);
        let base = self.base.clone();
        let start = self.start.clone();
        // An existing branch is the user's, whatever it is called.
        let auto_name = name == self.suggested && !self.branches.local.contains(&name);
        cx.spawn(async move |this, cx| {
            let target = path.clone();
            let branch = name.clone();
            // The branch list can be stale or empty (a failed read): git decides.
            let result = cx
                .background_spawn(crate::guard::task(async move {
                    let base = base.or_else(|| git::new_env_base(&repo, start.as_deref()));
                    git::add_worktree(&repo, &target, &name, base.as_deref(), auto_name)
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(()) => cx.emit(DialogEvent::Created {
                        path,
                        branch,
                        auto_name,
                    }),
                    Err(e) if auto_name => {
                        // Someone made a branch with the random name since: offer another.
                        let project = this.project.clone();
                        let used = &this.used;
                        let taken = branch.clone();
                        this.suggested = env_name::random(|n| {
                            n == taken || used.is_taken(n) || folder_taken(&project, n)
                        });
                        let next = this.suggested.clone();
                        this.input.update(cx, |i, cx| {
                            i.set_text(next, cx);
                            i.select_all_text(cx);
                        });
                        this.error = Some(t!("dialog-env-name-taken", error = e.to_string()));
                        cx.notify();
                    }
                    Err(e) => {
                        this.error = Some(e.to_string().into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn base_label(&self) -> SharedString {
        match self.base.as_deref() {
            None => self.default_base_label(),
            Some("HEAD") => self.base_label_for_head(),
            Some(b) => b.to_string().into(),
        }
    }

    /// What the default starts from: the project's base branch, else origin's
    /// default branch, which the branch list has as origin/HEAD once it was fetched.
    fn default_base_label(&self) -> SharedString {
        let branch = match self.start.as_deref().map(git::base_branch_name) {
            Some(b) if !b.is_empty() => b.to_string(),
            _ => match &self.branches.origin_head {
                Some(b) => b.clone(),
                None => return t!("dialog-env-base-default"),
            },
        };
        t!("dialog-env-base-latest", branch = branch)
    }
}

impl Focusable for CreateEnvDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

/// A random name is taken when its worktree folder exists, in the flat layout
/// (`env-brave-otter`) or the nested one (`env/brave-otter`): the new one would get
/// a `-2` folder that no longer matches it.
pub(crate) fn folder_taken(project: &str, name: &str) -> bool {
    let dir = workspaces_root().join(project);
    dir.join(name.replace('/', "-")).exists() || dir.join(name).exists()
}

/// What the project's environments use: each one's branch, and the folder of the
/// local ones, which a renamed environment keeps under its old name. Servers'
/// environments are in the list too, with their branch.
pub(crate) fn used_by(project: &crate::model::Project) -> env_name::Used {
    used_by_others(project, std::path::Path::new(""))
}

/// [`used_by`], without the environment at `path`.
pub(crate) fn used_by_others(
    project: &crate::model::Project,
    path: &std::path::Path,
) -> env_name::Used {
    let dir = workspaces_root().join(project.name.as_ref());
    let mut used = env_name::Used::default();
    for e in project.environments.iter().filter(|e| e.path != path) {
        let folder = e.remote.is_none().then_some(e.path.as_path());
        used.add_environment(&e.branch, folder, &dir);
    }
    used
}

fn field_label(text: SharedString) -> impl IntoElement {
    div()
        .ty(Type::Caption)
        .text_color(theme::text_muted())
        .child(text)
}

/// `text` with `part` in it set apart, for a name inside a translated sentence.
/// One run of text, so a long translation wraps like a sentence instead of
/// moving the words after the name onto a line of their own.
fn with_strong(text: SharedString, part: &str) -> gpui::AnyElement {
    let Some(at) = text.find(part).filter(|_| !part.is_empty()) else {
        return div().child(text).into_any_element();
    };
    let strong = gpui::HighlightStyle {
        font_weight: Some(FontWeight::MEDIUM),
        color: Some(theme::content()),
        ..Default::default()
    };
    div()
        .child(gpui::StyledText::new(text).with_highlights([(at..at + part.len(), strong)]))
        .into_any_element()
}

fn field_box() -> gpui::Div {
    ui::field()
}

impl Render for CreateEnvDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.name(cx);
        let server = self.on_server().map(|m| m.label.clone());
        // A server makes a new branch, and refuses a name taken there: this
        // computer's branches say nothing of it.
        let existing = server.is_none() && self.branches.local.contains(&name);
        let namer = (name == self.suggested && !existing)
            .then_some(self.namer)
            .flatten();
        let folder = self.on_server().and_then(|m| m.folder.clone());
        let target = (!name.is_empty()).then(|| match (&server, &folder) {
            // The server's home, not this one's, and its repository's name there.
            (Some(m), Some(f)) => t!(
                "dialog-env-target-server-path",
                path = format!("~/arakun-workspaces/{f}/{name}"),
                machine = &**m
            ),
            (Some(m), None) => t!("dialog-env-target-server", machine = &**m),
            (None, _) => t!(
                "dialog-env-target",
                path = pretty_path(&worktree_path(&self.project, &name))
            ),
        });
        let ready = !name.is_empty() && !self.busy && (self.branches_loaded || server.is_some());
        let machines = (self.machines.len() > 1).then(|| {
            self.machines
                .iter()
                .enumerate()
                .fold(ui::segmented(), |track, (i, m)| {
                    let leading = if m.server.is_some() {
                        "computer"
                    } else {
                        "home01"
                    };
                    track.child(
                        ui::segment(
                            ("env-machine", i),
                            Some(leading),
                            m.label.clone(),
                            i == self.machine,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            // The request under way is for the machine it was sent to.
                            if this.busy {
                                return;
                            }
                            this.machine = i;
                            this.base_open = false;
                            this.error = None;
                            cx.notify();
                        })),
                    )
                })
        });

        let base_picker = div()
            .relative()
            .child(
                field_box()
                    .id("env-base")
                    .cursor_pointer()
                    .when(existing, |d| d.opacity(0.5))
                    .hover(|s| s.border_color(theme::border_strong()))
                    .child(icon("git-branch", 14.).text_color(theme::text_subtle()))
                    .child(div().flex_1().min_w_0().truncate().child(self.base_label()))
                    .child(icon("unfold-more", 14.).text_color(theme::text_subtle()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.base_open = !this.base_open;
                        cx.notify();
                    })),
            )
            .when(self.base_open, |d| {
                let mut options: Vec<(Option<String>, SharedString)> =
                    vec![(None, self.default_base_label())];
                // Detached, the default already is the current commit.
                if self.branches.current.is_some() {
                    options.push((Some("HEAD".into()), self.base_label_for_head()));
                }
                options.extend(
                    self.branches
                        .local
                        .iter()
                        .chain(self.branches.remote.iter())
                        .map(|b| (Some(b.clone()), SharedString::from(b.clone()))),
                );
                d.child(
                    div()
                        .id("env-base-menu")
                        .absolute()
                        .top(px(40.))
                        .left_0()
                        .right_0()
                        .max_h(px(220.))
                        .overflow_y_scroll()
                        .occlude()
                        .p(crate::ui::sp(4.))
                        .rounded(crate::ui::rad(ui::RADIUS_XL))
                        .border_1()
                        .border_color(theme::border())
                        .bg(theme::dialog())
                        .shadow_xl()
                        .children(options.into_iter().enumerate().map(|(i, (value, label))| {
                            let chosen = value == self.base;
                            div()
                                .id(("env-base-opt", i))
                                .flex()
                                .items_center()
                                .gap(crate::ui::sp(8.))
                                .h(px(ui::MENU_ROW_H))
                                .px(crate::ui::sp(8.))
                                .rounded(crate::ui::rad(ui::RADIUS))
                                .ty(Type::Mono)
                                .font_family(theme::FONT_MONO)
                                .cursor_pointer()
                                .when(chosen, |d| d.bg(theme::fill_selected()))
                                .hover(|s| s.bg(theme::selection_hover()))
                                .child(div().flex_1().min_w_0().truncate().child(label))
                                .when(chosen, |d| {
                                    d.child(icon("tick02", 12.).text_color(theme::text_muted()))
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.base = value.clone();
                                    this.base_open = false;
                                    cx.notify();
                                }))
                        }))
                        .map(|d| {
                            ui::motion::enter(
                                d,
                                "env-base-menu-in",
                                ui::motion::From::Above,
                                4.,
                                ui::motion::FAST,
                            )
                        }),
                )
            });

        ui::modal_panel("create-env", 420., t!("dialog-env-new-title"))
            .child(ui::modal_header(
                t!("dialog-env-new-title"),
                None,
                ui::close_button("create-env-close").on_click(cx.listener(|this, _, _, cx| {
                    if this.dismissable() {
                        cx.emit(DialogEvent::Dismissed)
                    }
                })),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(16.))
                    .p(crate::ui::sp(16.))
                    .child(
                        div()
                            .ty(Type::Caption)
                            .line_height(px(18.))
                            .text_color(theme::text_subtle())
                            .child(t!("dialog-env-new-about", project = &*self.project)),
                    )
                    .when_some(machines, |d, track| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(crate::ui::sp(6.))
                                .child(field_label(t!("dialog-env-machine")))
                                .child(div().flex().child(track)),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(crate::ui::sp(6.))
                            .child(field_label(t!("dialog-env-branch")))
                            .child(field_box().child(self.input.clone()))
                            .when(existing, |d| {
                                d.child(
                                    div()
                                        .ty(Type::Caption)
                                        .text_color(theme::text_subtle())
                                        .child(t!("dialog-env-branch-exists")),
                                )
                            })
                            .when_some(namer, |d, agent| {
                                d.child(
                                    div()
                                        .ty(Type::Caption)
                                        .text_color(theme::text_subtle())
                                        .child(t!(
                                            "dialog-env-branch-placeholder",
                                            agent = agent.label()
                                        )),
                                )
                            }),
                    )
                    // A server starts from its own checkout's commit: the
                    // branches listed are this computer's.
                    .when(server.is_none(), |d| {
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(crate::ui::sp(6.))
                                .child(field_label(t!("dialog-env-start-from")))
                                .child(base_picker),
                        )
                    })
                    .when_some(target, |d, t| {
                        d.child(
                            div()
                                .ty(Type::Caption)
                                .text_color(theme::text_faint())
                                .font_family(theme::FONT_MONO)
                                .child(t),
                        )
                    })
                    .when(self.setup.is_some() && server.is_some(), |d| {
                        d.child(
                            div()
                                .ty(Type::Caption)
                                .text_color(theme::text_subtle())
                                .child(t!("dialog-env-setup-here-only")),
                        )
                    })
                    .when_some(self.setup.clone().filter(|_| server.is_none()), |d, s| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(crate::ui::sp(6.))
                                .ty(Type::Caption)
                                .text_color(theme::text_subtle())
                                .child(
                                    icon("computer-terminal01", 12.)
                                        .text_color(theme::text_faint()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(theme::FONT_MONO)
                                        .child(t!("dialog-env-setup-will-run", script = s)),
                                ),
                        )
                    })
                    .when_some(self.error.clone(), |d, e| {
                        d.child(div().ty(Type::Label).text_color(theme::error()).child(e))
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(crate::ui::sp(8.))
                            .child(
                                ui::button(
                                    "create-env-cancel",
                                    t!("dialog-cancel"),
                                    ButtonKind::Ghost,
                                    self.dismissable(),
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if this.dismissable() {
                                            cx.emit(DialogEvent::Dismissed)
                                        }
                                    },
                                )),
                            )
                            .child(
                                ui::button(
                                    "create-env-submit",
                                    if self.busy {
                                        t!("dialog-env-creating")
                                    } else {
                                        t!("dialog-env-create")
                                    },
                                    ButtonKind::Primary,
                                    ready,
                                )
                                .when(self.busy, |d| {
                                    d.child(ui::spinner(12., theme::background()))
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                            ),
                    ),
            )
    }
}

impl CreateEnvDialog {
    fn base_label_for_head(&self) -> SharedString {
        match &self.branches.current {
            Some(c) => t!("dialog-env-base-head-of", commit = c),
            None => t!("dialog-env-base-head"),
        }
    }
}

// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------

/// One shell command of a project, such as its setup script or its check.
pub struct CommandDialog {
    title: SharedString,
    about: SharedString,
    input: Entity<TextInput>,
    _sub: Subscription,
}

impl EventEmitter<DialogEvent> for CommandDialog {}

impl CommandDialog {
    /// The project's setup script, run in a terminal when an environment is created.
    pub fn setup(current: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(
            t!("dialog-setup-title"),
            t!("dialog-setup-about"),
            // l10n: a shell command, the same in every language.
            "npm install && cp .env.example .env",
            current,
            window,
            cx,
        )
    }

    /// The project's check, run after agent turns that edit files.
    pub fn check(current: Option<&str>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(
            t!("dialog-check-title"),
            t!("dialog-check-about"),
            // l10n: a shell command, the same in every language.
            "cargo test",
            current,
            window,
            cx,
        )
    }

    fn new(
        title: SharedString,
        about: SharedString,
        placeholder: &'static str,
        current: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new(placeholder, cx).mono());
        if let Some(current) = current
            && !current.is_empty()
        {
            input.update(cx, |i, cx| i.set_text(current, cx));
        }
        let sub = cx.subscribe_in(&input, window, |this: &mut Self, _, ev, _, cx| match ev {
            InputEvent::Submit => {
                let text = this.input.read(cx).text().trim().to_string();
                cx.emit(DialogEvent::Command((!text.is_empty()).then_some(text)));
            }
            InputEvent::Cancel => cx.emit(DialogEvent::Dismissed),
            _ => {}
        });
        window.focus(&input.focus_handle(cx), cx);
        Self {
            title,
            about,
            input,
            _sub: sub,
        }
    }
}

impl Focusable for CommandDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for CommandDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        ui::modal_panel("setup-script", 420., self.title.clone())
            .child(ui::modal_header(
                self.title.clone(),
                None,
                ui::close_button("setup-close")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Dismissed))),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(16.))
                    .p(crate::ui::sp(16.))
                    .child(
                        div()
                            .ty(Type::Caption)
                            .line_height(px(18.))
                            .text_color(theme::text_subtle())
                            .child(self.about.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(crate::ui::sp(6.))
                            .child(field_label(t!("dialog-command")))
                            .child(field_box().child(self.input.clone())),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(crate::ui::sp(8.))
                            .child(
                                ui::button(
                                    "setup-cancel",
                                    t!("dialog-cancel"),
                                    ButtonKind::Ghost,
                                    true,
                                )
                                .on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(DialogEvent::Dismissed)),
                                ),
                            )
                            .child(
                                ui::button(
                                    "setup-save",
                                    t!("dialog-save"),
                                    ButtonKind::Primary,
                                    true,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let text = this.input.read(cx).text().trim().to_string();
                                        cx.emit(DialogEvent::Command(
                                            (!text.is_empty()).then_some(text),
                                        ));
                                    },
                                )),
                            ),
                    ),
            )
    }
}

// ---------------------------------------------------------------------------

pub struct DeleteEnvDialog {
    repo: PathBuf,
    path: PathBuf,
    branch: Option<String>,
    dirty: usize,
    unpushed: Option<u32>,
    /// Commits no remote has, on a branch that was never pushed.
    local_only: Option<u32>,
    delete_branch: bool,
    busy: bool,
    error: Option<SharedString>,
    /// The server a remote environment is on; `path` is then its folder there.
    machine: Option<SharedString>,
    focus: FocusHandle,
}

impl EventEmitter<DialogEvent> for DeleteEnvDialog {}

impl DeleteEnvDialog {
    pub fn new(
        repo: PathBuf,
        path: PathBuf,
        branch: Option<String>,
        dirty: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let p = path.clone();
        cx.spawn(async move |this, cx| {
            let counts = cx
                .background_spawn(crate::guard::task(async move {
                    (git::unpushed(&p), git::local_only(&p))
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.unpushed = counts.0;
                this.local_only = counts.1;
                cx.notify();
            });
        })
        .detach();
        Self {
            repo,
            path,
            branch,
            dirty,
            unpushed: None,
            local_only: None,
            delete_branch: false,
            busy: false,
            error: None,
            machine: None,
            focus,
        }
    }

    /// The deletion is running; whoever opened it waits for its event.
    pub fn busy(&self) -> bool {
        self.busy
    }

    /// For the folder `place` on the server `machine`. What is uncommitted or
    /// unpushed there is not known here, so the dialog does not count it.
    pub fn remote(
        place: PathBuf,
        branch: Option<String>,
        machine: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            repo: PathBuf::new(),
            path: place,
            branch,
            dirty: 0,
            unpushed: None,
            local_only: None,
            delete_branch: false,
            busy: false,
            error: None,
            machine: Some(machine),
            focus,
        }
    }

    /// The server did not delete it: why, and the dialog can try again.
    pub fn failed(&mut self, error: String, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(error.into());
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        if self.machine.is_some() {
            cx.emit(DialogEvent::DeleteOnServer {
                delete_branch: self.delete_branch,
            });
            return;
        }
        let repo = self.repo.clone();
        let path = self.path.clone();
        let branch = self.delete_branch.then(|| self.branch.clone()).flatten();
        cx.spawn(async move |this, cx| {
            let p = path.clone();
            let result = cx
                .background_spawn(crate::guard::task(async move {
                    git::remove_worktree(&repo, &p, branch.as_deref())
                }))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(()) => cx.emit(DialogEvent::Deleted(path)),
                    Err(e) => {
                        this.error = Some(e.to_string().into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}

impl Focusable for DeleteEnvDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn consequence(icon_name: &str, color: gpui::Hsla, text: impl IntoElement) -> impl IntoElement {
    div()
        .flex()
        .items_start()
        .gap(crate::ui::sp(10.))
        .child(
            div()
                .pt(crate::ui::sp(2.))
                .child(icon(icon_name, 14.).text_color(color)),
        )
        .child(div().flex_1().min_w_0().child(text))
}

impl Render for DeleteEnvDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = theme::mix(0.35);
        let warn: gpui::Hsla = theme::warn().into();
        let branch = self.branch.clone();
        let mut list = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .mt(px(10.))
            .pt(crate::ui::sp(10.))
            .border_t_1()
            .border_color(theme::border())
            .ty(Type::Caption)
            .text_color(theme::text_muted());
        if self.dirty > 0 {
            list = list.child(consequence(
                "file-diff",
                warn,
                t!("dialog-env-delete-uncommitted", count = self.dirty),
            ));
        }
        list = list.child(consequence(
            "git-branch",
            if self.delete_branch {
                theme::error().into()
            } else {
                muted
            },
            match (&branch, self.delete_branch) {
                (Some(b), false) => with_strong(t!("dialog-env-delete-branch-kept", branch = b), b),
                (Some(b), true) => {
                    with_strong(t!("dialog-env-delete-branch-deleted", branch = b), b)
                }
                (None, _) => div()
                    .child(t!("dialog-env-delete-detached-kept"))
                    .into_any_element(),
            },
        ));
        if let Some(n) = self.unpushed.filter(|n| *n > 0) {
            list = list.child(consequence(
                "cloud-upload",
                if self.delete_branch { warn } else { muted },
                if self.delete_branch {
                    t!("dialog-env-delete-unpushed-lost", count = n)
                } else {
                    t!("dialog-env-delete-unpushed-kept", count = n)
                },
            ));
        }
        // A branch that never reached a remote has no upstream, so `unpushed`
        // says nothing; count what only exists here instead.
        if self.delete_branch
            && let Some(n) = self.local_only
        {
            list = list.child(consequence(
                "git-commit",
                warn,
                t!("dialog-env-delete-local-only", count = n),
            ));
        }

        let switch_on = self.delete_branch;
        ui::modal_panel("delete-env", 420., t!("dialog-env-delete-title"))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" if !this.busy => cx.emit(DialogEvent::Dismissed),
                    "enter" => this.submit(cx),
                    _ => {}
                }
            }))
            .child(ui::modal_header(
                t!("dialog-env-delete-title"),
                None,
                ui::close_button("delete-env-close").on_click(cx.listener(|this, _, _, cx| {
                    if !this.busy {
                        cx.emit(DialogEvent::Dismissed)
                    }
                })),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(16.))
                    .p(crate::ui::sp(16.))
                    .ty(Type::Body)
                    .line_height(px(19.))
                    .child(
                        div()
                            .text_color(theme::text_muted())
                            .child(match &self.machine {
                                Some(m) => t!("dialog-env-delete-body-server", machine = &**m),
                                None => t!("dialog-env-delete-body"),
                            }),
                    )
                    .child(
                        div()
                            .p(crate::ui::sp(12.))
                            .rounded(crate::ui::rad(12.))
                            .border_1()
                            .border_color(theme::border())
                            .bg(theme::fill_hover())
                            .child(
                                div()
                                    .flex()
                                    .items_start()
                                    .gap(crate::ui::sp(10.))
                                    .ty(Type::Caption)
                                    .text_color(theme::text_subtle())
                                    .child(
                                        div()
                                            .pt(crate::ui::sp(2.))
                                            .child(icon("folder01", 14.).text_color(muted)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_family(theme::FONT_MONO)
                                            // `~` here is not the server's home.
                                            .child(match &self.machine {
                                                Some(m) => format!("{m}: {}", self.path.display()),
                                                None => pretty_path(&self.path),
                                            }),
                                    ),
                            )
                            .child(list),
                    )
                    .when(branch.is_some(), |d| {
                        d.child(
                            div()
                                .id("delete-env-branch")
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(crate::ui::sp(12.))
                                .p(crate::ui::sp(12.))
                                .rounded(crate::ui::rad(12.))
                                .border_1()
                                .border_color(theme::border())
                                .cursor_pointer()
                                .child(
                                    div()
                                        .ty(Type::Body)
                                        .text_color(theme::text_muted())
                                        .child(t!("dialog-env-delete-branch-too")),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .w(px(36.))
                                        .h(px(20.))
                                        .rounded_full()
                                        .bg(if switch_on {
                                            theme::error().into()
                                        } else {
                                            theme::mix(0.2)
                                        })
                                        .child(
                                            div()
                                                .absolute()
                                                .top(px(2.))
                                                .left(px(if switch_on { 18. } else { 2. }))
                                                .size(px(16.))
                                                .rounded_full()
                                                .bg(gpui::white()),
                                        ),
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.busy {
                                        this.delete_branch = !this.delete_branch;
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .when_some(self.error.clone(), |d, e| {
                        d.child(div().ty(Type::Label).text_color(theme::error()).child(e))
                    })
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(crate::ui::sp(8.))
                            .child(
                                ui::button(
                                    "delete-env-cancel",
                                    t!("dialog-cancel"),
                                    ButtonKind::Ghost,
                                    !self.busy,
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        if !this.busy {
                                            cx.emit(DialogEvent::Dismissed)
                                        }
                                    },
                                )),
                            )
                            .child(
                                ui::button(
                                    "delete-env-submit",
                                    if self.busy {
                                        t!("dialog-env-deleting")
                                    } else {
                                        t!("dialog-env-delete")
                                    },
                                    ButtonKind::Danger,
                                    !self.busy,
                                )
                                .when(self.busy, |d| {
                                    d.child(ui::spinner(12., theme::error().into()))
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                            ),
                    ),
            )
    }
}
