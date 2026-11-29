//! "Load a widget from a folder…": for authors trying the widget they are
//! making. It checks the folder as an install would (the three files, 512 KB
//! at most, a manifest that parses, a script that draws its sample at every
//! size), shows what the widget can use first, and installs it as Local:
//! unsigned, never Verified.

use std::path::{Path, PathBuf};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
};

use crate::input::{InputEvent, TextInput};
use crate::theme;
use crate::ui::{self, ButtonKind, Tone, Type, Typography as _, icon};
use crate::widget::manifest::{Files, Manifest, cant};
use crate::widget::sandbox;
use crate::widget::store::{self, Place, Store};

pub enum LoadWidgetEvent {
    /// Installed (or loaded again over itself), by id, and where it shows.
    Added {
        id: String,
        place: Place,
    },
    Dismissed,
}

/// A folder that passed the checks, waiting for Allow and add.
struct Found {
    folder: PathBuf,
    files: Files,
    manifest: Manifest,
    place: Place,
    /// What it asks for beyond what the same widget, loaded before, was
    /// allowed. Empty for a widget new here.
    asks: Vec<String>,
    /// The same widget is installed from a folder already.
    again: bool,
}

pub struct LoadWidgetDialog {
    input: Entity<TextInput>,
    /// The project it shows in and reads from.
    project: PathBuf,
    found: Option<Found>,
    busy: bool,
    error: Option<SharedString>,
    focus: FocusHandle,
    _sub: Subscription,
}

impl EventEmitter<LoadWidgetEvent> for LoadWidgetDialog {}

