//! The look in `arakun settings`: every choice in Customize by name, a color
//! scheme made from colors, and a whole `arakun:look/v1:` line. A change goes
//! the way a click in Customize goes, so an open panel shows it.
//!
//! The colors and the shape are kept in `palettes.json`. While Customize is
//! open it holds its own copy and saves it, so a change goes through the
//! panel then; otherwise it is saved here.

use gpui::{Context, Window};

use super::Shell;
use crate::customize_view::CustomizeEvent;
use crate::palettes::Saved;
use crate::settings_registry::Id;
use crate::sidebar::{Collapse, Density, Preset, Side, Style, Variant};
use crate::theme::{self, Contrast, DiffPalette, Grays, Palette};
use crate::ui::TypeScale;

use super::settings_cli::{number, on_off, pick, switch, word, words};

/// A row of the look.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum LookRow {
    /// The whole look as one line.
    Line,
    Scheme,
    Mode,
    Contrast,
    Grays,
    Diff,
    Corners,
    Spacing,
    WindowGap,
    TextSize,
    Glass,
    SidebarPreset,
    SidebarStyle,
    SidebarRows,
    SidebarSide,
    SidebarHidden,
    SidebarCounters,
    SidebarShortcuts,
}

impl LookRow {
    pub(super) const ALL: [LookRow; 18] = [
        LookRow::Line,
        LookRow::Scheme,
        LookRow::Mode,
        LookRow::Contrast,
        LookRow::Grays,
        LookRow::Diff,
        LookRow::Corners,
        LookRow::Spacing,
        LookRow::WindowGap,
        LookRow::TextSize,
        LookRow::Glass,
        LookRow::SidebarPreset,
        LookRow::SidebarStyle,
        LookRow::SidebarRows,
        LookRow::SidebarSide,
        LookRow::SidebarHidden,
        LookRow::SidebarCounters,
        LookRow::SidebarShortcuts,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            LookRow::Line => "look",
            LookRow::Scheme => "look-scheme",
            LookRow::Mode => "look-mode",
            LookRow::Contrast => "look-contrast",
            LookRow::Grays => "look-grays",
            LookRow::Diff => "look-diff",
            LookRow::Corners => "look-corners",
            LookRow::Spacing => "look-spacing",
            LookRow::WindowGap => "look-window-gap",
            LookRow::TextSize => "look-text-size",
            LookRow::Glass => "look-glass",
            LookRow::SidebarPreset => "sidebar-preset",
            LookRow::SidebarStyle => "sidebar-style",
            LookRow::SidebarRows => "sidebar-rows",
            LookRow::SidebarSide => "sidebar-side",
            LookRow::SidebarHidden => "sidebar-when-hidden",
            LookRow::SidebarCounters => "sidebar-counters",
            LookRow::SidebarShortcuts => "sidebar-shortcuts",
        }
    }

    /// Where it is, in English like the rest of the command line.
    pub(super) fn place(self) -> &'static str {
        match self {
            LookRow::Line => "Customize: Export and Import",
            LookRow::Scheme => "Customize: Colors: Color scheme",
            LookRow::Mode => "Customize: Colors: Mode",
            LookRow::Contrast => "Customize: Colors: Contrast",
            LookRow::Grays => "Customize: Colors: Grays",
            LookRow::Diff => "Customize: Colors: Diff colors",
            LookRow::Corners => "Customize: Shape: Corners",
            LookRow::Spacing => "Customize: Shape: Spacing",
            LookRow::WindowGap => "Customize: Shape: Window gap",
            LookRow::TextSize => "Customize: Shape: Text size",
            LookRow::Glass => "Customize: Shape: Glass",
            LookRow::SidebarPreset => "Customize: Sidebar: Start from",
            LookRow::SidebarStyle => "Customize: Sidebar: Style",
            LookRow::SidebarRows => "Customize: Sidebar: Rows",
            LookRow::SidebarSide => "Customize: Sidebar: Side",
            LookRow::SidebarHidden => "Customize: Sidebar: When hidden",
            LookRow::SidebarCounters => "Customize: Sidebar: Counters",
            LookRow::SidebarShortcuts => "Customize: Sidebar: Shortcuts",
        }
    }

    /// The row of Settings that opens the part of Customize it is in, so
    /// `ls` lists it there.
    pub(super) fn under(self) -> Id {
        match self {
            LookRow::Line
            | LookRow::Scheme
            | LookRow::Mode
            | LookRow::Contrast
            | LookRow::Grays
            | LookRow::Diff => Id::Colors,
            LookRow::Corners
            | LookRow::Spacing
            | LookRow::WindowGap
            | LookRow::TextSize
            | LookRow::Glass => Id::Shape,
            _ => Id::SidebarLook,
        }
    }

    pub(super) fn named(name: &str) -> Option<LookRow> {
        LookRow::ALL.into_iter().find(|r| r.name() == name)
    }
}

