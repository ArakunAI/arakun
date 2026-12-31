//! Where a bot works: the repositories picked, shown as the sidebar shows
//! their projects, and the list that adds one from the person's projects, from
//! GitHub, or from a link.

use super::super::bot_automation_form::read_repos;
use super::*;
use crate::clone_source::{clone_parent, parse_clone_source};

/// Repositories of GitHub listed at once; typing finds the rest.
const GITHUB_SHOWN: usize = 30;

/// A project of the person's that is on GitHub, as the sidebar shows it.
#[derive(Clone)]
pub(super) struct Known {
    pub repo: Repo,
    pub name: SharedString,
    pub image: Option<PathBuf>,
    pub bits: u64,
    pub color: u32,
}

/// The person's repositories on GitHub.
pub(super) enum OnGitHub {
    Unread,
    Reading,
    /// `owner/name`, the last pushed first.
    Read(Vec<String>),
    /// Why GitHub can't be read.
    Failed(String),
}

/// One repository the list offers.
#[derive(Clone, Debug, PartialEq)]
enum Offer {
    /// Its place among the known.
    Mine(usize),
    OnGitHub(String),
    /// What is typed is one by itself.
    Typed(String),
}

/// The `owner/name` of a link or of what is typed.
fn as_repo(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some(source) = parse_clone_source(text) {
        return source.on_github.then(|| source.label.to_string());
    }
    match read_repos(text).ok()?.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// What the list offers for `query`, without the repositories in `picked`.
fn offers(query: &str, known: &[Known], github: &[String], picked: &[Repo]) -> Vec<Offer> {
    let is_picked = |name: &str| picked.iter().any(|r| r.name.eq_ignore_ascii_case(name));
    let typed = as_repo(query);
    // A link is looked for by the repository it names.
    let want = typed
        .clone()
        .unwrap_or_else(|| query.trim().to_string())
        .to_lowercase();
    let mut out: Vec<Offer> = Vec::new();
    for (i, k) in known.iter().enumerate() {
        let seen = known[..i]
            .iter()
            .any(|o| o.repo.name.eq_ignore_ascii_case(&k.repo.name));
        let found =
            k.repo.name.to_lowercase().contains(&want) || k.name.to_lowercase().contains(&want);
        if found && !seen && !is_picked(&k.repo.name) {
            out.push(Offer::Mine(i));
        }
    }
    let is_known = |name: &str| known.iter().any(|k| k.repo.name.eq_ignore_ascii_case(name));
    out.extend(
        github
            .iter()
            .filter(|n| n.to_lowercase().contains(&want) && !is_known(n) && !is_picked(n))
            .take(GITHUB_SHOWN)
            .map(|n| Offer::OnGitHub(n.clone())),
    );
    if let Some(typed) = typed {
        let listed = is_known(&typed) || github.iter().any(|n| n.eq_ignore_ascii_case(&typed));
        if !listed && !is_picked(&typed) {
            out.push(Offer::Typed(typed));
        }
    }
    out
}

/// A repository's own name, without its owner.
fn short(name: &str) -> SharedString {
    name.rsplit('/').next().unwrap_or(name).to_string().into()
}

/// The icon in front of a repository: its project's, or GitHub's.
fn tile(known: Option<&Known>, side: f32) -> gpui::Div {
    let tile = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(side))
        .rounded(ui::rad(ui::RADIUS));
    match known {
        Some(k) => {
            let color: gpui::Hsla = gpui::rgb(k.color).into();
            tile.bg(color.opacity(0.14)).child(ui::project_badge(
                k.image.as_deref(),
                k.bits,
                (side / 16.).round().max(1.5),
                color,
            ))
        }
        None => tile
            .bg(theme::fill_raised())
            .child(icon("github", side * 0.45).text_color(theme::text_subtle())),
    }
}

