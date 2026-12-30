//! What the person pinned: a palette row (Alt+P in the palette), or a link,
//! a command or a file added in Customize > Sidebar. Shown at the top of the
//! palette and of the sidebar, opened with Ctrl+Alt+1..9. Kept in `pins.json`
//! next to the state; the only place pins live.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// One pinned thing: what kind it is, its id within that kind, and how it reads.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pin {
    pub kind: String,
    pub id: String,
    pub label: String,
}

impl Pin {
    pub fn key(&self) -> String {
        format!("{}:{}", self.kind, self.id)
    }

    /// A web page; `id` is its address.
    pub fn url(label: String, url: String) -> Self {
        Pin {
            kind: "url".into(),
            id: url,
            label,
        }
    }

    /// A shell command run in a new terminal of the active environment.
    /// Not `command`: that kind is a palette command.
    pub fn shell(label: String, command: String) -> Self {
        Pin {
            kind: "shell".into(),
            id: command,
            label,
        }
    }

    /// A file, by path, as the palette's file rows are keyed.
    pub fn file(label: String, path: &std::path::Path) -> Self {
        Pin {
            kind: "file".into(),
            id: path.display().to_string(),
            label,
        }
    }

    /// What a pin opens when it is not a palette row: those are found by
    /// their key among the palette's rows instead.
    pub fn target(&self) -> Option<super::Target> {
        match self.kind.as_str() {
            "file" => Some(super::Target::File {
                path: PathBuf::from(&self.id),
                line: None,
            }),
            // Kept as typed: give it a scheme as the address bar would, for
            // the desktop's browser.
            "url" => Some(super::Target::Url(crate::browser::url::from_input(
                &self.id,
            ))),
            "shell" => Some(super::Target::Shell(self.id.clone())),
            _ => None,
        }
    }