const MODES: &[(&str, bool)] = &[("dark", false), ("light", true)];
const CONTRASTS: &[(&str, Contrast)] = &[
    ("system", Contrast::System),
    ("standard", Contrast::Standard),
    ("high", Contrast::High),
];
const GRAYS: &[(&str, Grays)] = &[
    ("balanced", Grays::Balanced),
    ("crisp", Grays::Crisp),
    ("soft", Grays::Soft),
];
const DIFFS: &[(&str, DiffPalette)] = &[
    ("default", DiffPalette::Default),
    ("colorblind", DiffPalette::Colorblind),
    ("high-contrast", DiffPalette::HighContrast),
];
const TEXT_SIZES: &[(&str, TypeScale)] = &[
    ("compact", TypeScale::Compact),
    ("comfortable", TypeScale::Comfortable),
];
const PRESETS: &[(&str, Preset)] = &[
    ("needs-you", Preset::NeedsYou),
    ("switcher", Preset::Switcher),
    ("view-strip", Preset::ViewStrip),
];
const VARIANTS: &[(&str, Variant)] = &[
    ("card", Variant::Card),
    ("flush", Variant::Flush),
    ("floating", Variant::Floating),
];
const DENSITIES: &[(&str, Density)] = &[
    ("compact", Density::Compact),
    ("normal", Density::Normal),
    ("roomy", Density::Roomy),
];
const SIDES: &[(&str, Side)] = &[("left", Side::Left), ("right", Side::Right)];
const HIDDEN: &[(&str, Collapse)] = &[
    ("hides", Collapse::Hide),
    ("icons", Collapse::Icons),
    ("never", Collapse::Never),
];

/// The sliders' ranges and steps, as Customize has them.
const CORNERS: (u32, u32) = (0, 200);
const SPACING: (u32, u32) = (60, 160);
const WINDOW_GAP: (u32, u32) = (0, 20);

/// What `look-scheme` takes besides a scheme's id or name.
const FROM_COLORS: &str = "hue=0-360 tint=0-60 background=3-16 accent=#rrggbb [name=…]";

/// A percent in steps of 5, as the sliders move, as a scale.
fn scale(pct: u32) -> f32 {
    ((pct as f32 / 5.).round() * 5.) / 100.
}

fn pct(scale: f32) -> String {
    format!("{:.0}", scale * 100.)
}

/// The scheme in `saved` that `value` names, by id or by name.
fn scheme_named(saved: &Saved, value: &str) -> Option<Palette> {
    let value = value.trim();
    saved
        .all()
        .into_iter()
        .find(|p| p.id == value || p.name.eq_ignore_ascii_case(value))
}

