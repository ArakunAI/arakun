//! A profile's own sidebar. `Shell::sidebar` and the rail's width are what
//! is on screen; while a profile's own look is, the shared one waits in
//! `Builder::shared`, and every save tells the two apart (`sidebar::Own`).

use super::sidebar_builder::{History, Moment};
use super::*;
use crate::sidebar::Own;

/// The shared sidebar, while the one on screen is a profile's.
pub(super) struct Shared {
    /// The profile whose sidebar is on screen.
    profile: String,
    look: Moment,
}

impl Shell {
    /// Puts on screen the sidebar that goes with the profile that shows: its
    /// own when it has one, else the shared one.
    pub(super) fn settle_look(&mut self) {
        let own = self.profiles.active().is_some_and(|p| p.look.is_some());
        self.show_look(own);
    }

    /// Puts on screen the sidebar of the profile that shows (`own`), also one
    /// it does not have yet, or the shared one. What is changed from here on
    /// changes that one.
    pub(super) fn show_look(&mut self, own: bool) {
        let was = self.builder.shared.take().map(|shared| {
            self.set_moment(shared.look);
            shared.profile
        });
        let profile = self
            .profiles
            .active()
            .filter(|_| own && self.sidebar.profiles())
            .cloned();
        let now = profile.as_ref().map(|p| p.id.clone());
        if let Some(p) = profile {
            let look = self.moment();
            if let Some(own) = &p.look {
                let (sidebar, width) = own.over(&look.sidebar, look.width);
                self.set_moment(Moment { sidebar, width });
            }
            self.builder.shared = Some(Shared {
                profile: p.id,
                look,
            });
        }
        if was != now {
            // Its steps are of the other sidebar.
            self.builder.history = History::default();
            self.builder.removed = None;
            self.builder.sel = None;
        }
    }

    /// The sidebar on screen is the own one of the profile that shows.
    pub(super) fn own_look(&self) -> bool {
        self.builder.shared.is_some()
    }

    /// How wide the shared sidebar is.
    pub(super) fn shared_width(&self) -> f32 {
        self.builder
            .shared
            .as_ref()
            .map_or(self.rail.width, |s| s.look.width)
    }

    /// Makes the shared sidebar `width` wide, and the one on screen unless
    /// it has a width of its own.
    pub(super) fn set_shared_width(&mut self, width: f32, cx: &mut Context<Self>) {
        match &mut self.builder.shared {
            Some(shared) => {
                if shared.look.width == self.rail.width {
                    self.rail.width = width;
                }
                shared.look.width = width;
            }
            None => self.rail.width = width,
        }
        self.save(cx);
    }

    /// Keeps the width on screen where the sidebar on screen is kept.
    pub(super) fn save_width(&mut self, cx: &mut Context<Self>) {
        if self.own_look() {
            self.save_sidebar();
        }
        self.save(cx);
    }

    /// Saves the sidebar on screen: the shared one whole, a profile's own as
    /// what it has different.
    pub(super) fn save_sidebar(&mut self) {
        let Some(shared) = &mut self.builder.shared else {
            self.sidebar.save();
            return;
        };
        if shared.look.sidebar.take_shared(&self.sidebar) {
            shared.look.sidebar.save();
        }
        let own = Own::between(
            (&shared.look.sidebar, shared.look.width),
            (&self.sidebar, self.rail.width),
        );
        if self.profiles.set_look(&shared.profile, own) {
            self.profiles.save();
        }
    }

    /// The profile that shows goes back to the shared sidebar.
    pub(super) fn use_shared_look(&mut self, cx: &mut Context<Self>) {
        let Some(shared) = &self.builder.shared else {
            return;
        };
        let look = shared.look.clone();
        let now = self.moment();
        self.builder.history.record(now);
        self.set_moment(look);
        self.save_sidebar();
        self.clear_builder_selection();
        cx.notify();
    }

    /// A tab of the Look popover: the shared sidebar, or a profile's.
    pub(super) fn look_at(&mut self, profile: Option<&str>, cx: &mut Context<Self>) {
        if let Some(id) = profile
            && self.profiles.active().is_none_or(|p| p.id != id)
        {
            self.show_profile(Some(id), cx);
        }
        self.show_look(profile.is_some());
        cx.notify();
    }
}
