//! The inspector for the element selected inside a frame: its text, type, fill, layout,
//! spacing and border, read from lienzo's computed styles and edited as inline styles
//! (`elements::Cmd`). A value typed and confirmed with Enter is one edit, shown at once
//! and undone with Ctrl+Z.

use std::collections::HashMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    px,
};
use lienzo::embed::{NodeRef, Page};

use super::CanvasView;
use super::edit::INSPECTOR_W;
use super::elements::Cmd;
use crate::canvas::element;
use crate::canvas::props::{self, Kind};
use crate::input::{InputEvent, TextInput};
use crate::l10n::Text;
use crate::t;
use crate::theme;
use crate::ui::{self, Type};

/// Where a field's value comes from in `Page::computed`.
#[derive(Clone, Copy)]
enum Read {
    /// The property of that name.
    Own,
    /// A side (0 top, 1 right, 2 bottom, 3 left) of a shorthand's computed value.
    Side(&'static str, usize),
}

/// A field: the property it sets, its label, how its value reads.
struct Prop {
    key: &'static str,
    label: Text,
    kind: Kind,
    read: Read,
}

const fn prop(key: &'static str, label: Text, kind: Kind) -> Prop {
    Prop {
        key,
        label,
        kind,
        read: Read::Own,
    }
}

/// The fields, by group, in the order a design tool lists them: the box, how it looks,
/// its text, its fill, its stroke, then effects.
static SECTIONS: &[(&str, &[Prop])] = &[
    (
        "LAYOUT",
        &[
            prop("width", Text::Plain("W"), Kind::Px),
            prop("height", Text::Plain("H"), Kind::Px),
            prop("gap", Text::Plain("Gap"), Kind::Px),
            // one field per shorthand, `8 16` style, as people write them in CSS
            prop("padding", Text::Key("canvas-view-field-padding"), Kind::Px),
            prop("margin", Text::Key("canvas-view-field-margin"), Kind::Px),
            prop(
                "z-index",
                Text::Key("canvas-view-field-z-index"),
                Kind::Number,
            ),
        ],
    ),
    (
        "APPEARANCE",
        &[
            prop("opacity", Text::Plain("Opacity"), Kind::Number),
            prop("border-radius", Text::Plain("Radius"), Kind::Px),
        ],
    ),
    (
        "TYPE",
        &[
            prop("font-family", Text::Plain("Font"), Kind::Plain),
            prop("font-size", Text::Plain("Size"), Kind::Px),
            prop("font-weight", Text::Plain("Weight"), Kind::Number),
            prop("line-height", Text::Plain("Line"), Kind::Px),
            prop("letter-spacing", Text::Plain("Spacing"), Kind::Px),
            prop("color", Text::Plain("Color"), Kind::Color),
        ],
    ),
    (
        "FILL",
        &[prop("background-color", Text::Plain("Color"), Kind::Color)],
    ),
    (
        "STROKE",
        &[
            prop("border-width", Text::Plain("Width"), Kind::Px),
            Prop {
                key: "border-color",
                label: Text::Plain("Color"),
                kind: Kind::Color,
                read: Read::Side("border-color", 0),
            },
        ],
    ),
    (
        "EFFECTS",
        &[
            prop("box-shadow", Text::Plain("Shadow"), Kind::Plain),
            prop("transform", Text::Plain("Transform"), Kind::Plain),
        ],
    ),
];

/// Whether a field means anything for the element as it is: a gap only between the items
/// of a flex or grid box, a stroke's color only once it has a width.
fn applies(p: &Prop, computed: &HashMap<&str, String>) -> bool {
    let display = computed.get("display").map_or("", String::as_str);
    match p.key {
        "gap" => display.contains("flex") || display.contains("grid"),
        "border-color" => props::sides(computed.get("border-width").map_or("", String::as_str))
            .iter()
            .any(|w| {
                w.trim_end_matches("px")
                    .parse::<f32>()
                    .is_ok_and(|n| n > 0.)
            }),
        _ => true,
    }
}

/// What the panel says when several elements are selected: edits go to the primary one.
fn multi_note(extra: usize) -> Option<SharedString> {
    (extra > 0).then(|| t!("canvas-view-multi-note", count = extra + 1))
}

/// Properties picked from a few values, shown as segmented controls.
type Choice = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

const TEXT_ALIGN: Choice = (
    "text-align",
    "Align",
    &[
        ("left", "Left"),
        ("center", "Center"),
        ("right", "Right"),
        ("justify", "Justify"),
    ],
);
const OVERFLOW: Choice = (
    "overflow",
    "Overflow",
    &[
        ("visible", "Visible"),
        ("hidden", "Hidden"),
        ("scroll", "Scroll"),
        ("auto", "Auto"),
    ],
);
const DISPLAY: Choice = (
    "display",
    "Display",
    &[
        ("block", "Block"),
        ("flex", "Flex"),
        ("grid", "Grid"),
        ("inline-block", "Inline"),
        ("none", "None"),
    ],
);
const DIRECTION: Choice = (
    "flex-direction",
    "Direction",
    &[("row", "Row"), ("column", "Column")],
);
const JUSTIFY: Choice = (
    "justify-content",
    "Justify",
    &[
        ("flex-start", "Start"),
        ("center", "Center"),
        ("flex-end", "End"),
        ("space-between", "Between"),
    ],
);
const ALIGN: Choice = (
    "align-items",
    "Items",
    &[
        ("stretch", "Stretch"),
        ("flex-start", "Start"),
        ("center", "Center"),
        ("flex-end", "End"),
    ],
);

/// The inspector's fields for the element they were made for.
#[derive(Default)]
pub(super) struct Fields {
    /// The frame and element path they show, and the layout they last read.
    of: Option<(String, Vec<u32>)>,
    version: u64,
    inputs: Vec<(&'static Prop, Entity<TextInput>)>,
    text: Option<Entity<TextInput>>,
    subs: Vec<gpui::Subscription>,
    /// What to ask an agent about the element; it stays while the selection moves.
    ask: Option<(Entity<TextInput>, gpui::Subscription)>,
}

/// A field's value as the inspector shows it, from `computed`.
fn value(p: &Prop, computed: &HashMap<&str, String>) -> String {
    match p.read {
        Read::Own => props::shown(p.kind, computed.get(p.key).map_or("", String::as_str)),
        Read::Side(of, i) => {
            let sides = props::sides(computed.get(of).map_or("", String::as_str));
            props::shown(p.kind, &sides[i])
        }
    }
}

fn computed(page: &Page, n: NodeRef) -> HashMap<&'static str, String> {
    page.computed(n).into_iter().collect()
}

impl CanvasView {
    /// The selected element and its page, when one is selected in the entered frame.
    fn inspected(&self) -> Option<(&Page, NodeRef)> {
        let id = self.elements.frame.as_deref()?;
        let n = self.elements.node?;
        let page = self.element_page(id)?;
        Some((page, n))
    }