/// A color scheme from `hue=… tint=… background=… accent=… name=…`, each
/// left out taken from `base`; None when `value` isn't that form. Tint and
/// background are percents, as Customize shows them.
fn scheme_from_colors(value: &str, base: &Palette) -> Option<Result<Palette, String>> {
    if !value.contains('=') {
        return None;
    }
    let mut p = Palette {
        id: String::new(),
        name: "Custom".into(),
        ..base.clone()
    };
    let mut name = Vec::new();
    let mut in_name = false;
    for part in value.split_whitespace() {
        let Some((key, v)) = part.split_once('=') else {
            // A name of several words.
            if in_name {
                name.push(part);
                continue;
            }
            return Some(Err(format!("takes {FROM_COLORS}, not {part:?}")));
        };
        in_name = false;
        let num = |range: (f32, f32)| {
            v.trim_end_matches('%')
                .parse::<f32>()
                .ok()
                .filter(|n| n.is_finite() && (range.0..=range.1).contains(n))
                .ok_or_else(|| format!("{key} takes {} to {}, not {v:?}", range.0, range.1))
        };
        let set = match key {
            "hue" => num((0., 360.)).map(|n| p.hue = n),
            "tint" => num((0., 60.)).map(|n| p.tint = n / 100.),
            "background" | "bg" => num((3., 16.)).map(|n| p.bg = n / 100.),
            "accent" => u32::from_str_radix(v.trim_start_matches('#'), 16)
                .ok()
                .filter(|_| v.trim_start_matches('#').len() == 6)
                .map(|n| p.accent = n)
                .ok_or_else(|| format!("accent takes a color as #rrggbb, not {v:?}")),
            "name" => {
                in_name = true;
                name.push(v);
                Ok(())
            }
            _ => Err(format!("takes {FROM_COLORS}, not {key:?}")),
        };
        if let Err(e) = set {
            return Some(Err(e));
        }
    }
    let name = name.join(" ");
    if !name.trim().is_empty() {
        p.name = name.trim().to_string();
    }
    Some(Ok(p.clamped()))
}

impl Shell {
    /// The Customize panel, open or sliding out: it holds the colors and the
    /// shape while it is there.
    fn customize_view(&self) -> Option<gpui::Entity<crate::customize_view::CustomizeView>> {
        self.panel
            .customize
            .as_ref()
            .map(|(view, _)| view.clone())
            .or_else(|| self.panel.leaving_customize.clone())
    }

    /// The colors and the shape as they are now.
    pub(super) fn palettes_now(&self, cx: &gpui::App) -> Saved {
        match self.customize_view() {
            Some(view) => view.read(cx).saved().clone(),
            None => crate::palettes::load(),
        }
    }

    /// Changes the colors or the shape, shows it and saves it.
    fn change_palettes(&mut self, change: impl FnOnce(&mut Saved), cx: &mut Context<Self>) {
        if let Some(view) = self.customize_view() {
            view.update(cx, |v, cx| v.change_saved(change, cx));
            return;
        }
        let mut saved = crate::palettes::load();
        change(&mut saved);
        // A failed save is logged; the look is in use either way.
        crate::palettes::store_version(&saved, crate::palettes::next_version());
        crate::palettes::apply(&saved);
        cx.refresh_windows();
    }

    fn change_sidebar_style(&mut self, f: impl FnOnce(&mut Style), cx: &mut Context<Self>) {
        let mut style = self.sidebar.style;
        f(&mut style);
        self.change_sidebar(cx, |s| s.style = style);
    }

    /// What a row of the look holds and what it takes.
    pub(super) fn look_value(&self, row: LookRow, cx: &gpui::App) -> (String, String) {
        let saved = self.palettes_now(cx);
        let style = self.sidebar.style;
        match row {
            LookRow::Line => (
                self.look_now(&saved).encode(),
                "an arakun:look/v1: line".into(),
            ),
            LookRow::Scheme => {
                let ids: Vec<String> = saved.all().into_iter().map(|p| p.id).collect();
                (
                    saved.active().id,
                    format!("{}, a name, or {FROM_COLORS}", ids.join(" | ")),
                )
            }
            LookRow::Mode => (word(MODES, &saved.light), words(MODES)),
            LookRow::Contrast => (
                word(CONTRASTS, &theme::contrast_setting()),
                words(CONTRASTS),
            ),
            LookRow::Grays => (word(GRAYS, &theme::grays()), words(GRAYS)),
            LookRow::Diff => (word(DIFFS, &theme::diff_palette()), words(DIFFS)),
            LookRow::Corners => (
                pct(saved.radius),
                format!("{} to {} (percent)", CORNERS.0, CORNERS.1),
            ),
            LookRow::Spacing => (
                pct(saved.space),
                format!("{} to {} (percent)", SPACING.0, SPACING.1),
            ),
            LookRow::WindowGap => (
                format!("{:.0}", saved.window_gap),
                format!("{} to {} (px)", WINDOW_GAP.0, WINDOW_GAP.1),
            ),
            LookRow::TextSize => (
                word(TEXT_SIZES, &crate::ui::type_scale()),
                words(TEXT_SIZES),
            ),
            LookRow::Glass => (on_off(theme::glass_chosen()), "on | off".into()),
            LookRow::SidebarPreset => (
                self.sidebar_preset()
                    .map_or_else(|| "custom".into(), |p| word(PRESETS, &p)),
                words(PRESETS),
            ),
            LookRow::SidebarStyle => (word(VARIANTS, &style.variant), words(VARIANTS)),
            LookRow::SidebarRows => (word(DENSITIES, &style.density), words(DENSITIES)),
            LookRow::SidebarSide => (word(SIDES, &style.side), words(SIDES)),
            LookRow::SidebarHidden => (word(HIDDEN, &style.collapse), words(HIDDEN)),
            LookRow::SidebarCounters => (on_off(style.badges), "on | off".into()),
            LookRow::SidebarShortcuts => (on_off(style.shortcuts), "on | off".into()),
        }
    }

