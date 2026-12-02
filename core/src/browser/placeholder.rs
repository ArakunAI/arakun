//! `BrowserView` for builds without the `browser` feature: the same API and toolbar, and a
//! note instead of the page.

use std::sync::Arc;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, RenderImage, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _,
};

use super::chrome::{self, Toolbar};
use super::text_field::{TextField, TextFieldEvent};
use super::url;
use super::{BrowserEvent, ConsoleLine, HomeInfo, PageState};
use crate::t;

// l10n: an error for the agent or command that asked for a page
const NOT_BUILT: &str = "browser tabs are not part of this build";

pub struct BrowserView {
    /// No toolbar: the view that holds this one draws the controls.
    bare: bool,
    address: Entity<TextField>,
    focus: FocusHandle,
    url: SharedString,
    _subscription: gpui::Subscription,
}

impl EventEmitter<BrowserEvent> for BrowserView {}

impl Focusable for BrowserView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BrowserView {
    pub fn new(url: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_chrome(url, false, window, cx)
    }

    /// The page alone, for a view that shows a page of its own. Here that is the note
    /// and a way to open the page in the desktop's browser.
    pub fn bare(url: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_chrome(url, true, window, cx)
    }

    fn with_chrome(url: String, bare: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| TextField::new(t!("browser-address-placeholder"), cx));
        let subscription = cx.subscribe_in(&address, window, |this, field, ev, _, cx| {
            if let TextFieldEvent::Submit = ev {
                let text = field.read(cx).text().to_string();
                this.navigate(&text, cx);
            }
        });
        let mut view = Self {
            bare,
            address,
            focus: cx.focus_handle(),
            url: SharedString::default(),
            _subscription: subscription,
        };
        if !url.trim().is_empty() {
            view.navigate(&url, cx);
        }
        view
    }

    pub fn title(&self) -> SharedString {
        url::display(&self.url).into()
    }
    pub fn url(&self) -> SharedString {
        self.url.clone()
    }
    pub fn is_loading(&self) -> bool {
        false
    }
    pub fn can_go_back(&self) -> bool {
        false
    }
    pub fn can_go_forward(&self) -> bool {
        false
    }
    pub fn favicon(&self) -> Option<Arc<RenderImage>> {
        None
    }
    pub fn is_home(&self) -> bool {
        self.url.is_empty()
    }
    /// Only a notice shows here, no new-tab page and so no raccoon.
    pub fn shows_raccoon(&self) -> bool {
        false
    }
    pub fn set_home(&mut self, _: HomeInfo, _: &mut Context<Self>) {}

    pub fn navigate(&mut self, input: &str, cx: &mut Context<Self>) {
        let target = url::from_input(input);
        self.address.update(cx, |f, cx| f.set_text(&target, cx));
        self.url = target.into();
        cx.emit(BrowserEvent::UrlChanged(self.url.clone()));
        cx.emit(BrowserEvent::TitleChanged(self.title()));
        cx.notify();
    }

    pub fn back(&mut self, _: &mut Context<Self>) {}
    pub fn forward(&mut self, _: &mut Context<Self>) {}
    pub fn reload(&mut self, _: &mut Context<Self>) {}
    pub fn stop(&mut self, _: &mut Context<Self>) {}
    pub fn set_visible(&mut self, _: bool, _: &mut Context<Self>) {}
    pub fn close(&mut self, _: &mut Context<Self>) {}
    pub fn inspect(&mut self, _: &mut Context<Self>) {}
    pub fn hold_awake(&mut self, _: bool) {}

    pub fn devtools(
        &mut self,
        _: &str,
        _: serde_json::Value,
    ) -> futures::channel::oneshot::Receiver<Result<serde_json::Value, String>> {
        let (tx, rx) = futures::channel::oneshot::channel();
        let _ = tx.send(Err(NOT_BUILT.into()));
        rx
    }

    pub fn script_context(&self, _: &str) -> Option<String> {
        None
    }

    pub fn console(&self) -> Vec<ConsoleLine> {
        Vec::new()
    }

    pub fn page_state(&self) -> PageState {
        PageState {
            error: Some(NOT_BUILT.into()),
            ..PageState::default()
        }
    }

    pub fn focus_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bare {
            return;
        }
        let field = self.address.clone();
        window.focus(&field.focus_handle(cx), cx);
        field.update(cx, |f, cx| f.select_all(cx));
    }
}

impl BrowserView {
    /// Ways out of a tab that cannot show pages: this address in the desktop's
    /// browser, and the setting that sends every link there.
    fn actions(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let url = self.url.clone();
        div()
            .flex()
            .items_center()
            .gap(crate::ui::sp(8.))
            .pt(crate::ui::sp(4.))
            .when(!url.is_empty(), |d| {
                d.child(
                    chrome::button("browser-open-system", t!("browser-open-system"), true)
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
            })
            // Link settings are about links in browser tabs, not a view's own page.
            .when(!self.bare, |d| {
                d.child(
                    chrome::button("browser-link-settings", t!("browser-link-settings"), false)
                        .on_click(
                            cx.listener(|_, _, _, cx| cx.emit(BrowserEvent::OpenLinkSettings)),
                        ),
                )
            })
            .into_any_element()
    }
}

impl Render for BrowserView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.address.update(cx, |f, cx| {
            f.set_placeholder(t!("browser-address-placeholder"), cx)
        });
        let address_focused = self.address.read(cx).is_focused(window);
        let why = if cfg!(target_os = "macos") {
            t!("browser-not-built-why-macos")
        } else if cfg!(windows) {
            t!("browser-not-built-why-windows")
        } else {
            t!("browser-not-built-why")
        };
        let links = if super::links_in_arakun() {
            t!("browser-not-built-links-here")
        } else {
            t!("browser-not-built-links-system")
        };
        let (title, detail) = if self.bare {
            (t!("browser-not-built-pages"), why.to_string())
        } else {
            (t!("browser-not-built-tabs"), format!("{why} {links}"))
        };
        let toolbar = (!self.bare).then(|| {
            chrome::toolbar(
                Toolbar {
                    can_back: false,
                    can_forward: false,
                    can_reload: false,
                    loading: false,
                    progress: 0.,
                    address_focused,
                    favicon: None,
                    download: None,
                    on_back: Box::new(|_, _, _| {}),
                    on_forward: Box::new(|_, _, _| {}),
                    on_reload: Box::new(|_, _, _| {}),
                },
                self.address.clone(),
            )
        });
        div()
            .key_context("Browser")
            .flex()
            .flex_col()
            .size_full()
            .track_focus(&self.focus)
            .children(toolbar)
            .child(div().relative().flex_1().child(chrome::notice(
                "globe",
                &title,
                Some(detail.into()),
                Some(self.actions(cx)),
            )))
    }
}