    /// Makes the fields for a newly selected element, and brings the ones nobody is
    /// typing in up to date after a layout.
    fn ensure_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((page, n)) = self.inspected() else {
            self.elements.fields = Fields::default();
            return;
        };
        let of = self.elements.frame.clone().map(|f| (f, page.path(n)));
        let c = computed(page, n);
        let text = element::editable_text(page, n);
        if self.elements.fields.of != of {
            let ask = self.elements.fields.ask.take().unwrap_or_else(|| {
                let input = cx.new(|cx| TextInput::new(t!("canvas-view-ask-placeholder"), cx));
                let sub = cx.subscribe(&input, |this: &mut Self, input, ev: &InputEvent, cx| {
                    if let InputEvent::Submit = ev {
                        let text = input.read(cx).text().trim().to_string();
                        if !text.is_empty() && this.ask_about_element(&text, cx) {
                            input.update(cx, |i, cx| i.clear(cx));
                        }
                    }
                });
                (input, sub)
            });
            let mut fields = Fields {
                of,
                version: self.elements.version,
                ask: Some(ask),
                ..Fields::default()
            };
            for (_, list) in SECTIONS {
                for p in *list {
                    let v = value(p, &c);
                    let input = cx.new(|cx| {
                        let mut i = TextInput::new(p.label.get(), cx);
                        i.set_text(v, cx);
                        i.caret_to_start(cx);
                        i
                    });
                    let sub = cx.subscribe(
                        &input,
                        move |this: &mut Self, input, ev: &InputEvent, cx| match ev {
                            InputEvent::Submit => {
                                let typed = input.read(cx).text().to_string();
                                this.submit_prop(p, &typed, cx);
                            }
                            InputEvent::Cancel => {
                                let now = this
                                    .inspected()
                                    .map(|(page, n)| value(p, &computed(page, n)))
                                    .unwrap_or_default();
                                input.update(cx, |i, cx| {
                                    i.set_text(now, cx);
                                    i.caret_to_start(cx);
                                });
                            }
                            _ => {}
                        },
                    );
                    fields.subs.push(sub);
                    fields.inputs.push((p, input));
                }
            }
            if let Some(t) = text {
                let input = cx.new(|cx| {
                    let mut i = TextInput::new("Text", cx).multiline(1, 6);
                    i.set_text(t, cx);
                    i
                });
                let sub = cx.subscribe(&input, |this: &mut Self, input, ev: &InputEvent, cx| {
                    if let InputEvent::SubmitAlt = ev {
                        let typed = input.read(cx).text().to_string();
                        this.submit_text(&typed, cx);
                    }
                });
                fields.subs.push(sub);
                fields.text = Some(input);
            }
            self.elements.fields = fields;
            return;
        }
        if self.elements.fields.version == self.elements.version {
            return;
        }
        self.elements.fields.version = self.elements.version;
        for (p, input) in &self.elements.fields.inputs {
            let v = value(p, &c);
            if !input.focus_handle(cx).is_focused(window) && input.read(cx).text() != v {
                input.update(cx, |i, cx| {
                    i.set_text(v, cx);
                    i.caret_to_start(cx);
                });
            }
        }
        if let (Some(input), Some(t)) = (&self.elements.fields.text, text)
            && !input.focus_handle(cx).is_focused(window)
            && input.read(cx).text() != t
        {
            input.update(cx, |i, cx| i.set_text(t, cx));
        }
    }