    /// The whole look, as Export puts it in a line with every part.
    fn look_now(&self, saved: &Saved) -> crate::look::Look {
        crate::look::Look {
            colors: Some(crate::look::Colors {
                palette: saved.active(),
                light: saved.light,
                grays: theme::grays().id().into(),
                diff: theme::diff_palette().id().into(),
            }),
            shape: Some(crate::look::Shape {
                radius: saved.radius,
                space: saved.space,
                window_gap: saved.window_gap,
                text: crate::ui::type_scale().id().into(),
                glass: theme::glass_chosen(),
            }),
            sidebar: serde_json::to_value(&self.sidebar).ok(),
        }
    }

    /// Changes a row of the look as Customize does.
    pub(super) fn set_look(
        &mut self,
        row: LookRow,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let value = value.trim();
        match row {
            LookRow::Line => {
                let look = crate::look::Look::decode(value)
                    .ok_or("takes an arakun:look/v1: line, as Customize › Export copies it")?;
                self.apply_look(look, window, cx);
            }
            LookRow::Scheme => self.set_scheme(value, cx)?,
            LookRow::Mode => {
                let light = pick(MODES, value)?;
                self.change_palettes(|s| s.light = light, cx);
            }
            LookRow::Contrast => {
                let c = pick(CONTRASTS, value)?;
                self.customize_event(&CustomizeEvent::Contrast(c), window, cx);
            }
            LookRow::Grays => {
                let g = pick(GRAYS, value)?;
                self.customize_event(&CustomizeEvent::Grays(g), window, cx);
            }
            LookRow::Diff => {
                let d = pick(DIFFS, value)?;
                self.customize_event(&CustomizeEvent::DiffPalette(d), window, cx);
            }
            LookRow::Corners => {
                let r = scale(number(value, CORNERS)?);
                self.change_palettes(|s| s.radius = r, cx);
            }
            LookRow::Spacing => {
                let sp = scale(number(value, SPACING)?);
                self.change_palettes(|s| s.space = sp, cx);
            }
            LookRow::WindowGap => {
                let gap = number(value, WINDOW_GAP)? as f32;
                self.change_palettes(|s| s.window_gap = gap, cx);
            }
            LookRow::TextSize => {
                let t = pick(TEXT_SIZES, value)?;
                self.customize_event(&CustomizeEvent::TypeScale(t), window, cx);
            }
            LookRow::Glass => {
                let on = switch(value)?;
                self.customize_event(&CustomizeEvent::Glass(on), window, cx);
            }
            LookRow::SidebarPreset => {
                let p = pick(PRESETS, value)?;
                self.apply_sidebar_preset(p, cx);
            }
            LookRow::SidebarStyle => {
                let v = pick(VARIANTS, value)?;
                self.change_sidebar_style(|s| s.variant = v, cx);
            }
            LookRow::SidebarRows => {
                let v = pick(DENSITIES, value)?;
                self.change_sidebar_style(|s| s.density = v, cx);
            }
            LookRow::SidebarSide => {
                let v = pick(SIDES, value)?;
                self.change_sidebar_style(|s| s.side = v, cx);
            }
            LookRow::SidebarHidden => {
                let v = pick(HIDDEN, value)?;
                self.change_sidebar_style(|s| s.collapse = v, cx);
            }
            LookRow::SidebarCounters => {
                let on = switch(value)?;
                self.change_sidebar_style(|s| s.badges = on, cx);
            }
            LookRow::SidebarShortcuts => {
                let on = switch(value)?;
                self.change_sidebar_style(|s| s.shortcuts = on, cx);
            }
        }
        if let Some(view) = self.customize_view() {
            view.update(cx, |_, cx| cx.notify());
        }
        Ok(())
    }