impl LoadWidgetDialog {
    /// `folder`: check this one at once (its files changed and now ask for
    /// more), else ask which.
    pub fn new(
        project: PathBuf,
        folder: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new("~/code/my-widget", cx).mono());
        let sub = cx.subscribe_in(&input, window, |this: &mut Self, _, ev, _, cx| match ev {
            InputEvent::Submit => this.check(cx),
            InputEvent::Cancel => cx.emit(LoadWidgetEvent::Dismissed),
            _ => {}
        });
        window.focus(&input.focus_handle(cx), cx);
        let focus = cx.focus_handle();
        let mut this = Self {
            input,
            project,
            found: None,
            busy: false,
            error: None,
            focus,
            _sub: sub,
        };
        if let Some(folder) = folder {
            this.input
                .update(cx, |i, cx| i.set_text(folder.display().to_string(), cx));
            this.check(cx);
        }
        this
    }

    /// The folder the field names: `~` is the home folder, and a relative
    /// path is in the project.
    fn folder(&self, cx: &App) -> Option<PathBuf> {
        let text = self.input.read(cx).text().trim().to_string();
        if text.is_empty() {
            return None;
        }
        let path = match text.strip_prefix("~/") {
            Some(rest) => crate::platform::home().join(rest),
            None => PathBuf::from(&text),
        };
        Some(if path.is_absolute() {
            path
        } else {
            self.project.join(path)
        })
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(folder) = self.folder(cx) else {
            self.error = Some("Type the folder of a widget.".into());
            cx.notify();
            return;
        };
        self.busy = true;
        self.error = None;
        cx.notify();
        let task = cx.background_spawn(async move { check_folder(&folder, &Store::dir()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(found) => this.found = Some(found),
                    Err(e) => this.error = Some(e.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Load widget".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = rx.await.ok().and_then(|r| r.ok()).flatten();
            if let Some(path) = picked.and_then(|p| p.into_iter().next()) {
                let _ = this.update(cx, |this, cx| {
                    this.input
                        .update(cx, |i, cx| i.set_text(path.display().to_string(), cx));
                    this.check(cx);
                });
            }
        })
        .detach();
    }

    fn add(&mut self, cx: &mut Context<Self>) {
        let Some(found) = &self.found else {
            return;
        };
        if self.busy {
            return;
        }
        let (folder, files, place, project) = (
            found.folder.clone(),
            found.files.clone(),
            found.place,
            self.project.clone(),
        );
        self.busy = true;
        self.error = None;
        cx.notify();
        let task = cx.background_spawn(async move {
            let mut s = Store::open(&Store::dir())?;
            let rec = s.install_local(&folder, &files, place, project)?;
            Ok::<_, String>((rec.id.clone(), rec.place))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok((id, place)) => cx.emit(LoadWidgetEvent::Added { id, place }),
                    Err(e) => {
                        this.error = Some(e.into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn render_pick(&self, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .child(
                div()
                    .ty(Type::Body)
                    .text_color(theme::text_subtle())
                    .child("A widget is a folder with widget.toml, main.rhai and sample.json, and at most README.md, LICENSE and icon.svg besides, 512 KB in all. Arakun checks it, shows what it can use, then draws it as Local."),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(6.))
                    .child(
                        div()
                            .ty(Type::Label)
                            .text_color(theme::text_muted())
                            .child("Folder"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(ui::sp(8.))
                            .child(ui::field().flex_1().min_w_0().child(self.input.clone()))
                            .child(
                                ui::button("widget-load-choose", "Choose…", ButtonKind::Outline, !self.busy)
                                    .on_click(cx.listener(|this, _, _, cx| this.choose(cx))),
                            ),
                    ),
            )
            .children(self.error.clone().map(error_line))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(ui::sp(8.))
                    .child(
                        ui::button("widget-load-cancel", "Cancel", ButtonKind::Ghost, true)
                            .on_click(cx.listener(|_, _, _, cx| {
                                cx.emit(LoadWidgetEvent::Dismissed)
                            })),
                    )
                    .child(
                        ui::button("widget-load-check", "Check", ButtonKind::Primary, !self.busy)
                            .when(self.busy, |d| {
                                d.child(ui::spinner(12., theme::background()))
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.check(cx))),
                    ),
            )
    }

    /// The Needs step: who made it, Local, where it shows, what it can and
    /// can't use, and Allow and add.
    fn render_needs(&self, found: &Found, cx: &mut Context<Self>) -> gpui::Div {
        let m = &found.manifest;
        let (author, _) = m.author_and_name();
        let can = m.needs.lines();
        let mut can_col = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(ui::sp(10.))
            .child(ui::overline("It can"));
        if can.is_empty() {
            can_col = can_col.child(need_line(
                "checkmark-circle02",
                theme::text_faint(),
                "Only draw what it is given",
                "It asks for nothing else.",
            ));
        }
        for (what, why) in &can {
            can_col = can_col.child(need_line(
                "checkmark-circle02",
                theme::success().into(),
                what,
                why,
            ));
        }
        let cant_col = cant().iter().fold(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(ui::sp(10.))
                .child(ui::overline("It can't")),
            |d, c| d.child(need_line("minus-sign", theme::text_faint(), c, "")),
        );
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(16.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui::sp(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui::sp(8.))
                            .child(
                                div()
                                    .ty(Type::Subtitle)
                                    .text_color(theme::text())
                                    .child(m.widget.name.clone()),
                            )
                            .child(ui::badge("Local", Tone::Neutral)),
                    )
                    .child(
                        div()
                            .ty(Type::Caption)
                            .text_color(theme::text_subtle())
                            .child(format!("by {author} · {}", m.widget.version)),
                    )
                    .when(!m.widget.about.is_empty(), |d| {
                        d.child(
                            div()
                                .pt(ui::sp(4.))
                                .ty(Type::Body)
                                .text_color(theme::text_muted())
                                .child(m.widget.about.clone()),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(ui::sp(8.))
                    .p(ui::sp(12.))
                    .rounded(ui::rad(ui::RADIUS))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::fill_hover())
                    .child(icon("folder-open", 14.).flex_none().text_color(theme::text_subtle()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .gap(ui::sp(2.))
                            .child(
                                div()
                                    .truncate()
                                    .ty(Type::Mono)
                                    .text_color(theme::text_muted())
                                    .child(crate::model::pretty_path(&found.folder)),
                            )
                            .child(
                                div()
                                    .ty(Type::Caption)
                                    .text_color(theme::text_subtle())
                                    .child("Loaded from your computer, so Arakun has not reviewed it. It still can only do what is listed here."),
                            ),
                    ),
            )
            .child(step("Where", &format!("Just me · {} · this computer", found.place.label())))
            .when(found.again && !found.asks.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(ui::sp(6.))
                        .child(ui::overline("New since you allowed it"))
                        .children(found.asks.iter().map(|a| {
                            need_line("add01", theme::attention().into(), a, "")
                        })),
                )
            })
            .child(div().flex().gap(ui::sp(16.)).child(can_col).child(cant_col))
            .children(self.error.clone().map(error_line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(ui::sp(8.))
                    .child(
                        ui::button("widget-load-back", "Back", ButtonKind::Ghost, !self.busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.found = None;
                                this.error = None;
                                window.focus(&this.input.focus_handle(cx), cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        ui::button(
                            "widget-load-add",
                            if found.again { "Allow and load" } else { "Allow and add" },
                            ButtonKind::Primary,
                            !self.busy,
                        )
                        .when(self.busy, |d| d.child(ui::spinner(12., theme::background())))
                        .on_click(cx.listener(|this, _, _, cx| this.add(cx))),
                    ),
            )
    }
}

/// Off the main thread: reads and checks the folder as an install would,
/// and what it asks for beyond an earlier load of the same widget.
fn check_folder(folder: &Path, store_dir: &Path) -> Result<Found, String> {
    if !folder.is_dir() {
        return Err(format!(
            "{} is not a folder",
            crate::model::pretty_path(folder)
        ));
    }
    let files = store::read_dir(folder)?;
    let text = |name: &str| {
        String::from_utf8(files.get(name).cloned().unwrap_or_default())
            .map_err(|_| format!("{name} is not UTF-8"))
    };
    let manifest = Manifest::parse(&text("widget.toml")?)?;
    let (main, sample) = (text("main.rhai")?, text("sample.json")?);
    for size in &manifest.widget.sizes {
        sandbox::preview(manifest.clone(), &main, &sample, size)
            .map_err(|e| format!("It can't draw its sample at {size}: {e}"))?;
    }
    let place = crate::widget_runs::place_for(&manifest)
        .ok_or_else(|| format!("{} draws in no place this Arakun has", manifest.widget.name))?;
    let store = Store::open(store_dir)?;
    let installed = store.get(&manifest.widget.id);
    if let Some(rec) = installed
        && !rec.source.is_local()
    {
        return Err(format!(
            "{} is installed from the Marketplace. Remove it first to load your own.",
            rec.name
        ));
    }
    let again = installed.is_some();
    let asks = store.local_asks(&files)?;
    Ok(Found {
        folder: folder.to_path_buf(),
        files,
        manifest,
        place: installed.map_or(place, |r| r.place),
        asks,
        again,
    })
}

impl Focusable for LoadWidgetDialog {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        if self.found.is_some() {
            self.focus.clone()
        } else {
            self.input.focus_handle(cx)
        }
    }
}

impl Render for LoadWidgetDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.found {
            Some(found) => self.render_needs(found, cx),
            None => self.render_pick(cx),
        };
        let title = if self.found.is_some() {
            "What it can use"
        } else {
            "Load a widget from a folder"
        };
        ui::modal_panel("widget-load", 520., title)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" if !this.busy => cx.emit(LoadWidgetEvent::Dismissed),
                    // The field takes Enter itself while it shows: Check.
                    "enter" if this.found.is_some() => this.add(cx),
                    _ => {}
                }
            }))
            .child(ui::modal_header(
                title,
                None,
                ui::close_button("widget-load-close").on_click(cx.listener(|this, _, _, cx| {
                    if !this.busy {
                        cx.emit(LoadWidgetEvent::Dismissed)
                    }
                })),
            ))
            .child(
                div()
                    .id("widget-load-body")
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(ui::sp(16.))
                    .child(body),
            )
    }
}

fn error_line(e: SharedString) -> gpui::Div {
    div()
        .flex()
        .items_start()
        .gap(ui::sp(8.))
        .ty(Type::Caption)
        .text_color(theme::error())
        .child(
            icon("alert-circle", 13.)
                .flex_none()
                .text_color(theme::error()),
        )
        .child(div().min_w_0().child(e))
}

fn step(name: &str, value: &str) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap(ui::sp(10.))
        .pt(ui::sp(12.))
        .border_t_1()
        .border_color(theme::border_subtle())
        .child(
            div()
                .flex_none()
                .ty(Type::Label)
                .text_color(theme::text())
                .child(name.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_end()
                .ty(Type::Caption)
                .text_color(theme::text_subtle())
                .child(value.to_string()),
        )
}

fn need_line(icon_name: &str, color: Hsla, what: &str, why: &str) -> gpui::Div {
    div()
        .flex()
        .items_start()
        .gap(ui::sp(8.))
        .child(icon(icon_name, 13.).flex_none().text_color(color))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(dir: &Path, store: &Path) -> String {
        match check_folder(dir, store) {
            Ok(_) => panic!("{} was taken", dir.display()),
            Err(e) => e,
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("arakun-widget-load-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn example(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/widgets")
            .join(name)
    }

    #[test]
    fn the_examples_check_out() {
        let store = temp("store");
        for (name, place) in [
            ("sessions", Place::Workspace),
            ("github-status", Place::Workspace),
        ] {
            let found = check_folder(&example(name), &store).unwrap();
            assert_eq!(found.place, place);
            assert!(!found.again && found.asks.is_empty());
        }
        std::fs::remove_dir_all(&store).ok();
    }

    #[test]
    fn a_broken_folder_says_why() {
        let store = temp("store-broken");
        let dir = temp("broken");
        assert!(refused(&dir, &store).contains("missing"));
        for name in ["widget.toml", "main.rhai", "sample.json"] {
            std::fs::copy(example("sessions").join(name), dir.join(name)).unwrap();
        }
        std::fs::write(dir.join("big.bin"), b"x").unwrap();
        assert!(refused(&dir, &store).contains("big.bin"));
        std::fs::remove_file(dir.join("big.bin")).unwrap();
        std::fs::write(dir.join("README.md"), vec![b'a'; 600 * 1024]).unwrap();
        assert!(refused(&dir, &store).contains("512 KB"));
        std::fs::remove_file(dir.join("README.md")).unwrap();
        std::fs::write(dir.join("main.rhai"), "fn refresh(s) { #{} }").unwrap();
        assert!(refused(&dir, &store).contains("view"));
        assert!(refused(&dir.join("nope"), &store).contains("not a folder"));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&store).ok();
    }
}