    fn submit_prop(&mut self, p: &'static Prop, typed: &str, cx: &mut Context<Self>) {
        let Some((page, n)) = self.inspected() else {
            return;
        };
        if typed.trim() == value(p, &computed(page, n)) {
            return;
        }
        match props::css(p.kind, typed) {
            Some(v) => self.element_edit(
                Cmd::Style {
                    prop: p.key,
                    value: v,
                },
                cx,
            ),
            None => {
                self.notice = Some(
                    t!(
                        "canvas-view-value-rejected",
                        value = typed.to_string(),
                        property = p.key
                    )
                    .into(),
                )
            }
        }
        cx.notify();
    }

    fn submit_text(&mut self, typed: &str, cx: &mut Context<Self>) {
        let Some((page, n)) = self.inspected() else {
            return;
        };
        if element::editable_text(page, n).as_deref() == Some(typed) {
            return;
        }
        self.element_edit(Cmd::Text(typed.to_string()), cx);
        cx.notify();
    }

    /// Asks an agent for `request` on the selected element (`CanvasEvent::Ask`). False
    /// when there is nothing to ask about.
    fn ask_about_element(&mut self, request: &str, cx: &mut Context<Self>) -> bool {
        let (Some(remote), Some(doc)) = (self.remote.as_ref(), self.doc.as_ref()) else {
            return false;
        };
        let Some(i) = self.entered_index() else {
            return false;
        };
        let Some(f) = self.canvas.as_ref().map(|c| c.frames[i].clone()) else {
            return false;
        };
        let Some((page, n)) = self.inspected() else {
            return false;
        };
        let outer = page
            .source(n)
            .map(|s| page.html()[s.outer()].to_string())
            .unwrap_or_default();
        let (tag, name, path) = (page.tag(n).to_string(), page.display_name(n), page.path(n));
        let prompt = element::agent_prompt(
            &element::Ask {
                canvas: &remote.id,
                canvas_name: &doc.name,
                frame: &f.id,
                frame_name: &f.name,
                size: (f.w, f.h),
                tag: &tag,
                name: &name,
                path: &path,
                outer: &outer,
            },
            request,
        );
        cx.emit(super::CanvasEvent::Ask {
            title: format!("{}: {request}", f.name),
            prompt,
        });
        true
    }

