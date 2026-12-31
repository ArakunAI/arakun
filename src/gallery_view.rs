//! The Design system tab: every token and component of `ui` and `theme` on
//! one page, live. It is the full preview of the Customize panel: a change
//! there shows here on every component at once.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use crate::t;
use crate::theme::{self, FontSans as _};
use crate::ui::{self, AreaChart, ButtonKind, Series, Tone, Type, Typography as _};

pub struct GalleryView {
    chart: Entity<AreaChart>,
    chips: [bool; 4],
    switches: [bool; 2],
    radio: usize,
    segment: usize,
    /// The gliding sample's fill, on its way to `segment`.
    glide: ui::SegmentGlide<usize>,
    step: usize,
    /// The step slider's fill, on its way to `step`.
    step_glide: ui::motion::Glide<usize>,
    tab: usize,
    focus: FocusHandle,
    scroll: ScrollHandle,
}

/// Thirty days of made-up usage: two waves that drift apart.
fn demo_series() -> (Vec<Series>, Vec<SharedString>, Vec<Option<SharedString>>) {
    let n = 30;
    let wave = |i: usize, f: f64, phase: f64, base: f64, amp: f64| {
        (base + amp * ((i as f64 * f + phase).sin() * 0.5 + 0.5) * (0.6 + i as f64 / n as f64))
            .max(0.)
    };
    let a: Vec<f64> = (0..n)
        .map(|i| {
            if i < 6 {
                0.
            } else {
                wave(i, 0.55, 0.3, 20., 180.)
            }
        })
        .collect();
    let b: Vec<f64> = (0..n).map(|i| wave(i, 0.31, 2.1, 4., 60.)).collect();
    let labels = (0..n)
        .map(|i| t!("gallery-chart-day", day = i + 1))
        .collect();
    let notes = (0..n)
        .map(|i| {
            Some(t!(
                "gallery-chart-note",
                millions = format!("{}", ((a[i] + b[i]) * 1.4).round())
            ))
        })
        .collect();
    (
        vec![
            Series {
                name: "Droid".into(),
                color: theme::mix(0.72),
                values: a,
            },
            Series {
                // l10n: an agent's name, which stays as it is.
                name: "Claude Code".into(),
                color: gpui::rgb(0xd97757).into(),
                values: b,
            },
        ],
        labels,
        notes,
    )
}

/// Hands the chart its made-up data. The Droid line's gray comes from the
/// mode and palette in use, so this runs on every render too; the chart
/// repaints only when something changed.
fn set_demo(c: &mut AreaChart, cx: &mut Context<AreaChart>) {
    let (series, labels, notes) = demo_series();
    let usd: ui::Format = Rc::new(|v| format!("${v:.2}"));
    let short: ui::Format = Rc::new(|v| format!("${v:.0}"));
    c.set(
        series,
        labels,
        vec!["Oct 1".into(), "Oct 15".into(), "Oct 30".into()],
        notes,
        usd,
        short,
        cx,
    );
}

impl GalleryView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let chart = cx.new(|cx| {
            let mut c = AreaChart::new(200.);
            set_demo(&mut c, cx);
            c
        });
        Self {
            chart,
            chips: [true, false, false, true],
            switches: [true, false],
            radio: 1,
            segment: 0,
            glide: ui::SegmentGlide::default(),
            step: 2,
            step_glide: ui::motion::Glide::default(),
            tab: 0,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
    }
}

impl gpui::Focusable for GalleryView {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

// ---- layout helpers --------------------------------------------------------------

/// A titled block of the page with a line about what it is for.
fn section(title: &str, about: &str, body: impl IntoElement) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(16.))
        .pt(crate::ui::sp(28.))
        .border_t_1()
        .border_color(theme::border_subtle())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(crate::ui::sp(4.))
                .child(ui::text(Type::Title, theme::text(), title.to_string()))
                .child(ui::text(
                    Type::Body,
                    theme::text_subtle(),
                    about.to_string(),
                )),
        )
        .child(body)
        .into_any_element()
}

