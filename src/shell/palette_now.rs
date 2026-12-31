//! What the palette's home knows of the window and changes in it without
//! closing: the requests agents wait on, the session on screen, the
//! profiles, the color scheme and the sidebar's width.

use std::path::Path;

use gpui::{App, Context, Entity, SharedString};

use super::quick_view::{self, waits};
use super::*;
use crate::agent::{Entry, PlanStatus, Thread, ToolCall, ToolContent};
use crate::model::{Project, Status};
use crate::palette::item::{Item, Kind, Preview, Target};
use crate::palette::now::{Ask, Badge, Groups, Here, Member, Now, Tile};
use crate::palette::{Look, Palette, PaletteEvent, Tweak};
use crate::t;
use crate::ui::Tint;

/// The most lines of a command the pile shows; the session has the rest.
const CODE_LINES: usize = 4;

/// What the window was before the palette tried something on it.
#[derive(Default)]
pub(super) struct Tried {
    /// The colors as they were, and the scheme shown now.
    scheme: Option<(crate::palettes::Saved, String)>,
    width: Option<f32>,
    profile: Option<Option<String>>,
}

impl Tried {
    pub(super) fn any(&self) -> bool {
        self.scheme.is_some() || self.width.is_some() || self.profile.is_some()
    }
}

fn badge(p: &Project) -> Badge {
    Badge {
        image: p.icon_file().map(Path::to_path_buf),
        bits: p.icon,
        color: gpui::rgb(p.logo).into(),
    }
}

/// The tool call a request is about.
fn call_of<'a>(t: &'a Thread, id: &str) -> Option<&'a ToolCall> {
    t.entries().iter().rev().find_map(|e| match &**e {
        Entry::Tool(c) if c.id == id => Some(c),
        _ => None,
    })
}

/// What a permission request asks and the lines it is about: the command to
/// run, or the files to change. The request's own title when it says more.
fn asked(title: &str, call: Option<&ToolCall>, root: &Path) -> (SharedString, Vec<String>) {
    let Some(call) = call else {
        return (title.to_string().into(), Vec::new());
    };
    let short = |p: &Path| {
        p.strip_prefix(root)
            .unwrap_or(p)
            .to_string_lossy()
            .into_owned()
    };
    match call.kind.as_str() {
        "execute" => {
            let command = call
                .raw_input
                .as_ref()
                .and_then(|v| v.get("command"))
                .and_then(|v| v.as_str())
                .unwrap_or(title)
                .trim();
            let mut lines: Vec<String> = command.lines().map(str::to_string).collect();
            if lines.len() > CODE_LINES {
                lines.truncate(CODE_LINES);
                lines.push("…".into());
            }
            (t!("palette-need-run"), lines)
        }
        "edit" | "delete" | "move" => {
            let mut files: Vec<String> = call
                .content
                .iter()
                .filter_map(|c| match c {
                    ToolContent::Diff { path, .. } => Some(short(path)),
                    _ => None,
                })
                .chain(call.locations.iter().map(|p| short(p)))
                .collect();
            let mut seen = std::collections::HashSet::new();
            files.retain(|f| seen.insert(f.clone()));
            if files.is_empty() {
                return (title.to_string().into(), files);
            }
            let asks = if call.kind == "delete" {
                t!("palette-need-delete", count = files.len())
            } else {
                t!("palette-need-edit", count = files.len())
            };
            if files.len() > CODE_LINES {
                files.truncate(CODE_LINES);
                files.push("…".into());
            }
            (asks, files)
        }
        _ => (title.to_string().into(), Vec::new()),
    }
}

/// How many steps of the task list the turn keeps are done, and how many
/// there are.
fn steps(entries: &[std::sync::Arc<Entry>]) -> Option<(usize, usize)> {
    let plan = entries
        .iter()
        .rev()
        .take_while(|e| !matches!(&***e, Entry::User { .. }))
        .find_map(|e| match &**e {
            Entry::Plan { entries } if !entries.is_empty() => Some(entries),
            _ => None,
        })?;
    let done = plan
        .iter()
        .filter(|p| p.status == PlanStatus::Completed)
        .count();
    Some((done, plan.len()))
}

impl Shell {
    pub(super) fn palette_now(&self, cx: &App) -> Now {
        Now {
            asks: self.palette_asks(cx),
            here: self.palette_here(cx),
            groups: self.palette_groups(),
        }
    }