    /// The right panel while an element is selected inside a frame.
    pub(super) fn element_inspector(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        self.ensure_fields(window, cx);
        let (page, n) = self.inspected()?;
        let c = computed(page, n);
        let name = page.display_name(n);
        let tag = page.tag(n).to_string();
        let flex = c.get("display").is_some_and(|d| d.contains("flex"));
        let grid = c.get("display").is_some_and(|d| d.contains("grid"));
        let editable = self.remote.is_some();
        let mut body = div().flex().flex_col().gap(ui::sp(10.)).p(ui::sp(12.));
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(ui::sp(8.))
                .child(
                    ui::text(Type::Label, theme::content(), name)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                )
                .child(ui::text(
                    Type::Mono,
                    theme::text_faint(),
                    format!("<{tag}>"),
                )),
        );
        if !editable {
            body = body.child(ui::text(
                Type::Caption,
                theme::text_subtle(),
                t!("canvas-view-read-only"),
            ));
        }
        if let Some(note) = multi_note(self.elements.also.len()) {
            body = body.child(ui::text(Type::Caption, theme::text_subtle(), note));
        }
        if let Some((input, _)) = self.elements.fields.ask.as_ref().filter(|_| editable) {
            body = body
                .child(ui::overline(&t!("canvas-view-ask-heading")))
                .child(
                    ui::field()
                        .flex()
                        .items_center()
                        .gap(ui::sp(6.))
                        .child(ui::icon("sparkles", 14.).text_color(theme::text_subtle()))
                        .child(div().flex_1().min_w_0().child(input.clone())),
                )
                .child(ui::text(
                    Type::Caption,
                    theme::text_faint(),
                    t!("canvas-view-ask-hint"),
                ));
        }
        if let Some(input) = self.elements.fields.text.clone() {
            body = body
                .child(ui::overline(&t!("canvas-view-text-heading")))
                .child(ui::field().child(input))
                .child(ui::text(
                    Type::Caption,
                    theme::text_faint(),
                    crate::platform::shortcut_label(&t!("canvas-view-text-hint")),
                ));
        }
        for (title, list) in SECTIONS {
            body = body.child(ui::overline(title));
            if *title == "TYPE" {
                body = body.child(choice(TEXT_ALIGN, &c, cx));
            }
            if *title == "LAYOUT" {
                body = body.child(choice(DISPLAY, &c, cx));
                if flex {
                    body = body.child(choice(DIRECTION, &c, cx));
                }
                if flex || grid {
                    body = body
                        .child(choice(JUSTIFY, &c, cx))
                        .child(choice(ALIGN, &c, cx));
                }
            }
            let inputs: Vec<(&'static Prop, Entity<TextInput>)> = self
                .elements
                .fields
                .inputs
                .iter()
                .filter(|(p, _)| list.iter().any(|q| std::ptr::eq(*p, q)) && applies(p, &c))
                .cloned()
                .collect();
            for line in rows(&inputs) {
                let mut row = div().flex().gap(ui::sp(8.));
                for (p, input) in line {
                    let swatch = (p.kind == Kind::Color)
                        .then(|| props::parse_color(&value(p, &c)))
                        .flatten();
                    row = row.child(field(p.label.get(), input.clone(), swatch));
                }
                if line.len() == 1 && !wide(line[0].0) {
                    row = row.child(div().flex_1());
                }
                body = body.child(row);
            }
            if *title == "APPEARANCE" {
                body = body.child(choice(OVERFLOW, &c, cx));
            }
        }
        Some(
            div()
                .id("canvas-element-inspector")
                .flex()
                .flex_col()
                .flex_none()
                .w(px(INSPECTOR_W))
                .h_full()
                .border_l_1()
                .border_color(theme::border_subtle())
                .overflow_y_scroll()
                .child(
                    div()
                        .px(ui::sp(12.))
                        .pt(ui::sp(10.))
                        .child(ui::overline("ELEMENT")),
                )
                .child(body)
                .into_any_element(),
        )
    }
}

/// A field that holds words or a color, which need the whole row to be read.
fn wide(p: &Prop) -> bool {
    matches!(p.kind, Kind::Color | Kind::Plain)
}