impl BotForm {
    /// The person's projects on GitHub, as they were read.
    pub(super) fn set_known(&mut self, known: Vec<Known>, cx: &mut Context<Self>) {
        for r in self.repos.iter_mut().filter(|r| r.path.is_none()) {
            r.path = known
                .iter()
                .find(|k| k.repo.name.eq_ignore_ascii_case(&r.name))
                .and_then(|k| k.repo.path.clone());
        }
        self.known = known;
        cx.notify();
    }

    fn known(&self, name: &str) -> Option<&Known> {
        self.known
            .iter()
            .find(|k| k.repo.name.eq_ignore_ascii_case(name))
    }

    fn read_github(&mut self, cx: &mut Context<Self>) {
        if matches!(self.on_github, OnGitHub::Reading | OnGitHub::Read(_)) {
            return;
        }
        self.on_github = OnGitHub::Reading;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let read = cx
                .background_spawn(async { crate::github::bot_events::my_repos() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.on_github = match read {
                    Ok(list) => OnGitHub::Read(list),
                    Err(why) => OnGitHub::Failed(why),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn offers(&self, cx: &App) -> Vec<Offer> {
        let github: &[String] = match &self.on_github {
            OnGitHub::Read(list) => list,
            _ => &[],
        };
        offers(self.repo.read(cx).text(), &self.known, github, &self.repos)
    }

    pub(super) fn on_repo_input(
        &mut self,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let last = self.offers(cx).len().saturating_sub(1);
        match ev {
            InputEvent::Changed => self.cursor = 0,
            InputEvent::Down => self.cursor = (self.cursor + 1).min(last),
            InputEvent::Up => self.cursor = self.cursor.saturating_sub(1),
            InputEvent::Submit | InputEvent::SubmitAlt => {
                if let Some(offer) = self.offers(cx).get(self.cursor).cloned() {
                    self.add_repo(&offer, window, cx);
                }
            }
            InputEvent::Cancel => self.step_back(window, cx),
            InputEvent::Complete => window.focus_next(cx),
        }
        cx.notify();
    }

    fn open_adding(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.adding = !self.adding;
        if self.adding {
            self.cursor = 0;
            self.repo.update(cx, |i, cx| i.clear(cx));
            window.focus(&self.repo.focus_handle(cx), cx);
            self.read_github(cx);
        }
        cx.notify();
    }

    fn add_repo(&mut self, offer: &Offer, window: &mut Window, cx: &mut Context<Self>) {
        let repo = match offer {
            Offer::Mine(i) => self.known[*i].repo.clone(),
            Offer::OnGitHub(name) | Offer::Typed(name) => Repo {
                name: name.clone(),
                path: None,
            },
        };
        self.repos.push(repo);
        self.go(Page::In(Section::Repositories), window, cx);
    }

    /// Clones `name` next to the person's other repositories.
    fn clone_repo(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(source) = parse_clone_source(&format!("https://github.com/{name}")) else {
            return;
        };
        self.cloning = Some(name.to_string());
        self.error = None;
        cx.notify();
        let paths: Vec<PathBuf> = self
            .known
            .iter()
            .filter_map(|k| k.repo.path.clone())
            .collect();
        let name = name.to_string();
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_spawn(async move {
                    let home = crate::platform::home();
                    let into =
                        clone_parent(paths.iter().map(PathBuf::as_path), &home).join(&*source.name);
                    crate::picker::clone_or_reuse(&source, &into).map(|_| into)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.cloning = None;
                match done {
                    Ok(path) => {
                        let mine = this.repos.iter_mut();
                        for r in mine.filter(|r| r.name.eq_ignore_ascii_case(&name)) {
                            r.path = Some(path.clone());
                        }
                    }
                    Err(why) => {
                        let why = why.to_string();
                        this.error = Some(t!("bots-form-clone-failed", repo = name, why = why));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The list under Add, over the rest of the form.
    fn render_adding(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let offers = self.offers(cx);
        let mut list = div()
            .id("bot-form-offers")
            .flex()
            .flex_col()
            .max_h(px(280.))
            .overflow_y_scroll();
        let mut said = None;
        for (i, offer) in offers.iter().enumerate() {
            let (group, known, name) = match offer {
                Offer::Mine(at) => {
                    let k = &self.known[*at];
                    (t!("bots-form-repos-yours"), Some(k), k.repo.name.clone())
                }
                Offer::OnGitHub(name) => (t!("bots-form-repos-github"), None, name.clone()),
                Offer::Typed(name) => (t!("bots-form-repos-typed"), None, name.clone()),
            };
            if said.as_ref() != Some(&group) {
                list = list.child(quiet(group.clone()).px(ui::sp(8.)).py(ui::sp(6.)));
                said = Some(group);
            }
            let shown = known.map_or_else(|| short(&name), |k| k.name.clone());
            let offer = offer.clone();
            list = list.child(
                div()
                    .id(("bot-form-offer", i))
                    .map(|d| ui::labelled(d, gpui::Role::MenuItem, format!("{shown}, {name}")))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(ui::sp(8.))
                    .h(px(38.))
                    .px(ui::sp(8.))
                    .rounded(ui::rad(ui::RADIUS))
                    .cursor_pointer()
                    .when(i == self.cursor, |d| d.bg(theme::fill_selected()))
                    .hover(|d| d.bg(theme::fill_hover()))
                    .child(tile(known, 26.))
                    .child(
                        div()
                            .flex_none()
                            .max_w(px(160.))
                            .truncate()
                            .ty(Type::Body)
                            .child(shown),
                    )
                    .child(
                        quiet(name.into())
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_right(),
                    )
                    // action: none, adds it in this dialog.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.add_repo(&offer, window, cx);
                    })),
            );
        }
        let note = match &self.on_github {
            OnGitHub::Reading => Some(quiet(t!("bots-form-github-reading"))),
            OnGitHub::Failed(why) => Some(
                small(
                    t!("bots-form-github-failed", why = why.as_str()),
                    theme::error().into(),
                )
                .line_clamp(3),
            ),
            _ if offers.is_empty() => Some(quiet(t!("bots-form-repos-no-match"))),
            _ => None,
        };
        ui::menu_panel("bot-form-adding", 340.)
            .role(gpui::Role::Group)
            .aria_label(t!("bots-form-repo-add"))
            .p(ui::sp(6.))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.adding = false;
                cx.notify();
            }))
            .child(
                ui::field()
                    .child(icon("search01", 14.).text_color(theme::text_subtle()))
                    .child(div().flex_1().min_w_0().child(self.repo.clone())),
            )
            .child(list)
            .children(note.map(|n| n.px(ui::sp(8.)).py(ui::sp(6.))))
    }

    fn render_repo(&self, i: usize, r: &Repo, cx: &mut Context<Self>) -> gpui::Div {
        let known = self.known(&r.name);
        let shown = known.map_or_else(|| short(&r.name), |k| k.name.clone());
        let mut says = vec![r.name.clone()];
        let others = also_there(&self.others, &self.rows, &r.name);
        if !others.is_empty() {
            says.push(t!("bots-form-repo-also", bots = others.join(", ")).to_string());
        }
        if r.path.is_none() {
            says.push(t!("bots-form-repo-away").to_string());
        }
        let cloning = self.cloning.as_deref() == Some(r.name.as_str());
        let (clone, out) = (r.name.clone(), r.name.clone());
        div()
            .flex()
            .items_center()
            .gap(ui::sp(12.))
            .py(ui::sp(12.))
            .child(tile(known, 32.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .ty(Type::Body)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(shown),
                    )
                    .child(quiet(says.join(" · ").into()).truncate()),
            )
            .when(r.path.is_none(), |d| {
                d.child(
                    ui::button(
                        ("bot-form-clone", i),
                        if cloning {
                            t!("bots-form-cloning")
                        } else {
                            t!("bots-form-clone")
                        },
                        ButtonKind::Outline,
                        self.cloning.is_none(),
                    )
                    // action: none, clones it on this computer.
                    .on_click(cx.listener(move |this, _, _, cx| this.clone_repo(&clone, cx))),
                )
            })
            .child(
                ui::icon_button(
                    ("bot-form-repo-out", i),
                    "cancel01",
                    12.,
                    t!("bots-form-auto-remove", name = r.name.as_str()),
                )
                // action: none, takes it out in this dialog.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.repos.retain(|r| r.name != out);
                    cx.notify();
                })),
            )
    }