    fn palette_asks(&self, cx: &App) -> Vec<Ask> {
        let mut out = Vec::new();
        for (pi, p) in self.projects.iter().enumerate() {
            for (ei, e) in p.environments.iter().enumerate() {
                for s in &e.sessions {
                    let Some(live) = &s.live else { continue };
                    let thread = live.thread.read(cx);
                    let Some(w) = waits(thread) else { continue };
                    let (asks, code) = match thread.pending_permission() {
                        Some(r) if r.plan.is_some() => (t!("island-plan-ready"), Vec::new()),
                        // A secret file: the request's title names it.
                        Some(r) if r.secret.is_some() => (w.asks.clone().into(), Vec::new()),
                        Some(_) => asked(&w.asks, call_of(thread, &w.call), &e.path),
                        None => (w.asks.clone().into(), Vec::new()),
                    };
                    let why = super::island::last_text(thread.entries())
                        .map(crate::island_host::brief)
                        .filter(|t| !t.is_empty())
                        .map(Into::into);
                    out.push(Ask {
                        env: e.path.clone(),
                        session: s.id.clone(),
                        title: if s.title.is_empty() {
                            t!("session-untitled")
                        } else {
                            s.title.clone()
                        },
                        place: if e.is_checkout || e.name == p.name {
                            p.name.clone()
                        } else {
                            format!("{} · {}", p.name, e.name).into()
                        },
                        badge: badge(p),
                        asks,
                        code,
                        why,
                        choices: w.choices().into_iter().map(Into::into).collect(),
                        call: w.call,
                        open: Target::Session(pi, ei, s.id.clone()),
                    });
                }
            }
        }
        out
    }

    fn palette_here(&self, cx: &App) -> Option<Here> {
        let id = self.active_session_id()?;
        let env = self.env();
        let s = &env.sessions[env.session_index(&id)?];
        let thread = s.live.as_ref().map(|l| l.thread.read(cx));
        let working = thread.is_some_and(|t| t.is_busy());
        Some(Here {
            key: format!("session:{id}"),
            title: if s.title.is_empty() {
                t!("session-untitled")
            } else {
                s.title.clone()
            },
            working,
            steps: thread.filter(|_| working).and_then(|t| steps(t.entries())),
            added: s.added,
            removed: s.removed,
        })
    }

    fn palette_groups(&self) -> Option<Groups> {
        if !self.profiles_on() || self.profiles.list.is_empty() {
            return None;
        }
        let chats = crate::model::chats_root();
        let member = |pi: usize| {
            let p = &self.projects[pi];
            Member {
                path: p.path.clone(),
                name: p.name.clone(),
                badge: badge(p),
                open: Target::Project(pi),
            }
        };
        let needs = |pi: &usize| {
            self.projects[*pi]
                .environments
                .iter()
                .flat_map(|e| &e.sessions)
                .any(|s| matches!(s.status, Status::NeedsInput | Status::Error))
        };
        Some(Groups {
            tiles: self
                .profiles
                .list
                .iter()
                .map(|p| {
                    let projects = self.profile_projects(p);
                    Tile {
                        id: p.id.clone(),
                        name: p.name.clone().into(),
                        needs: projects.iter().any(needs),
                        projects: projects.into_iter().map(member).collect(),
                    }
                })
                .collect(),
            others: (0..self.projects.len())
                .filter(|&pi| {
                    let path = &self.projects[pi].path;
                    *path != chats
                        && !super::is_bot_folder(path)
                        && self.profiles.of(path).is_none()
                })
                .map(member)
                .collect(),
            shown: self.profiles.active().map(|p| p.id.clone()),
        })
    }

    /// The profiles as rows, and the two settings changed in the palette.
    pub(super) fn palette_look_items(&self, items: &mut Vec<Item>) {
        if let Some(groups) = self.palette_groups() {
            for t in groups.tiles {
                items.push(
                    Item::new(
                        format!("profile:{}", t.id),
                        Kind::Profile,
                        t.name,
                        Target::Profile(Some(t.id.clone())),
                    )
                    .sub(t!("profiles-projects", count = t.projects.len()))
                    .icon("folder-tree", Tint::Neutral)
                    // l10n: a section id
                    .section("Profiles")
                    .boost(20)
                    .preview(Preview::Profile { id: t.id }),
                );
            }
        }
        items.push(
            Item::new(
                "command:color-scheme",
                Kind::Command,
                t!("palette-cmd-color-scheme"),
                Target::Customize,
            )
            .icon("paint-board", Tint::Neutral)
            // l10n: a section id
            .section("Commands")
            // l10n: English words a search matches, with the translated title
            .extra("color scheme theme palette colour")
            .boost(10)
            .preview(Preview::Schemes),
        );
        if self.rail.open {
            // The row that opens the same setting in Settings.
            let setting = Target::OpenSetting(crate::settings_registry::Id::SidebarWidth);
            items.retain(|i| i.target != setting);
            items.push(
                Item::new(
                    "command:sidebar-width",
                    Kind::Command,
                    t!("palette-cmd-sidebar-width"),
                    Target::CustomizeSidebar,
                )
                .icon("sidebar-left", Tint::Neutral)
                // l10n: a section id
                .section("Commands")
                // l10n: English words a search matches, with the translated title
                .extra("sidebar width wider narrower resize")
                .boost(5)
                .preview(Preview::RailWidth),
            );
        }
    }

