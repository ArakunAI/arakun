//! Remove and Update for what Claude Code has installed: plugins and skills,
//! from Discover's details and from the Installed rows. Widgets have their
//! own in `widgets.rs`.

use std::path::PathBuf;

use super::*;
use crate::agent::marketplace;
use crate::agent::mirror;

/// What a button runs on the view.
pub(super) type Act = Box<dyn Fn(&mut ExtensionsView, &mut Context<ExtensionsView>)>;

impl ExtensionsView {
    /// Whether this click on `key`'s Remove is the second: the first only
    /// asks, by turning the button into "Click again to remove".
    pub(super) fn second_click(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.confirm_remove.as_deref() == Some(key) {
            return true;
        }
        self.confirm_remove = Some(key.to_string());
        cx.notify();
        false
    }

    /// What the running job does, when it removes or updates `name`.
    pub(super) fn doing(&self, name: &str) -> Option<SharedString> {
        self.op_doing
            .clone()
            .filter(|_| self.op.as_deref() == Some(name))
    }

    /// Uninstalls plugin `id` from the Claude Code `scope` it is in.
    pub(super) fn remove_plugin(&mut self, id: String, scope: String, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd.clone() else { return };
        if self.op.is_some() || !self.second_click(&remove_key("plugin", &id), cx) {
            return;
        }
        let name = plugin_name(&id);
        let done = t!("extensions-done-removed", name = display_name(&name));
        self.op_doing = Some(t!("extensions-removing"));
        self.run_op(
            name,
            done,
            move || marketplace::uninstall_plugin(&cwd, &id, &scope),
            None,
            cx,
        );
    }

    /// Updates plugin `id` in `scope` to its marketplace's latest version.
    pub(super) fn update_plugin(&mut self, id: String, scope: String, cx: &mut Context<Self>) {
        let Some(cwd) = self.cwd.clone() else { return };
        if self.op.is_some() {
            return;
        }
        let name = plugin_name(&id);
        let done = t!("extensions-done-plugin-updated", name = display_name(&name));
        self.op_doing = Some(t!("extensions-updating"));
        self.run_op(
            name,
            done,
            move || marketplace::update_plugin(&cwd, &id, &scope),
            None,
            cx,
        );
    }

    /// Removes the skill `name` whose folder, or link to one, is `path`.
    pub(super) fn remove_skill(&mut self, name: String, path: PathBuf, cx: &mut Context<Self>) {
        let key = remove_key("skill", &path.to_string_lossy());
        if self.op.is_some() || !self.second_click(&key, cx) {
            return;
        }
        let done = t!("extensions-done-removed", name = name.as_str());
        self.op_doing = Some(t!("extensions-removing"));
        self.run_op(name, done, move || mirror::remove_skill(&path), None, cx);
    }

    /// Removes the skills.sh skill `skill_id` from where Install puts it for `at`.
    pub(super) fn remove_listed_skill(
        &mut self,
        skill_id: String,
        at: mirror::Where,
        cx: &mut Context<Self>,
    ) {
        // A skill for the user is in the home folder, which needs no project.
        let Some(dir) = self
            .cwd
            .clone()
            .or_else(|| (at == mirror::Where::User).then(PathBuf::new))
        else {
            return;
        };
        if self.op.is_some() || !self.second_click(&remove_key("skill", &skill_id), cx) {
            return;
        }
        let done = t!("extensions-done-removed", name = skill_id.as_str());
        self.op_doing = Some(t!("extensions-removing"));
        let id = skill_id.clone();
        self.run_op(
            skill_id,
            done,
            move || {
                let path = mirror::installed_skill(&id, at, &dir)
                    .ok_or_else(|| anyhow::anyhow!("{id} is not installed there"))?;
                mirror::remove_skill(&path)
            },
            None,
            cx,
        );
    }

    /// Update (when `update` is set) and Remove for something installed, or
    /// what is running on it. `key` is what [`Self::second_click`] knows it by.
    pub(super) fn manage_buttons(
        &self,
        id: &str,
        name: &str,
        key: &str,
        update: Option<Act>,
        remove: Act,
        cx: &mut Context<Self>,
    ) -> Div {
        let row = div().flex().flex_wrap().items_center().gap(ui::sp(8.));
        if let Some(word) = self.doing(name) {
            return row
                .ty(Type::Body)
                .text_color(theme::text_subtle())
                .child(ui::spinner(14., theme::text_faint()))
                .child(word);
        }
        let free = self.op.is_none();
        let confirming = self.confirm_remove.as_deref() == Some(key);
        row.children(update.map(|update| {
            ui::button_with(
                SharedString::from(format!("{id}-update")),
                Some("refresh01"),
                t!("extensions-update"),
                ButtonKind::Outline,
                free,
            )
            .tooltip(ui::tip_text(t!("extensions-update-tip")))
            .when(free, |b| {
                // action: none, acts on the installed item this tab shows.
                b.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    update(this, cx)
                }))
            })
        }))
        .child(
            ui::button_with(
                SharedString::from(format!("{id}-remove")),
                Some("delete02"),
                if confirming {
                    t!("extensions-fix-remove-confirm")
                } else {
                    t!("extensions-fix-remove")
                },
                ButtonKind::Danger,
                free,
            )
            .when(free, |b| {
                // action: none, acts on the installed item this tab shows.
                b.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    remove(this, cx)
                }))
            }),
        )
    }
}

/// What [`ExtensionsView::second_click`] knows a Remove by.
pub(super) fn remove_key(kind: &str, id: &str) -> String {
    format!("{kind}:{id}")
}

/// `posthog@claude-plugins-official` → `posthog`: what a notice calls it.
pub(super) fn plugin_name(id: &str) -> String {
    id.split('@').next().unwrap_or(id).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_is_named_without_its_marketplace() {
        assert_eq!(plugin_name("posthog@claude-plugins-official"), "posthog");
        assert_eq!(plugin_name("local"), "local");
    }
}