    pub(super) fn render_repos(&self, cx: &mut Context<Self>) -> gpui::Div {
        let add = div()
            .relative()
            .child(
                ui::button_with(
                    "bot-form-repo-add",
                    Some("add01"),
                    t!("bots-form-repo-add"),
                    ButtonKind::Outline,
                    true,
                )
                .aria_expanded(self.adding)
                // action: none, lists them over this dialog.
                .on_click(cx.listener(|this, _, window, cx| this.open_adding(window, cx))),
            )
            .when(self.adding, |d| {
                d.child(
                    div()
                        .absolute()
                        .right_0()
                        .top(px(ui::BUTTON_H))
                        .child(gpui::deferred(
                            gpui::anchored()
                                .anchor(gpui::Anchor::TopRight)
                                .snap_to_window_with_margin(px(8.))
                                .child(ui::motion::enter(
                                    div().pt(ui::sp(4.)).child(self.render_adding(cx)),
                                    "bot-form-adding-in",
                                    ui::motion::From::Above,
                                    4.,
                                    ui::motion::FAST,
                                )),
                        )),
                )
            });
        let mut col = div().flex().flex_col().child(self.list_head(
            t!("bots-form-repos-head"),
            t!("bots-form-repos-about"),
            add,
        ));
        for (i, r) in self.repos.iter().enumerate() {
            col = col.child(line()).child(self.render_repo(i, r, cx));
        }
        col.child(line()).child(
            quiet(if self.repos.is_empty() {
                t!("bots-form-repos-none")
            } else {
                t!("bots-form-repos-all-out")
            })
            .pt(ui::sp(12.)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(repo: &str, name: &str) -> Known {
        Known {
            repo: Repo {
                name: repo.into(),
                path: Some("/code".into()),
            },
            name: name.to_string().into(),
            image: None,
            bits: 0,
            color: 0,
        }
    }

    #[test]
    fn the_list_offers_projects_first_and_each_repository_once() {
        // Two copies of one repository are one place to listen.
        let mine = [known("Me/App", "app"), known("me/app", "app two")];
        let github = ["me/app".to_string(), "me/site".to_string()];
        assert_eq!(
            offers("", &mine, &github, &[]),
            [Offer::Mine(0), Offer::OnGitHub("me/site".into())]
        );
        let picked = [mine[0].repo.clone()];
        assert_eq!(
            offers("", &mine, &github, &picked),
            [Offer::OnGitHub("me/site".into())]
        );
        assert!(offers("nothing like it", &mine, &github, &[]).is_empty());
    }

    #[test]
    fn a_link_or_a_name_is_enough() {
        let mine = [known("me/app", "app")];
        let typed = |text: &str| offers(text, &mine, &[], &[]);
        assert_eq!(typed("https://github.com/me/app"), [Offer::Mine(0)]);
        let other = [Offer::Typed("you/tool".into())];
        assert_eq!(typed("https://github.com/you/tool.git"), other);
        assert_eq!(typed("you/tool"), other);
        // One picked is not offered again.
        let picked = [Repo {
            name: "you/tool".into(),
            path: None,
        }];
        assert!(offers("you/tool", &mine, &[], &picked).is_empty());
    }
}