/// The fields in rows: numbers two to a row, a wide field alone in its own.
fn rows<'a, T>(fields: &'a [(&'static Prop, T)]) -> Vec<&'a [(&'static Prop, T)]> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < fields.len() {
        let pair = i + 1 < fields.len() && !wide(fields[i].0) && !wide(fields[i + 1].0);
        let n = if pair { 2 } else { 1 };
        out.push(&fields[i..i + n]);
        i += n;
    }
    out
}

/// The labels' column: wide enough for the longest, "Transform", on one line.
const LABEL_W: f32 = 64.;

/// A labelled field, with a swatch of its color when it holds one.
fn field(label: SharedString, input: Entity<TextInput>, swatch: Option<[u8; 4]>) -> gpui::Div {
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(ui::sp(6.))
        .child(
            ui::text(Type::Caption, theme::text_subtle(), label)
                .w(px(LABEL_W))
                .flex_none(),
        )
        .child(
            ui::field()
                .flex()
                .items_center()
                .gap(ui::sp(6.))
                .flex_1()
                .min_w_0()
                .when_some(swatch, |d, c| {
                    let color = gpui::Rgba {
                        r: c[0] as f32 / 255.,
                        g: c[1] as f32 / 255.,
                        b: c[2] as f32 / 255.,
                        a: c[3] as f32 / 255.,
                    };
                    d.child(
                        div()
                            .size(px(12.))
                            .flex_none()
                            .rounded(ui::rad(ui::RADIUS_SM))
                            .border_1()
                            .border_color(theme::border())
                            .bg(color),
                    )
                })
                .child(div().flex_1().min_w_0().child(input)),
        )
}

/// A segmented control for a property picked from a few values.
fn choice(
    (key, label, options): Choice,
    computed: &HashMap<&str, String>,
    cx: &mut Context<CanvasView>,
) -> gpui::Div {
    let current = computed.get(key).map_or("", String::as_str);
    let current = options
        .iter()
        .map(|(v, _)| *v)
        .find(|v| *v == current || (key == "text-align" && current == "start" && *v == "left"))
        .unwrap_or("");
    div()
        .flex()
        .items_center()
        .gap(ui::sp(6.))
        .child(
            ui::text(Type::Caption, theme::text_subtle(), label)
                .w(px(LABEL_W))
                .flex_none(),
        )
        .child(
            // the track fills the row and its segments share it, so every row ends
            // where the fields do
            ui::segmented()
                .flex_1()
                .children(options.iter().cloned().enumerate().map(|(i, (v, label))| {
                    ui::segment((key, i), None, label, v == current)
                        .flex_1()
                        .justify_center()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.element_edit(
                                Cmd::Style {
                                    prop: key,
                                    value: v.to_string(),
                                },
                                cx,
                            );
                            cx.notify();
                        }))
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(pairs: &[(&'static str, &str)]) -> HashMap<&'static str, String> {
        pairs.iter().map(|(k, v)| (*k, v.to_string())).collect()
    }

    #[test]
    fn fields_read_their_side_of_a_shorthand() {
        let computed = c(&[
            ("padding", "8px 16px"),
            ("margin", "0px"),
            ("color", "rgb(255, 0, 0)"),
            ("border-color", "rgb(0, 0, 0) rgb(1, 2, 3)"),
            ("font-size", "14px"),
        ]);
        let all: Vec<&Prop> = SECTIONS.iter().flat_map(|(_, l)| l.iter()).collect();
        let get = |k: &str| value(all.iter().find(|p| p.key == k).unwrap(), &computed);
        assert_eq!(get("padding"), "8 16");
        assert_eq!(get("color"), "#ff0000");
        assert_eq!(get("border-color"), "#000000");
        assert_eq!(get("font-size"), "14");
        assert_eq!(get("margin"), "0");
    }

    #[test]
    fn every_field_sets_a_distinct_property() {
        let mut keys: Vec<&str> = SECTIONS
            .iter()
            .flat_map(|(_, l)| l.iter().map(|p| p.key))
            .collect();
        let n = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), n);
    }

    #[test]
    fn fields_come_in_five_groups_in_order() {
        let titles: Vec<&str> = SECTIONS.iter().map(|(t, _)| *t).collect();
        assert_eq!(
            titles,
            ["LAYOUT", "APPEARANCE", "TYPE", "FILL", "STROKE", "EFFECTS"]
        );
        let group = |k: &str| {
            SECTIONS
                .iter()
                .find(|(_, l)| l.iter().any(|p| p.key == k))
                .map(|(t, _)| *t)
        };
        assert_eq!(group("padding"), Some("LAYOUT"));
        assert_eq!(group("margin"), Some("LAYOUT"));
        assert_eq!(group("font-size"), Some("TYPE"));
        assert_eq!(group("background-color"), Some("FILL"));
        assert_eq!(group("border-radius"), Some("APPEARANCE"));
        assert_eq!(group("border-color"), Some("STROKE"));
        assert_eq!(group("box-shadow"), Some("EFFECTS"));
        assert_eq!(group("opacity"), Some("APPEARANCE"));
    }

    #[test]
    fn numbers_pair_up_and_words_and_colors_take_a_row() {
        let all: Vec<(&'static Prop, ())> = SECTIONS
            .iter()
            .find(|(t, _)| *t == "TYPE")
            .unwrap()
            .1
            .iter()
            .map(|p| (p, ()))
            .collect();
        let keys: Vec<Vec<&str>> = rows(&all)
            .iter()
            .map(|r| r.iter().map(|(p, _)| p.key).collect())
            .collect();
        assert_eq!(
            keys,
            [
                vec!["font-family"],
                vec!["font-size", "font-weight"],
                vec!["line-height", "letter-spacing"],
                vec!["color"],
            ]
        );
    }

    #[test]
    fn a_gap_needs_items_and_a_stroke_color_needs_a_width() {
        let all: Vec<&Prop> = SECTIONS.iter().flat_map(|(_, l)| l.iter()).collect();
        let at = |k: &str| *all.iter().find(|p| p.key == k).unwrap();
        let block = c(&[("display", "block"), ("border-width", "0px")]);
        assert!(!applies(at("gap"), &block));
        assert!(!applies(at("border-color"), &block));
        let flex = c(&[("display", "flex"), ("border-width", "0px 1px")]);
        assert!(applies(at("gap"), &flex));
        assert!(applies(at("border-color"), &flex));
        assert!(applies(at("width"), &block));
    }

    #[test]
    fn more_than_one_selected_says_the_first_is_edited() {
        assert_eq!(multi_note(0), None);
        let n = multi_note(2).unwrap();
        assert!(n.starts_with("3 elements") && n.contains("first"), "{n}");
    }

    #[test]
    fn a_typed_value_edits_the_page_and_undo_restores_it() {
        use crate::canvas::element::{Session, patch};
        use crate::canvas::model::apply_edits;
        use std::sync::Arc;
        let html = "<body style='margin:0'><p id=a style='opacity:1;color:red'>hi</p></body>";
        let mut s = Session::open("f".into(), Arc::from(html), 200, 100, None, 1., 0.);
        let p = s.page();
        let n = p.children(p.body().unwrap())[0];
        let shown = |p: &Page, n, key: &str| {
            let all: Vec<&Prop> = SECTIONS.iter().flat_map(|(_, l)| l.iter()).collect();
            value(all.iter().find(|q| q.key == key).unwrap(), &computed(p, n))
        };
        assert_eq!(shown(p, n, "opacity"), "1");
        let typed = props::css(Kind::Number, "0.5").unwrap();
        let edits: Vec<_> = p
            .set_inline_style(n, "opacity", &typed)
            .into_iter()
            .collect();
        let patch = patch(s.html(), &edits).unwrap();
        // the other declarations stay
        assert!(patch.html.contains("opacity:0.5") && patch.html.contains("color:red"));
        s.apply(Arc::from(patch.html.as_str()), 200, 100, None, 0.);
        assert_eq!(shown(s.page(), n, "opacity"), "0.5");
        // the inverse patch is the undo
        let back = apply_edits(&patch.html, &patch.inverse).unwrap();
        assert_eq!(back, html);
        s.apply(Arc::from(back.as_str()), 200, 100, None, 0.);
        assert_eq!(shown(s.page(), n, "opacity"), "1");
    }
}