/// A labeled specimen inside a section.
fn specimen(label: &str, body: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(crate::ui::sp(8.))
        .child(ui::overline(label))
        .child(body)
}

fn row() -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(crate::ui::sp(8.))
}

/// A color chip with its role name and where it comes from.
fn swatch(name: &str, note: &str, color: Hsla) -> AnyElement {
    div()
        .w(px(132.))
        .flex()
        .flex_col()
        .gap(crate::ui::sp(6.))
        .child(
            div()
                .h(px(48.))
                .rounded(crate::ui::rad(ui::RADIUS))
                .border_1()
                .border_color(theme::border())
                .bg(theme::background())
                .child(
                    div()
                        .size_full()
                        .rounded(crate::ui::rad(ui::RADIUS))
                        .bg(color),
                ),
        )
        .child(ui::text(Type::Label, theme::text(), name.to_string()))
        .child(ui::text(
            Type::Caption,
            theme::text_faint(),
            note.to_string(),
        ))
        .into_any_element()
}

/// A floating surface like the menus use, for showing pieces in context.
fn panel(width: f32) -> gpui::Div {
    div()
        .w(px(width))
        .p(crate::ui::sp(4.))
        .flex()
        .flex_col()
        .gap(crate::ui::sp(1.))
        .bg(theme::dialog())
        .border_1()
        .border_color(theme::border())
        .rounded(crate::ui::rad(ui::RADIUS_LG))
        .shadow_xl()
}