    pub(super) fn palette_look(&self, cx: &App) -> Look {
        let saved = self.saved_palettes(cx);
        Look {
            scheme: saved.active().id,
            schemes: saved.all(),
            width: self.rail.width,
            widths: (RAIL_W_RANGE.start, RAIL_W_RANGE.end),
        }
    }

    /// The color schemes: as Customize has them while it is open.
    fn saved_palettes(&self, cx: &App) -> crate::palettes::Saved {
        match &self.panel.customize {
            Some((view, _)) => view.read(cx).saved().clone(),
            None => crate::palettes::load(),
        }
    }

    /// Hears every running session while the palette is open: a request that
    /// comes in or is answered elsewhere shows in it.
    pub(super) fn watch_threads(&mut self, cx: &mut Context<Self>) {
        let threads: Vec<Entity<Thread>> = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .flat_map(|e| &e.sessions)
            .filter_map(|s| Some(s.live.as_ref()?.thread.clone()))
            .collect();
        for thread in threads {
            if self
                .palette_threads
                .iter()
                .any(|(id, _)| *id == thread.entity_id())
            {
                continue;
            }
            let sub = cx.observe(&thread, |this, _, cx| this.refresh_palette_now(cx));
            self.palette_threads.push((thread.entity_id(), sub));
        }
    }

    fn refresh_palette_now(&mut self, cx: &mut Context<Self>) {
        let Some((Modal::Palette(palette), _)) = &self.modal else {
            self.palette_threads.clear();
            return;
        };
        let palette = palette.clone();
        // A session that writes notifies many times a second: nothing is
        // drawn until something shown changed.
        let mut now = self.palette_now(cx);
        now.asks = crate::palette::now::keep_order(&palette.read(cx).now().asks, now.asks);
        if *palette.read(cx).now() == now {
            return;
        }
        let items = self.palette_items(cx);
        palette.update(cx, |p, cx| p.set_now(now, items, cx));
        self.watch_threads(cx);
    }

    /// The palette's events that leave it open.
    pub(super) fn palette_kept_event(
        &mut self,
        palette: &Entity<Palette>,
        ev: &PaletteEvent,
        cx: &mut Context<Self>,
    ) {
        match ev {
            PaletteEvent::Answer {
                env,
                session,
                call,
                choice,
            } => {
                let thread = self.env_session(env, session);
                if let Some(thread) = thread {
                    quick_view::answer(&thread, call, *choice, cx);
                }
                self.refresh_palette_now(cx);
            }
            PaletteEvent::Try(tweak) => self.try_tweak(tweak, cx),
            PaletteEvent::PutBack => self.put_back(cx),
            PaletteEvent::Keep => {
                let scheme = self.keep_tried(cx);
                let mut look = self.palette_look(cx);
                // It is still on its way to the disk.
                if let Some(id) = scheme {
                    look.scheme = id;
                }
                palette.update(cx, |p, cx| p.set_look(look, cx));
            }
            _ => {}
        }
    }

    fn env_session(&self, env: &Path, id: &str) -> Option<Entity<Thread>> {
        let e = self
            .projects
            .iter()
            .flat_map(|p| &p.environments)
            .find(|e| e.path == env)?;
        let live = e.sessions[e.session_index(id)?].live.as_ref()?;
        Some(live.thread.clone())
    }