    /// The icon of a pin that is not a palette row.
    pub fn own_icon(&self) -> Option<&'static str> {
        match self.kind.as_str() {
            "file" => Some("folder01"),
            "url" => Some("globe"),
            "shell" => Some("computer-terminal01"),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pins {
    #[serde(default)]
    pub items: Vec<Pin>,
}

/// Ctrl+Alt+1..9 reach this many.
pub const MAX: usize = 9;

impl Pins {
    pub fn has(&self, key: &str) -> bool {
        self.items.iter().any(|p| p.key() == key)
    }

    /// Pins it at the end, or unpins it when already pinned. Returns whether
    /// it is pinned now. Past `MAX` nothing new is added.
    pub fn toggle(&mut self, pin: Pin) -> bool {
        let key = pin.key();
        if let Some(i) = self.items.iter().position(|p| p.key() == key) {
            self.items.remove(i);
            return false;
        }
        if self.items.len() >= MAX {
            return false;
        }
        self.items.push(pin);
        true
    }

    /// Pins it at the end unless it is pinned already. False when it was, or
    /// when there are `MAX` pins.
    pub fn add(&mut self, pin: Pin) -> bool {
        if self.has(&pin.key()) {
            return false;
        }
        self.toggle(pin)
    }

    /// Takes pins kept elsewhere by an older Arakun, after the ones here. All
    /// of them, even past `MAX`: they are the person's own, and only
    /// the first nine have a shortcut. Returns whether any were new.
    pub fn adopt(&mut self, pins: Vec<Pin>) -> bool {
        let before = self.items.len();
        for pin in pins {
            if !self.has(&pin.key()) {
                self.items.push(pin);
            }
        }
        self.items.len() > before
    }

    /// Moves the pin at `from` one step (`-1` up, `1` down).
    pub fn nudge(&mut self, key: &str, delta: isize) -> bool {
        let Some(i) = self.items.iter().position(|p| p.key() == key) else {
            return false;
        };
        let j = i as isize + delta;
        if j < 0 || j as usize >= self.items.len() {
            return false;
        }
        self.items.swap(i, j as usize);
        true
    }

    pub fn load() -> Self {
        let mut pins = Self::read(&file());
        pins.migrate();
        pins
    }

    /// Pins of rows that are gone open what took their place. A view's id is
    /// its label, and Extensions is now Marketplace. The Marketplace and
    /// Automations commands were the same as their views, and the layout
    /// switches the same as the toggle commands.
    fn migrate(&mut self) {
        // From kind and id, to kind, id and label.
        const MOVED: &[[&str; 5]] = &[
            ["view", "extensions", "view", "marketplace", "Marketplace"],
            [
                "command",
                "extensions",
                "view",
                "marketplace",
                "Marketplace",
            ],
            [
                "command",
                "automations",
                "view",
                "automations",
                "Automations",
            ],
            [
                "setting",
                "dock",
                "command",
                "toggle-dock",
                // l10n: stored in pins.json; the palette shows the row's own title
                "Toggle terminal dock",
            ],
            [
                "setting",
                "sidebar",
                "command",
                "toggle-sidebar",
                // l10n: stored in pins.json; the palette shows the row's own title
                "Toggle sidebar",
            ],
            [
                "setting",
                "panel",
                "command",
                "toggle-panel",
                // l10n: stored in pins.json; the palette shows the row's own title
                "Toggle workspace panel",
            ],
            [
                "setting",
                "subagents",
                "command",
                "toggle-subagents",
                // l10n: stored in pins.json; the palette shows the row's own title
                "Toggle session tab",
            ],
        ];
        for pin in &mut self.items {
            if let Some([_, _, kind, id, label]) =
                MOVED.iter().find(|m| pin.kind == m[0] && pin.id == m[1])
            {
                pin.kind = (*kind).into();
                pin.id = (*id).into();
                pin.label = (*label).into();
            }
        }
        // Two old pins may now be the same one.
        let mut seen = std::collections::HashSet::new();
        self.items.retain(|p| seen.insert(p.key()));
    }

    pub fn save(&self) {
        self.write(&file());
    }

    fn read(path: &std::path::Path) -> Self {
        crate::stored::load(path).unwrap_or_default()
    }

    fn write(&self, path: &std::path::Path) {
        if let Ok(bytes) = crate::stored::to_bytes(self) {
            // l10n: a log line
            crate::stored::write_soon(path, bytes, "could not save the pins");
        }
    }
}

fn file() -> PathBuf {
    crate::paths::store(crate::paths::PINS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pin(id: &str) -> Pin {
        Pin {
            kind: "view".into(),
            id: id.into(),
            label: id.into(),
        }
    }

    #[test]
    fn an_extensions_pin_opens_the_marketplace() {
        let mut p = Pins::default();
        p.toggle(Pin {
            kind: "view".into(),
            id: "extensions".into(),
            label: "Extensions".into(),
        });
        p.toggle(pin("github"));
        p.migrate();
        assert!(p.has("view:marketplace"));
        assert!(!p.has("view:extensions"));
        assert_eq!(p.items[0].label, "Marketplace");
        assert!(p.has("view:github"), "other pins stay as they were");
    }

    #[test]
    fn pins_of_removed_rows_open_what_replaced_them() {
        let mut p = Pins::default();
        for (kind, id) in [
            ("command", "extensions"),
            ("view", "marketplace"),
            ("setting", "dock"),
            ("setting", "redacted"),
        ] {
            p.toggle(Pin {
                kind: kind.into(),
                id: id.into(),
                label: id.into(),
            });
        }
        p.migrate();
        let keys: Vec<String> = p.items.iter().map(Pin::key).collect();
        assert_eq!(
            keys,
            [
                "view:marketplace",
                "command:toggle-dock",
                "setting:redacted"
            ]
        );
    }

    #[test]
    fn toggling_pins_and_unpins() {
        let mut p = Pins::default();
        assert!(p.toggle(pin("github")));
        assert!(p.has("view:github"));
        assert!(!p.toggle(pin("github")));
        assert!(!p.has("view:github"));
    }

    #[test]
    fn no_more_than_nine() {
        let mut p = Pins::default();
        for i in 0..12 {
            p.toggle(pin(&i.to_string()));
        }
        assert_eq!(p.items.len(), MAX);
    }

    #[test]
    fn adding_never_unpins() {
        let mut p = Pins::default();
        assert!(p.add(Pin::url("Docs".into(), "https://example.com".into())));
        assert!(!p.add(Pin::url("Docs".into(), "https://example.com".into())));
        assert!(p.has("url:https://example.com"));
    }

    #[test]
    fn old_sidebar_pins_join_past_nine() {
        let mut p = Pins::default();
        for i in 0..MAX {
            p.toggle(pin(&i.to_string()));
        }
        let moved = vec![
            Pin::shell("Build".into(), "make".into()),
            pin("0"),
            Pin::file("a.rs".into(), std::path::Path::new("/p/a.rs")),
        ];
        assert!(p.adopt(moved.clone()));
        assert_eq!(p.items.len(), MAX + 2, "the one already pinned stays once");
        assert!(p.has("shell:make") && p.has("file:/p/a.rs"));
        assert!(!p.adopt(moved));
    }

    #[test]
    fn own_pins_open_without_the_palette() {
        use super::super::Target;
        let url = Pin::url("Docs".into(), "example.com".into());
        assert!(matches!(url.target(), Some(Target::Url(u)) if u.starts_with("https://")));
        let sh = Pin::shell("Build".into(), "make".into());
        assert!(matches!(sh.target(), Some(Target::Shell(c)) if c == "make"));
        assert!(pin("notes").target().is_none(), "a view is a palette row");
    }

    #[test]
    fn reordering() {
        let mut p = Pins::default();
        for id in ["a", "b", "c"] {
            p.toggle(pin(id));
        }
        assert!(p.nudge("view:c", -1));
        assert_eq!(
            p.items.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(),
            ["a", "c", "b"]
        );
        assert!(!p.nudge("view:a", -1));
    }

    #[test]
    fn pins_persist() {
        let dir = std::env::temp_dir().join(format!("arakun-pins-{}", std::process::id()));
        let path = dir.join("pins.json");
        let mut p = Pins::default();
        p.toggle(pin("notes"));
        p.write(&path);
        assert_eq!(Pins::read(&path), p);
        // On disk before the file is broken by hand below.
        crate::durable::flush();
        // A missing or broken file reads as no pins, and a broken one is
        // kept beside the next save.
        std::fs::write(&path, b"{nope").unwrap();
        assert_eq!(Pins::read(&path), Pins::default());
        p.write(&path);
        assert_eq!(Pins::read(&path), p);
        assert_eq!(crate::stored::tests::kept(&path).as_deref(), Some("{nope"));
        crate::durable::flush();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_of_every_release_loads_in_full() {
        crate::stored::tests::every_release_as::<Pins>("pins.json");
    }
}