impl Render for GalleryView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.chart.update(cx, set_demo);
        let r = theme::grays().ramp();

        let header = div()
            .flex_none()
            .px(crate::ui::sp(ui::PAGE_PAD))
            .pt(crate::ui::sp(ui::PAGE_PAD))
            .pb(crate::ui::sp(16.))
            .child(ui::page_title(
                t!("gallery-title"),
                Some(t!("gallery-subtitle").into_any_element()),
            ));

        // ---- color -------------------------------------------------------------
        let text_roles = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .child(ui::text(
                Type::Heading,
                theme::text(),
                t!("gallery-text-primary"),
            ))
            .child(ui::text(
                Type::Body,
                theme::text_muted(),
                t!(
                    "gallery-text-muted",
                    percent = format!("{:.0}", r.text_muted * 100.)
                ),
            ))
            .child(ui::text(
                Type::Body,
                theme::text_subtle(),
                t!(
                    "gallery-text-subtle",
                    percent = format!("{:.0}", r.text_subtle * 100.)
                ),
            ))
            .child(ui::text(
                Type::Body,
                theme::text_faint(),
                t!(
                    "gallery-text-faint",
                    percent = format!("{:.0}", r.text_faint * 100.)
                ),
            ));
        let surfaces = row()
            .items_start()
            .child(swatch(
                "Background",
                "theme::background",
                theme::background(),
            ))
            .child(swatch("Raised", "fill_raised", theme::fill_raised()))
            .child(swatch("Hover", "fill_hover", theme::fill_hover()))
            .child(swatch("Selected", "fill_selected", theme::fill_selected()))
            .child(swatch("Dialog", "theme::dialog", theme::dialog()));
        let borders = row().gap(crate::ui::sp(16.)).children(
            [
                (
                    "Subtle",
                    t!("gallery-border-subtle"),
                    theme::border_subtle(),
                ),
                ("Default", t!("gallery-border-default"), theme::border()),
                (
                    "Strong",
                    t!("gallery-border-strong"),
                    theme::border_strong(),
                ),
            ]
            .map(|(name, note, c)| {
                div()
                    .w(px(180.))
                    .h(px(56.))
                    .p(crate::ui::sp(8.))
                    .rounded(crate::ui::rad(ui::RADIUS_LG))
                    .border_1()
                    .border_color(c)
                    .flex()
                    .flex_col()
                    .justify_between()
                    .child(ui::text(Type::Label, theme::text(), name))
                    .child(ui::text(Type::Caption, theme::text_faint(), note))
            }),
        );
        let tones = row()
            .items_start()
            .children(Tone::ALL.map(|t| swatch(t.name(), "ui::Tone", t.color())))
            .child(swatch("violet", "theme::violet()", theme::violet().into()));
        let category = row()
            .gap(crate::ui::sp(6.))
            .children(theme::CATEGORY.map(|c| {
                div()
                    .size(px(28.))
                    .rounded(crate::ui::rad(ui::RADIUS_SM))
                    .bg(gpui::rgb(c))
            }));
        let shade = ui::Hsv {
            h: 0.6,
            s: 0.55,
            v: 0.8,
        };
        let own = ui::rgb_color(shade.to_rgb());
        let picking = row()
            .child(div().w(px(200.)).child(ui::color_pad(
                "gallery-pad",
                96.,
                shade,
                |_, _, _, _| {},
            )))
            .child(ui::color_wheel("gallery-wheel", "ui::color_wheel", None))
            .child(ui::color_wheel(
                "gallery-wheel-own",
                "ui::color_wheel",
                Some(own),
            ));
        let color = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(24.))
            .child(specimen(&t!("gallery-specimen-text"), text_roles))
            .child(specimen(&t!("gallery-specimen-surfaces"), surfaces))
            .child(specimen(&t!("gallery-specimen-borders"), borders))
            .child(specimen(&t!("gallery-specimen-status"), tones))
            .child(specimen(&t!("gallery-categories"), category))
            .child(specimen(&t!("gallery-specimen-picking"), picking));

        // ---- type ------------------------------------------------------------------
        let mut type_rows = div().flex().flex_col();
        for t in Type::ALL {
            let (size, line, weight) = t.metrics();
            let sample = match t {
                Type::Display => "$1,989.64".to_string(),
                Type::Overline => t!("gallery-sample-overline").to_uppercase(),
                Type::Mono => "src/usage_view.rs:812".to_string(),
                _ => t!("gallery-sample-text").to_string(),
            };
            let w = if weight == FontWeight::SEMIBOLD {
                "Semibold"
            } else if weight == FontWeight::MEDIUM {
                "Medium"
            } else {
                "Regular"
            };
            type_rows = type_rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(16.))
                    .py(crate::ui::sp(8.))
                    .border_b_1()
                    .border_color(theme::border_subtle())
                    .child(
                        div()
                            .w(px(150.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .child(ui::text(Type::Label, theme::text(), t.name()))
                            .child(ui::text(
                                Type::Caption,
                                theme::text_faint(),
                                format!("{size:.0}/{line:.0} · {w}"),
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .ty(t)
                            .text_color(theme::text())
                            .child(sample),
                    ),
            );
        }

        // ---- space & shape -----------------------------------------------------------
        let spacing = row()
            .items_end()
            .gap(crate::ui::sp(12.))
            .children(ui::space::STEPS.map(|(_, s)| {
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(crate::ui::sp(6.))
                    .child(
                        div()
                            .size(px(s))
                            .bg(theme::accent().opacity(0.7))
                            .rounded(crate::ui::rad(1.)),
                    )
                    .child(ui::text(
                        Type::Caption,
                        theme::text_faint(),
                        format!("{s:.0}"),
                    ))
            }));
        let radii = row().gap(crate::ui::sp(12.)).children(
            [
                (ui::RADIUS_SM, t!("gallery-radius-small")),
                (ui::RADIUS, t!("gallery-radius-default")),
                (ui::RADIUS_LG, t!("gallery-radius-large")),
                (ui::RADIUS_XL, t!("gallery-radius-window")),
            ]
            .map(|(r, note)| {
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(6.))
                    .child(
                        div()
                            .w(px(110.))
                            .h(px(64.))
                            .rounded(crate::ui::rad(r))
                            .border_1()
                            .border_color(theme::border_strong())
                            .bg(theme::fill_raised()),
                    )
                    .child(ui::text(Type::Caption, theme::text_faint(), note))
            }),
        );
        let heights = row().items_end().gap(crate::ui::sp(12.)).children(
            [
                (20., t!("gallery-height-badge")),
                (ui::ICON_BUTTON, t!("gallery-height-icon-button")),
                (ui::CONTROL_H, t!("gallery-height-chip")),
                (ui::BUTTON_H, t!("gallery-height-button")),
                (ui::MENU_ROW_H, t!("gallery-height-menu-row")),
                (ui::INPUT_H, t!("gallery-height-input")),
            ]
            .map(|(h, note)| {
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(6.))
                    .child(
                        div()
                            .w(px(84.))
                            .h(px(h))
                            .rounded(crate::ui::rad(ui::RADIUS))
                            .border_1()
                            .border_color(theme::border())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(ui::text(
                                Type::Caption,
                                theme::text_subtle(),
                                format!("{h:.0}"),
                            )),
                    )
                    .child(ui::text(Type::Caption, theme::text_faint(), note))
            }),
        );

        // ---- controls ----------------------------------------------------------------------
        let buttons = row()
            .child(ui::button("ds-b1", "Primary", ButtonKind::Primary, true))
            .child(ui::button("ds-b2", "Outline", ButtonKind::Outline, true))
            .child(ui::button("ds-b3", "Ghost", ButtonKind::Ghost, true))
            .child(ui::button("ds-b4", "Danger", ButtonKind::Danger, true))
            .child(ui::button_with(
                "ds-b5",
                Some("add01"),
                t!("gallery-button-with-icon"),
                ButtonKind::Outline,
                true,
            ))
            .child(ui::button("ds-b6", "Disabled", ButtonKind::Primary, false));
        let icon_buttons = row().gap(crate::ui::sp(4.)).children(
            [
                "add01",
                "refresh01",
                "settings01",
                "search01",
                "more-horizontal",
            ]
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                ui::icon_button(("ds-ib", i), name, 14., t!("gallery-icon-button-label"))
            }),
        );
        let mut seg = ui::segmented();
        for (i, label) in ["7 days", "30 days", "90 days"].into_iter().enumerate() {
            seg = seg.child(
                ui::segment(("ds-seg", i), None, label, self.segment == i).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.segment = i;
                        cx.notify();
                    },
                )),
            );
        }
        let fill = self.glide.fill(self.segment, self.segment, window);
        let mut seg_glide = ui::segmented_glide(&fill);
        for (i, label) in ["7 days", "30 days", "90 days"].into_iter().enumerate() {
            seg_glide = seg_glide.child(
                ui::segment_in(
                    &fill,
                    i,
                    ("ds-seg-glide", i),
                    None,
                    label,
                    self.segment == i,
                )
                // action: none, a sample that only changes this tab
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.segment = i;
                    cx.notify();
                })),
            );
        }
        let step_fill = self.step_glide.track(
            self.step,
            self.step as f32 + 1.,
            0.,
            ui::motion::FAST,
            window,
        );
        let view = cx.weak_entity();
        let steps = div().w(px(200.)).child(ui::labelled(
            ui::step_slider(
                "ds-steps",
                5,
                step_fill.pos,
                theme::active(),
                move |i, _, cx| {
                    view.update(cx, |this, cx| {
                        this.step = i;
                        cx.notify();
                    })
                    .ok();
                },
            ),
            gpui::Role::Slider,
            t!("gallery-specimen-step-slider"),
        ));
        let tabs = ui::tabs("ds-tabs", t!("gallery-specimen-tabs")).children(
            [
                ("Timeline", None, Some("message-multiple01")),
                ("Files", Some(8), Some("file01")),
                ("Checks", Some(5), None),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (label, count, lead))| {
                let on = self.tab == i;
                ui::tab(("ds-tab", i), label, on)
                    .flex_none()
                    .when_some(lead, |d, name| {
                        d.child(ui::icon(name, 14.).text_color(if on {
                            theme::content()
                        } else {
                            theme::text_subtle()
                        }))
                    })
                    .child(label)
                    .when_some(count, |d, n: usize| {
                        d.child(ui::text(Type::Caption, theme::text_faint(), n.to_string()))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tab = i;
                        cx.notify();
                    }))
            }),
        );
        let chips = row().gap(crate::ui::sp(6.)).children(
            [
                // l10n: agent names, which stay as they are.
                SharedString::from("Claude Code"),
                SharedString::from("Droid"),
                t!("gallery-chip-this-week"),
                t!("gallery-chip-failed"),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, label)| {
                ui::chip(("ds-chip", i), label, self.chips[i]).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.chips[i] = !this.chips[i];
                        cx.notify();
                    },
                ))
            }),
        );
        let switches = row().gap(crate::ui::sp(16.)).children(
            [t!("gallery-switch-glass"), t!("gallery-switch-read-aloud")]
                .into_iter()
                .enumerate()
                .map(|(i, label)| {
                    div()
                        .id(("ds-switch", i))
                        .map(|d| ui::as_switch(d, label.clone(), self.switches[i]))
                        .flex()
                        .items_center()
                        .gap(crate::ui::sp(8.))
                        .cursor_pointer()
                        .child(ui::switch(self.switches[i]))
                        .child(ui::text(Type::Body, theme::text_muted(), label))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.switches[i] = !this.switches[i];
                            cx.notify();
                        }))
                }),
        );
        let tags = row()
            .gap(crate::ui::sp(6.))
            .children(Tone::ALL.map(|t| ui::tag(t.name(), t)))
            .child(ui::tag("DNS", gpui::rgb(theme::CATEGORY[3])))
            .child(ui::state_pill("tick02", "Approved", theme::success()))
            .child(div().w(px(12.)))
            .children(
                [
                    ("Running", Tone::Info),
                    ("Passed", Tone::Success),
                    ("Flaky", Tone::Warning),
                    ("Failed", Tone::Danger),
                ]
                .map(|(l, t)| ui::status_dot(l, t)),
            )
            .child(ui::working_ring(true));
        let keys = row()
            .gap(crate::ui::sp(16.))
            .child(ui::keycap("Esc"))
            .child(ui::shortcut(&["Ctrl", "K"]))
            .child(ui::shortcut(&["Shift", "Tab"]))
            .child(
                div()
                    .ty(Type::Label)
                    .text_color(theme::text_faint())
                    .child(ui::key_hint(&["↑", "↓"], t!("gallery-hint-move"))),
            );
        let input = ui::field()
            .w(px(280.))
            .child(ui::icon("search01", 14.).text_color(theme::text_faint()))
            .child(
                div()
                    .text_color(theme::text_subtle())
                    .child(t!("gallery-search-placeholder")),
            );

        // ---- menus ----------------------------------------------------------------------------
        let modes = [
            (t!("gallery-mode-manual"), t!("gallery-mode-manual-about")),
            (
                t!("gallery-mode-accept-edits"),
                t!("gallery-mode-accept-edits-about"),
            ),
            (t!("gallery-mode-plan"), t!("gallery-mode-plan-about")),
            (t!("gallery-mode-bypass"), t!("gallery-mode-bypass-about")),
        ];
        let mut mode_menu = panel(300.).child(ui::menu_heading("Mode"));
        for (i, (name, desc)) in modes.into_iter().enumerate() {
            mode_menu = mode_menu.child(
                ui::choice_row(("ds-radio", i), name.clone(), self.radio == i)
                    .child(div().flex_1().flex().flex_col().child(name).child(ui::text(
                        Type::Caption,
                        theme::text_subtle(),
                        desc,
                    )))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.radio = i;
                        cx.notify();
                    })),
            );
        }
        let model_menu = panel(250.)
            .child(ui::submenu_row("ds-sub1", "Model", "Opus 5.5", true))
            .child(ui::submenu_row("ds-sub2", "Reasoning", "High", false))
            .child(ui::switch_row("ds-fast", &t!("gallery-fast-mode"), true))
            .child(
                div()
                    .flex()
                    .gap(crate::ui::sp(6.))
                    .child(ui::option_chip(
                        "ds-chip-on",
                        t!("sidebar-opt-count"),
                        true,
                        false,
                    ))
                    .child(ui::option_chip(
                        "ds-chip-off",
                        t!("sidebar-opt-names"),
                        false,
                        false,
                    )),
            )
            .child(ui::menu_divider())
            .child(ui::menu_item(
                "ds-reset",
                "undo",
                t!("gallery-reset-to-default"),
                false,
                true,
            ));
        let menus = row()
            .items_start()
            .gap(crate::ui::sp(24.))
            .child(model_menu)
            .child(mode_menu);

        // ---- data -------------------------------------------------------------------------------
        let spark = |seed: f64| -> Vec<f64> {
            (0..14)
                .map(|i| {
                    let x = i as f64;
                    ((x * (0.35 + seed * 0.18) + seed).sin() + 1.2) * (1. + x * seed / 25.)
                        + (x * 1.7 + seed * 3.).cos() * 0.35
                })
                .collect()
        };
        let stat_cell = |label: &str, value: &str, sub: &str, seed: f64, last: bool| {
            div()
                .flex_1()
                .min_w(px(160.))
                .flex()
                .items_end()
                .justify_between()
                .gap(crate::ui::sp(8.))
                .px(crate::ui::sp(16.))
                .py(crate::ui::sp(12.))
                .when(!last, |d| {
                    d.border_r_1().border_color(theme::border_subtle())
                })
                .child(ui::stat(label, value.to_string(), sub.to_string()))
                .child(ui::sparkline(spark(seed), theme::accent(), 56., 24.))
        };
        let stats = div()
            .flex()
            .flex_wrap()
            .border_t_1()
            .border_b_1()
            .border_color(theme::border_subtle())
            .child(stat_cell(
                &t!("gallery-stat-processed"),
                "3.1B",
                &t!("gallery-stat-processed-sub"),
                0.2,
                false,
            ))
            .child(stat_cell(
                &t!("gallery-stat-cached"),
                "2.91B",
                &t!("gallery-stat-cached-sub"),
                1.4,
                false,
            ))
            .child(stat_cell(
                &t!("gallery-stat-output"),
                "25.7M",
                &t!("gallery-stat-output-sub"),
                2.6,
                false,
            ))
            .child(stat_cell(
                &t!("gallery-stat-savings"),
                "$11,893",
                &t!("gallery-stat-savings-sub"),
                3.3,
                true,
            ));
        let limits = div()
            .w(px(340.))
            .flex()
            .flex_col()
            .gap(crate::ui::sp(8.))
            .child(ui::limit_line(
                &t!("gallery-limit-five-hour"),
                12.,
                Some(t!("gallery-limit-five-hour-resets").to_string()),
            ))
            .child(ui::limit_line(
                &t!("gallery-limit-core-week"),
                61.,
                Some(t!("gallery-limit-core-week-resets").to_string()),
            ))
            .child(ui::limit_line(
                &t!("gallery-limit-core-month"),
                78.,
                Some(t!("gallery-limit-core-month-resets").to_string()),
            ))
            .child(ui::limit_line(
                &t!("gallery-limit-standard-month"),
                100.,
                Some(t!("gallery-limit-standard-month-resets").to_string()),
            ));
        let kvs = div()
            .w(px(340.))
            .flex()
            .flex_col()
            .child(ui::kv(&t!("gallery-kv-priced"), "95.7%"))
            .child(ui::kv(&t!("gallery-kv-unpriced"), "4.3%"))
            .child(ui::kv(&t!("gallery-kv-savings"), "$11,893.75"));
        let chart = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(crate::ui::sp(8.))
                    .child(ui::heading(t!("gallery-daily-cost")).flex_1())
                    .child(ui::legend("Droid", theme::mix(0.72)))
                    // l10n: an agent's name, which stays as it is.
                    .child(ui::legend("Claude Code", gpui::rgb(0xd97757).into())),
            )
            .child(self.chart.clone());

        // ---- feedback ---------------------------------------------------------------------------
        let tooltip = div()
            .px(crate::ui::sp(8.))
            .py(crate::ui::sp(4.))
            .rounded(crate::ui::rad(ui::RADIUS_SM))
            .bg(theme::dialog())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .ty(Type::Caption)
            .text_color(theme::text())
            .child(t!("gallery-tooltip-sample"));
        let empty = div()
            .w(px(380.))
            .rounded(crate::ui::rad(ui::RADIUS_LG))
            .border_1()
            .border_color(theme::border())
            .child(ui::empty_state(
                "dashboard-square01",
                &t!("gallery-empty-title"),
                &t!("gallery-empty-body"),
                Some(
                    ui::button(
                        "ds-empty",
                        t!("gallery-empty-action"),
                        ButtonKind::Outline,
                        true,
                    )
                    .into_any_element(),
                ),
            ));

        // ---- work surfaces --------------------------------------------------------------------
        let amber = theme::accent();
        let green: Hsla = theme::success().into();
        let blue: Hsla = theme::link().into();
        let surfaces = ui::surface_card()
            .w(px(440.))
            .child(
                row()
                    .gap(crate::ui::sp(11.))
                    .px(crate::ui::sp(16.))
                    .pt(crate::ui::sp(12.))
                    .pb(crate::ui::sp(12.))
                    .child(ui::icon_chip("github", 34., None))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .child(ui::text(
                                Type::Heading,
                                theme::text(),
                                t!("gallery-surface-title"),
                            ))
                            .child(ui::text(
                                Type::Label,
                                theme::text_subtle(),
                                t!("gallery-surface-subtitle"),
                            )),
                    )
                    .child(ui::tag(t!("gallery-surface-waiting"), amber)),
            )
            .child(div().px(crate::ui::sp(16.)).child(ui::segment_bar(
                &[
                    (4., amber),
                    (2., blue),
                    (1., green),
                    (4., theme::border_strong()),
                ],
                7.,
            )))
            .child(
                ui::inset_panel().m(px(10.)).child(
                    row()
                        .gap(crate::ui::sp(11.))
                        .px(crate::ui::sp(12.))
                        .py(crate::ui::sp(8.))
                        .child(ui::icon_chip("git-pull-request", 28., Some(amber)))
                        .child(div().flex_1().child(ui::text(
                            Type::Body,
                            theme::text(),
                            t!("gallery-surface-row"),
                        )))
                        .child(ui::mini_squares(&[green, green, green, amber], 9.)),
                ),
            );
        let pills = row()
            .gap(crate::ui::sp(8.))
            .child(ui::key_pill(
                "ds-kp-1",
                None,
                "Comment",
                Some("C"),
                ui::PillKind::Normal,
                true,
            ))
            .child(ui::key_pill(
                "ds-kp-2",
                None,
                "Discard",
                None,
                ui::PillKind::Quiet,
                true,
            ))
            .child(ui::key_pill(
                "ds-kp-3",
                Some(("tick02", None)),
                "Approve",
                Some("A"),
                ui::PillKind::Primary,
                true,
            ))
            .child(ui::icon_tile("git-pull-request", 26., green))
            .child(ui::avatar("rikvisser-dev", 24.))
            .child(ui::avatar("karlo", 24.))
            // Pictures come from GitHub; with none on disk they show initials.
            .child(ui::avatar_image("ana", None, 24.))
            .child(ui::avatar_badge(
                "rikvisser-dev",
                None,
                32.,
                "git-pull-request",
                amber,
                theme::background(),
            ))
            .child(ui::avatar_stack(
                &[
                    ("rikvisser-dev".into(), None),
                    ("karlo".into(), None),
                    ("ana".into(), None),
                ],
                24.,
                theme::fill_raised(),
            ));

        let body = div()
            .flex()
            .flex_col()
            .gap(crate::ui::sp(36.))
            .child(section(
                &t!("gallery-section-color"),
                &t!("gallery-section-color-about"),
                color,
            ))
            .child(section(
                &t!("gallery-section-type"),
                &t!("gallery-section-type-about"),
                type_rows,
            ))
            .child(section(
                &t!("gallery-section-space"),
                &t!("gallery-section-space-about"),
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(24.))
                    .child(specimen(&t!("gallery-specimen-spacing"), spacing))
                    .child(specimen(&t!("gallery-specimen-radius"), radii))
                    .child(specimen(&t!("gallery-specimen-heights"), heights)),
            ))
            .child(section(
                &t!("gallery-section-controls"),
                &t!("gallery-section-controls-about"),
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(24.))
                    .child(specimen(&t!("gallery-specimen-buttons"), buttons))
                    .child(specimen(&t!("gallery-specimen-icon-buttons"), icon_buttons))
                    .child(specimen(&t!("gallery-specimen-tabs"), tabs))
                    .child(specimen(
                        &t!("gallery-specimen-segmented"),
                        row().child(seg).child(seg_glide),
                    ))
                    .child(specimen(&t!("gallery-specimen-step-slider"), steps))
                    .child(specimen(&t!("gallery-specimen-chips"), chips))
                    .child(specimen(&t!("gallery-specimen-switches"), switches))
                    .child(specimen(&t!("gallery-specimen-badges"), tags))
                    .child(specimen(&t!("gallery-specimen-keys"), keys))
                    .child(specimen(&t!("gallery-specimen-input"), input)),
            ))
            .child(section(
                &t!("gallery-section-menus"),
                &t!("gallery-section-menus-about"),
                menus,
            ))
            .child(section(
                &t!("gallery-section-data"),
                &t!("gallery-section-data-about"),
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(28.))
                    .child(specimen(&t!("gallery-specimen-stats"), stats))
                    .child(
                        row()
                            .items_start()
                            .gap(crate::ui::sp(40.))
                            .child(specimen(&t!("gallery-specimen-limits"), limits))
                            .child(specimen(&t!("gallery-specimen-key-value"), kvs)),
                    )
                    .child(specimen(&t!("gallery-specimen-area-chart"), chart)),
            ))
            .child(section(
                &t!("gallery-section-surfaces"),
                &t!("gallery-section-surfaces-about"),
                div()
                    .flex()
                    .flex_col()
                    .gap(crate::ui::sp(16.))
                    .child(specimen(&t!("gallery-specimen-card"), surfaces))
                    .child(specimen(&t!("gallery-specimen-pills"), pills)),
            ))
            .child(section(
                &t!("gallery-section-feedback"),
                &t!("gallery-section-feedback-about"),
                row()
                    .items_start()
                    .gap(crate::ui::sp(40.))
                    .child(specimen(&t!("gallery-specimen-tooltip"), tooltip))
                    .child(specimen(&t!("gallery-specimen-empty"), empty)),
            ));

        div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(theme::background())
            .font_sans()
            .text_color(theme::text())
            .child(header)
            .child(
                div()
                    .id("gallery-body")
                    .track_scroll(&self.scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(crate::ui::sp(ui::PAGE_PAD))
                    .pb(crate::ui::sp(48.))
                    .child(body),
            )
    }
}