    /// Shows a change without saving it.
    fn try_tweak(&mut self, tweak: &Tweak, cx: &mut Context<Self>) {
        match tweak {
            Tweak::Scheme(id) => {
                let before = match self.palette_tried.scheme.take() {
                    Some((before, _)) => before,
                    None => self.saved_palettes(cx),
                };
                let mut next = before.clone();
                next.current = id.clone();
                crate::palettes::apply(&next);
                self.palette_tried.scheme = Some((before, id.clone()));
                cx.refresh_windows();
            }
            Tweak::RailWidth(w) => {
                self.palette_tried.width.get_or_insert(self.rail.width);
                self.rail.width = w.clamp(RAIL_W_RANGE.start, RAIL_W_RANGE.end);
            }
            Tweak::Profile(id) => {
                let shown = self.profiles.active().map(|p| p.id.clone());
                self.palette_tried.profile.get_or_insert(shown);
                self.peek_profile(id.as_deref(), cx);
            }
        }
        cx.notify();
    }

    /// The window as it was before the palette tried anything.
    pub(super) fn put_back(&mut self, cx: &mut Context<Self>) {
        let tried = std::mem::take(&mut self.palette_tried);
        if let Some((before, _)) = tried.scheme {
            crate::palettes::apply(&before);
            cx.refresh_windows();
        }
        if let Some(w) = tried.width {
            self.rail.width = w;
        }
        if let Some(id) = tried.profile {
            self.peek_profile(id.as_deref(), cx);
        }
        cx.notify();
    }

    /// Saves what the palette tried. The color scheme kept, if it was one.
    fn keep_tried(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let tried = std::mem::take(&mut self.palette_tried);
        let scheme = tried.scheme.as_ref().map(|(_, id)| id.clone());
        if let Some((mut saved, current)) = tried.scheme {
            match &self.panel.customize {
                Some((view, _)) => view.clone().update(cx, |v, cx| v.use_palette(&current, cx)),
                None => {
                    saved.current = current;
                    let version = crate::palettes::next_version();
                    cx.background_spawn(crate::guard::task(async move {
                        crate::palettes::store_version(&saved, version);
                    }))
                    .detach();
                }
            }
        }
        if tried.width.is_some() {
            self.save_width(cx);
        }
        cx.notify();
        scheme
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::agent::{PlanEntry, ToolStatus};

    fn call(kind: &str, input: serde_json::Value, content: Vec<ToolContent>) -> ToolCall {
        serde_json::from_value(serde_json::json!({
            "id": "c", "title": "t", "kind": kind, "status": ToolStatus::Pending,
            "raw_input": input, "content": content,
        }))
        .expect("a tool call")
    }

    #[test]
    fn a_request_shows_its_command_or_its_files() {
        let root = Path::new("/p");
        let run = call(
            "execute",
            serde_json::json!({"command": "cargo test -p billing"}),
            Vec::new(),
        );
        let (asks, code) = asked("Run tests", Some(&run), root);
        assert_eq!(asks, t!("palette-need-run"));
        assert_eq!(code, ["cargo test -p billing"]);

        let long = "a\nb\nc\nd\ne\nf";
        let run = call("execute", serde_json::json!({"command": long}), Vec::new());
        assert_eq!(asked("t", Some(&run), root).1, ["a", "b", "c", "d", "…"]);

        let diff = |p: &str| ToolContent::Diff {
            path: p.into(),
            old_text: None,
            new_text: String::new(),
        };
        let edit = call(
            "edit",
            serde_json::Value::Null,
            vec![diff("/p/src/a.rs"), diff("/p/src/a.rs"), diff("/x/b.rs")],
        );
        assert_eq!(asked("t", Some(&edit), root).1, ["src/a.rs", "/x/b.rs"]);
        // Nothing known of the call: its title says it.
        assert_eq!(
            asked("Open example.com", None, root),
            ("Open example.com".into(), Vec::new())
        );
    }

    #[test]
    fn steps_come_from_the_turns_own_list() {
        let plan = |statuses: &[PlanStatus]| {
            Arc::new(Entry::Plan {
                entries: statuses
                    .iter()
                    .map(|s| PlanEntry {
                        content: "x".into(),
                        priority: String::new(),
                        status: *s,
                    })
                    .collect(),
            })
        };
        let user = Arc::new(Entry::User {
            text: "go".into(),
            at: 0,
            elapsed_ms: None,
            message_id: None,
            tokens: None,
            shell_changes: Vec::new(),
        });
        use PlanStatus::{Completed, InProgress, Pending};
        let first = plan(&[Completed, Pending]);
        let last = plan(&[Completed, Completed, InProgress]);
        assert_eq!(steps(&[user.clone(), first.clone(), last]), Some((2, 3)));
        // The list of the turn before says nothing of this one.
        assert_eq!(steps(&[first, user]), None);
    }
}