    /// Uses a scheme by id or name, a pasted `arakun:palette/v1:` line, or
    /// one made from colors, which is added to the user's own.
    fn set_scheme(&mut self, value: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let saved = self.palettes_now(cx);
        if let Some(p) = scheme_named(&saved, value) {
            self.change_palettes(|s| s.current = p.id, cx);
            return Ok(());
        }
        let made = match scheme_from_colors(value, &saved.active()) {
            Some(made) => made?,
            None => Palette::from_share_code(value).ok_or_else(|| {
                format!("no color scheme is named {value:?}; arakun settings get look-scheme lists the ids, or give {FROM_COLORS}")
            })?,
        };
        self.change_palettes(
            |s| {
                crate::look::adopt_palette(s, &made);
            },
            cx,
        );
        Ok(())
    }

    /// Uses every part a look line holds, as Import does with all chosen.
    fn apply_look(&mut self, look: crate::look::Look, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(c) = &look.colors {
            self.change_palettes(
                |s| {
                    crate::look::adopt_palette(s, &c.palette);
                    s.light = c.light;
                },
                cx,
            );
            self.customize_event(&CustomizeEvent::Grays(c.grays()), window, cx);
            self.customize_event(&CustomizeEvent::DiffPalette(c.diff()), window, cx);
        }
        if let Some(sh) = &look.shape {
            self.change_palettes(
                |s| {
                    s.radius = sh.radius;
                    s.space = sh.space;
                    s.window_gap = sh.window_gap;
                },
                cx,
            );
            self.customize_event(&CustomizeEvent::TypeScale(sh.text()), window, cx);
            self.customize_event(&CustomizeEvent::Glass(sh.glass), window, cx);
        }
        if let Some(layout) = look.sidebar {
            self.customize_event(&CustomizeEvent::ImportLayout(layout), window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_look_row_has_a_name_of_its_own() {
        let mut names: Vec<&str> = LookRow::ALL.iter().map(|r| r.name()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), LookRow::ALL.len());
        for r in LookRow::ALL {
            assert_eq!(LookRow::named(r.name()), Some(r));
        }
    }

    #[test]
    fn a_percent_moves_in_the_sliders_steps() {
        assert_eq!(scale(150), 1.5);
        assert_eq!(scale(83), 0.85);
        assert_eq!(pct(1.25), "125");
    }

    #[test]
    fn a_scheme_is_found_by_id_or_name() {
        let saved = Saved::default();
        assert_eq!(scheme_named(&saved, "forest").unwrap().id, "forest");
        assert_eq!(scheme_named(&saved, "arakun night").unwrap().id, "night");
        assert!(scheme_named(&saved, "sunset").is_none());
    }

    #[test]
    fn a_scheme_is_made_from_colors() {
        let base = Palette::black();
        let p = scheme_from_colors("hue=265 tint=32 accent=#ff7a59 name=Late sunset", &base)
            .unwrap()
            .unwrap();
        assert_eq!(p.hue, 265.);
        assert!((p.tint - 0.32).abs() < 1e-6);
        assert_eq!(p.bg, base.bg);
        assert_eq!(p.accent, 0xff7a59);
        assert_eq!(p.name, "Late sunset");
        assert_eq!(p.id, "");

        assert!(scheme_from_colors("forest", &base).is_none());
        let err = |v: &str| scheme_from_colors(v, &base).unwrap().unwrap_err();
        assert!(err("tint=90").contains("tint takes 0 to 60"));
        assert!(err("accent=red").contains("#rrggbb"));
        assert!(err("hue=10 glow=3").contains("glow"));
    }

    #[test]
    fn a_choice_reads_as_its_word() {
        assert_eq!(word(DIFFS, &DiffPalette::HighContrast), "high-contrast");
        assert_eq!(pick(HIDDEN, "icons"), Ok(Collapse::Icons));
        assert_eq!(word(MODES, &true), "light");
    }
}
