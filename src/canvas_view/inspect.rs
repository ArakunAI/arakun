//! The inspector for the elements selected inside a frame: their text, layout, look, type,
//! fill and stroke, read from lienzo's computed styles and edited as inline styles
//! (`elements::Cmd`). The controls are the values: a number with a range is a row you
//! drag (a click types in it), alignment is a 3×3 pad, padding and margin come in pairs
//! that open to one field per side. Each change goes to every selected element in one
//! edit, shown at once and undone with Ctrl+Z.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement,
    ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, px, relative,
};
use lienzo::embed::{NodeRef, Page};

use super::elements::{Cmd, Decls};
use super::{CanvasView, side, tokens};
use crate::canvas::props::{self, Kind};
use crate::canvas::{client, element};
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

/// Where a confirmed value goes.
#[derive(Clone, Copy)]
enum Write {
    /// The property of that name.
    Own,
    /// These sides (or corners) of a shorthand; the others keep their value.
    Sides(&'static str, &'static [usize]),
}

/// A field: the property it sets, its label, how its value reads and writes, and for a
/// number one drags, its range and step.
struct Prop {
    key: &'static str,
    label: Text,
    kind: Kind,
    read: Read,
    write: Write,
    range: Option<(f32, f32, f32)>,
}

const fn prop(key: &'static str, label: Text, kind: Kind) -> Prop {
    Prop {
        key,
        label,
        kind,
        read: Read::Own,
        write: Write::Own,
        range: None,
    }
}

/// A number one drags between `min` and `max` (a typed one may go past them).
const fn slider(
    key: &'static str,
    label: &'static str,
    kind: Kind,
    range: (f32, f32, f32),
) -> Prop {
    Prop {
        range: Some(range),
        ..prop(key, Text::Plain(label), kind)
    }
}

/// A field for some sides of a shorthand, read from the first of them.
const fn sides(
    key: &'static str,
    label: &'static str,
    shorthand: &'static str,
    which: &'static [usize],
) -> Prop {
    Prop {
        key,
        label: Text::Plain(label),
        kind: Kind::Px,
        read: Read::Side(shorthand, which[0]),
        write: Write::Sides(shorthand, which),
        range: None,
    }
}

const VERTICAL: &[usize] = &[0, 2];
const HORIZONTAL: &[usize] = &[1, 3];
const ALL: &[usize] = &[0, 1, 2, 3];

/// Every field the inspector has. The arrows name a side; ↕ and ↔ a pair of them.
static PROPS: &[Prop] = &[
    prop("width", Text::Plain("W"), Kind::Px),
    prop("height", Text::Plain("H"), Kind::Px),
    slider("gap", "Gap", Kind::Px, (0., 64., 1.)),
    sides("padding-y", "↕", "padding", VERTICAL),
    sides("padding-x", "↔", "padding", HORIZONTAL),
    sides("padding-top", "↑", "padding", &[0]),
    sides("padding-right", "→", "padding", &[1]),
    sides("padding-bottom", "↓", "padding", &[2]),
    sides("padding-left", "←", "padding", &[3]),
    sides("margin-y", "↕", "margin", VERTICAL),
    sides("margin-x", "↔", "margin", HORIZONTAL),
    sides("margin-top", "↑", "margin", &[0]),
    sides("margin-right", "→", "margin", &[1]),
    sides("margin-bottom", "↓", "margin", &[2]),
    sides("margin-left", "←", "margin", &[3]),
    slider("opacity", "Opacity", Kind::Number, (0., 1., 0.01)),
    Prop {
        read: Read::Side("border-radius", 0),
        write: Write::Sides("border-radius", ALL),
        ..slider("border-radius", "Radius", Kind::Px, (0., 64., 1.))
    },
    sides("border-top-left-radius", "↖", "border-radius", &[0]),
    sides("border-top-right-radius", "↗", "border-radius", &[1]),
    sides("border-bottom-right-radius", "↘", "border-radius", &[2]),
    sides("border-bottom-left-radius", "↙", "border-radius", &[3]),
    prop("box-shadow", Text::Plain("Shadow"), Kind::Plain),
    prop("font-family", Text::Plain("Font"), Kind::Plain),
    slider("font-size", "Size", Kind::Px, (8., 96., 1.)),
    slider("font-weight", "Weight", Kind::Number, (100., 900., 100.)),
    slider("line-height", "Line", Kind::Px, (8., 96., 1.)),
    slider("letter-spacing", "Letters", Kind::Px, (-5., 20., 0.1)),
    prop("color", Text::Plain("Color"), Kind::Color),
    prop("background-color", Text::Plain("Color"), Kind::Color),
    Prop {
        read: Read::Side("border-width", 0),
        write: Write::Sides("border-width", ALL),
        ..slider("border-width", "Width", Kind::Px, (0., 16., 1.))
    },
    Prop {
        read: Read::Side("border-color", 0),
        ..prop("border-color", Text::Plain("Color"), Kind::Color)
    },
    prop(
        "z-index",
        Text::Key("canvas-view-field-z-index"),
        Kind::Number,
    ),
    prop("transform", Text::Plain("Transform"), Kind::Plain),
];

fn at(key: &str) -> &'static Prop {
    PROPS
        .iter()
        .find(|p| p.key == key)
        .unwrap_or_else(|| panic!("no inspector field {key}"))
}

/// The longhands of a shorthand the inspector writes, in its sides' order. Writing the
/// shorthand removes them, or one set earlier would still win over it.
fn longhands(shorthand: &str) -> [&'static str; 4] {
    match shorthand {
        "padding" => [
            "padding-top",
            "padding-right",
            "padding-bottom",
            "padding-left",
        ],
        "margin" => ["margin-top", "margin-right", "margin-bottom", "margin-left"],
        "border-radius" => [
            "border-top-left-radius",
            "border-top-right-radius",
            "border-bottom-right-radius",
            "border-bottom-left-radius",
        ],
        _ => [
            "border-top-width",
            "border-right-width",
            "border-bottom-width",
            "border-left-width",
        ],
    }
}

/// The shorthand with `typed` on the sides `which` and the computed value elsewhere,
/// as short as CSS writes it: `8 16` for the vertical pair of `0 16`.
fn with_sides(computed: &str, which: &[usize], typed: &str) -> String {
    let mut v: Vec<String> = props::sides(computed)
        .iter()
        .map(|s| props::shown(Kind::Px, s))
        .collect();
    for &i in which {
        v[i] = typed.trim().to_string();
    }
    props::collapse(v).join(" ")
}

/// The steps of the shadow, none to the largest.
const SHADOWS: &[&str] = &[
    "none",
    "0 1px 2px rgba(0, 0, 0, 0.2)",
    "0 4px 12px rgba(0, 0, 0, 0.25)",
    "0 12px 32px rgba(0, 0, 0, 0.3)",
    "0 24px 64px rgba(0, 0, 0, 0.35)",
];

/// The step closest to a computed shadow, by its blur: none, then small to large.
fn shadow_step(computed: &str) -> usize {
    if computed.trim().is_empty() || computed.trim() == "none" {
        return 0;
    }
    // the lengths of the first shadow, the color aside: x, y, blur, spread
    let first = computed.split("),").next().unwrap_or(computed);
    let lengths: Vec<f32> = first
        .split_whitespace()
        .filter_map(|w| w.strip_suffix("px").and_then(|n| n.parse().ok()))
        .collect();
    let blur = lengths.get(2).copied().unwrap_or(0.);
    [2., 12., 32., 64.]
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - blur).abs().total_cmp(&(b.1 - blur).abs()))
        .map_or(1, |(i, _)| i + 1)
}

/// Whether some side of `border-width` is wider than nothing.
fn has_border(computed: &HashMap<&str, String>) -> bool {
    props::sides(computed.get("border-width").map_or("", String::as_str))
        .iter()
        .any(|w| {
            w.trim_end_matches("px")
                .parse::<f32>()
                .is_ok_and(|n| n > 0.)
        })
}

/// Whether the element paints a background color.
fn has_fill(computed: &HashMap<&str, String>) -> bool {
    props::parse_color(computed.get("background-color").map_or("", String::as_str))
        .is_some_and(|c| c[3] > 0)
}

/// Whether a shorthand's sides differ, so a pair of fields can't say them.
fn uneven(shorthand: &str, computed: &HashMap<&str, String>) -> bool {
    let s = props::sides(computed.get(shorthand).map_or("", String::as_str));
    if shorthand == "border-radius" {
        s.iter().any(|x| *x != s[0])
    } else {
        s[0] != s[2] || s[1] != s[3]
    }
}

/// Properties picked from a few values, shown as segmented controls.
type Choice = &'static [(&'static str, &'static str)];

const DISPLAY: Choice = &[
    ("block", "Block"),
    ("flex", "Flex"),
    ("grid", "Grid"),
    ("inline-block", "Inline"),
    ("none", "None"),
];
const TEXT_ALIGN: Choice = &[
    ("left", "Left"),
    ("center", "Center"),
    ("right", "Right"),
    ("justify", "Justify"),
];

/// Where a pad cell puts the items on one axis, for flex and for grid.
const FLEX_AT: [&str; 3] = ["flex-start", "center", "flex-end"];
const GRID_AT: [&str; 3] = ["start", "center", "end"];

/// Which third (0 start, 1 center, 2 end) a computed alignment puts the items in.
fn third(v: &str) -> Option<usize> {
    match v {
        "flex-start" | "start" | "normal" | "stretch" | "legacy" | "left" | "self-start" => Some(0),
        "center" => Some(1),
        "flex-end" | "end" | "right" | "self-end" => Some(2),
        _ => None,
    }
}

/// A number dragged in a row: which field, where the drag began and the value then,
/// and the value now once the pointer has moved.
pub(super) struct Scrub {
    key: &'static str,
    x0: f32,
    v0: f32,
    now: Option<f32>,
}

/// How far the pointer goes to drag a number across its whole range.
const SCRUB_SPAN: f32 = 240.;
/// How far it moves before a press is a drag, not a click to type.
const SCRUB_SLOP: f32 = 3.;

/// The inspector's fields for the elements they were made for.
#[derive(Default)]
pub(super) struct Fields {
    /// The frame and the path of the element they were made for, the other elements
    /// selected with it, and the layout they last read.
    of: Option<(String, Vec<u32>)>,
    with: Vec<Vec<u32>>,
    version: u64,
    /// What they show. It stays while a layout is on its way.
    pub(super) shown: Option<Rc<Shown>>,
    inputs: Vec<Input>,
    text: Option<(Entity<TextInput>, gpui::Subscription)>,
    subs: Vec<gpui::Subscription>,
    /// The number being dragged, and the one being typed in.
    scrub: Option<Scrub>,
    editing: Option<&'static str>,
    /// The shorthands shown one field per side though their sides match.
    split: HashSet<&'static str>,
    /// The shadow's own field, and the advanced fields, are open.
    shadow_open: bool,
    advanced: bool,
    /// The color field whose tokens are listed under it.
    pub(super) tokens: Option<&'static str>,
}

/// Where a field is typed in.
struct Input {
    prop: &'static Prop,
    input: Entity<TextInput>,
    /// What it was last filled with or sent as. Any other text in it is being typed, and
    /// stays through a layout.
    settled: SharedString,
}

impl Fields {
    pub(super) fn input(&self, key: &str) -> Option<&Entity<TextInput>> {
        self.inputs
            .iter()
            .find(|i| i.prop.key == key)
            .map(|i| &i.input)
    }
}

/// The selection as the panel shows it.
pub(super) struct Shown {
    /// The first element's name and tag, and how many are selected.
    name: String,
    tag: String,
    count: usize,
    values: Values,
    /// The color tokens it can take.
    pub(super) colors: Vec<tokens::Token>,
}

/// What the fields show: the element's computed styles, and the token each of its colors
/// comes from, by field.
#[derive(Default)]
struct Values {
    styles: HashMap<&'static str, String>,
    tokens: HashMap<&'static str, String>,
    /// The fields that hold another value in another selected element, and the shorthands
    /// whose sides differ in one of them.
    mixed: HashSet<&'static str>,
    uneven: HashSet<&'static str>,
}

/// The properties behind the controls that are no field: segments, toggles, the pad and
/// the steps of the shadow.
const CONTROLS: &[&str] = &[
    "display",
    "flex-direction",
    "flex-wrap",
    "justify-content",
    "justify-items",
    "align-items",
    "overflow",
    "box-shadow",
    "text-align",
];

impl std::ops::Deref for Values {
    type Target = HashMap<&'static str, String>;

    fn deref(&self) -> &Self::Target {
        &self.styles
    }
}

/// A field's value as the inspector shows it: a color by its token's name, nothing for one
/// that differs between the selected elements.
fn value(p: &Prop, c: &Values) -> String {
    if c.mixed.contains(p.key) {
        return String::new();
    }
    match c.tokens.get(p.key) {
        Some(name) => name.clone(),
        None => plain(p, c),
    }
}

impl Input {
    /// Puts the field's value in, or says that it is mixed. It is selected in a field one
    /// is in, so typing replaces it.
    fn fill(&mut self, c: &Values, focused: bool, cx: &mut Context<CanvasView>) {
        let p = self.prop;
        let empty = match p.write {
            _ if !c.mixed.contains(p.key) => p.label.get(),
            // the word doesn't fit in the field of a single side or corner
            Write::Sides(_, [_]) => "–".into(),
            _ => t!("canvas-view-mixed"),
        };
        self.settled = value(p, c).into();
        let text = self.settled.clone();
        self.input.update(cx, |i, cx| {
            i.set_placeholder(empty, cx);
            i.set_text(text, cx);
            if focused {
                i.select_all_text(cx);
            } else {
                i.caret_to_start(cx);
            }
        });
    }
}

/// A field's value, from `computed`.
fn plain(p: &Prop, computed: &HashMap<&str, String>) -> String {
    let raw = match p.read {
        Read::Own => computed.get(p.key).map_or("", String::as_str),
        Read::Side(of, i) => {
            let sides = props::sides(computed.get(of).map_or("", String::as_str));
            return props::shown(p.kind, &sides[i]);
        }
    };
    if p.key == "opacity" {
        return raw.trim().parse::<f32>().map_or_else(
            |_| raw.to_string(),
            |o| format!("{}%", props::num(o * 100.)),
        );
    }
    props::shown(p.kind, raw)
}

/// A field's value as a number to drag from: its first length, a percent as a fraction.
fn number(p: &Prop, shown: &str) -> Option<f32> {
    let first = shown.split_whitespace().next()?;
    let n: f32 = first.trim_end_matches(['%', 'x', 'p']).parse().ok()?;
    Some(if first.ends_with('%') { n / 100. } else { n })
        .filter(|n| n.is_finite())
        .map(|n| {
            if p.key == "opacity" {
                n.clamp(0., 1.)
            } else {
                n
            }
        })
}

/// A dragged number as one types it: opacity in percent.
fn typed(p: &Prop, v: f32) -> String {
    if p.key == "opacity" {
        format!("{}%", props::num((v * 100.).round()))
    } else {
        props::num(v)
    }
}

/// Where a drag that began at `v0` puts the value after `dx` px: it moves the whole range
/// in `SCRUB_SPAN`, keeps to the step, and stays in the range unless it began outside.
fn scrubbed((min, max, step): (f32, f32, f32), v0: f32, dx: f32) -> f32 {
    let v = v0 + dx * (max - min) / SCRUB_SPAN;
    let v = (v / step).round() * step;
    v.clamp(min.min(v0), max.max(v0))
}

/// The declarations a confirmed value sets, or None when it is not a value.
fn edit(p: &Prop, typed: &str, computed: &HashMap<&str, String>) -> Option<Decls> {
    let typed = if p.key == "opacity" {
        match typed
            .trim()
            .strip_suffix('%')
            .map(|n| n.trim().parse::<f32>())
        {
            Some(Ok(n)) => props::num(n / 100.),
            _ => typed.to_string(),
        }
    } else {
        typed.to_string()
    };
    match p.write {
        Write::Own => Some(vec![(p.key, props::css(p.kind, &typed)?)]),
        Write::Sides(shorthand, which) => {
            let now = computed.get(shorthand).map_or("", String::as_str);
            let v = props::css(Kind::Px, &with_sides(now, which, &typed))?;
            let mut decls = vec![(shorthand, v)];
            decls.extend(longhands(shorthand).map(|l| (l, String::new())));
            // a width alone draws nothing on an element that has no border yet
            if p.key == "border-width" && !has_border(computed) {
                decls.push(("border-style", "solid".into()));
            }
            Some(decls)
        }
    }
}

/// What `typed` in the field `key` sets on each element of `paths`: a token goes by its
/// name, and an element that has the value already is left alone. None when it is not a
/// value.
pub(super) fn field_edits(
    page: &Page,
    paths: &[Vec<u32>],
    key: &str,
    typed: &str,
    canvas: &[client::Token],
) -> Option<Vec<(Vec<u32>, Decls)>> {
    let (p, typed) = (at(key), typed.trim());
    let mut out = Vec::new();
    for path in paths {
        let Some(n) = page.node_at_path(path) else {
            continue;
        };
        let c = computed(page, n);
        if typed == value(p, &c) {
            continue;
        }
        let decls = if typed.starts_with("--") {
            edit(p, &tokens::css(page, n, canvas, typed)?, &c)
        } else {
            edit(p, typed, &c)
        };
        out.push((path.clone(), decls?));
    }
    Some(out)
}

/// The values of one element.
fn computed(page: &Page, n: NodeRef) -> Values {
    let styles = page.computed(n).into_iter().collect();
    let tokens = tokens::used(page, n, &styles);
    let uneven = ["padding", "margin", "border-radius"]
        .into_iter()
        .filter(|s| uneven(s, &styles))
        .collect();
    Values {
        styles,
        tokens,
        uneven,
        mixed: HashSet::new(),
    }
}

/// The values of several elements: the first one's, with what the others have otherwise
/// marked in the fields and left out of the other controls.
fn shared(page: &Page, nodes: &[NodeRef]) -> Values {
    let mut all = nodes.iter().map(|&n| computed(page, n));
    let mut c = all.next().unwrap_or_default();
    let (mut mixed, mut unlike) = (HashSet::new(), Vec::new());
    for o in all {
        let unlike_field = |p: &&Prop| value(p, &o) != value(p, &c);
        mixed.extend(PROPS.iter().filter(unlike_field).map(|p| p.key));
        unlike.extend(CONTROLS.iter().filter(|k| o.get(*k) != c.get(*k)));
        c.uneven.extend(o.uneven);
    }
    c.mixed = mixed;
    c.styles.retain(|k, _| !unlike.contains(&k));
    c
}

impl CanvasView {
    /// The selected element and its page, when one is selected in the entered frame.
    pub(super) fn inspected(&self) -> Option<(&Page, NodeRef)> {
        let id = self.elements.frame.as_deref()?;
        let n = self.elements.node?;
        let page = self.element_page(id)?;
        Some((page, n))
    }

    /// Whether the panel holds the selected elements' fields. They stay while the page is
    /// away being laid out again: an edit doesn't close the panel for a moment.
    pub(super) fn inspecting(&self) -> bool {
        let e = &self.elements;
        let away = || {
            let of = e.frame.as_deref().filter(|_| e.path.is_some());
            e.fields.shown.is_some() && of.is_some_and(|id| self.element_adopts(id))
        };
        self.inspected().is_some() || away()
    }

    /// The canvas's design tokens, which any field takes by name.
    pub(super) fn canvas_tokens(&self) -> &[client::Token] {
        self.remote.as_ref().map_or(&[], |r| &r.tokens)
    }

    /// Reads the selection again when it or its layout changed: makes the fields for a
    /// newly selected element, and brings the ones nobody is typing in up to date.
    fn ensure_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // a number typed in and left without Enter goes back to its row
        let fields = &mut self.elements.fields;
        if let Some(key) = fields.editing
            && fields
                .input(key)
                .is_none_or(|i| !i.focus_handle(cx).is_focused(window))
        {
            fields.editing = None;
        }
        let Some((page, n)) = self.inspected() else {
            if !self.inspecting() {
                self.elements.fields = Fields::default();
            }
            return;
        };
        let of = self.elements.frame.clone().map(|f| (f, page.path(n)));
        let new = self.elements.fields.of != of;
        let (version, with) = (self.elements.version, &self.elements.also);
        if !new && self.elements.fields.version == version && self.elements.fields.with == *with {
            return;
        }
        let nodes = self.chosen();
        let shown = Rc::new(Shown {
            name: page.display_name(n),
            tag: page.tag(n).to_string(),
            count: nodes.len(),
            values: shared(page, &nodes),
            colors: tokens::colors(&page.variables(n), self.canvas_tokens()),
        });
        // the text of one element, not the first of several
        let text = (nodes.len() == 1)
            .then(|| element::editable_text(page, n))
            .flatten();
        let with = with.clone();
        if new {
            let advanced = self.elements.fields.advanced;
            self.elements.fields = Fields {
                of,
                advanced,
                ..Fields::default()
            };
            for p in PROPS {
                let input = cx.new(|cx| TextInput::new(p.label.get(), cx));
                let sub = cx.subscribe_in(&input, window, move |this: &mut Self, i, ev, w, cx| {
                    this.field_event(p, i, ev, w, cx)
                });
                self.elements.fields.subs.push(sub);
                self.elements.fields.inputs.push(Input {
                    prop: p,
                    input,
                    settled: SharedString::default(),
                });
            }
        }
        let fields = &mut self.elements.fields;
        (fields.version, fields.with) = (version, with);
        for i in &mut fields.inputs {
            let focused = i.input.focus_handle(cx).is_focused(window);
            if !focused || i.input.read(cx).text() == &*i.settled {
                i.fill(&shown.values, focused, cx);
            }
        }
        fields.shown = Some(shown);
        match (&fields.text, text) {
            (Some((input, _)), Some(t)) => {
                if !input.focus_handle(cx).is_focused(window) && input.read(cx).text() != t {
                    input.update(cx, |i, cx| i.set_text(t, cx));
                }
            }
            (_, None) => fields.text = None,
            (None, Some(t)) => {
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
                fields.text = Some((input, sub));
            }
        }
    }

    /// What happens in a field.
    fn field_event(
        &mut self,
        p: &'static Prop,
        input: &Entity<TextInput>,
        ev: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            InputEvent::Submit => {
                let typed = input.read(cx).text().to_string();
                self.elements.fields.editing = None;
                self.settle(p.key, &typed);
                self.submit_field(p, &typed, cx);
            }
            // a name typed in a color field opens its tokens, and searches them
            InputEvent::Changed
                if p.kind == Kind::Color && input.focus_handle(cx).is_focused(window) =>
            {
                let fields = &mut self.elements.fields;
                let text = input.read(cx).text();
                let put = |i: &Input| i.prop.key == p.key && *i.settled == *text;
                if text.starts_with("--") && !fields.inputs.iter().any(put) {
                    fields.tokens = Some(p.key);
                }
                cx.notify();
            }
            InputEvent::Cancel => {
                let fields = &mut self.elements.fields;
                fields.editing = None;
                fields.tokens = None;
                let i = fields.inputs.iter_mut().find(|i| i.prop.key == p.key);
                if let (Some(i), Some(shown)) = (i, fields.shown.clone()) {
                    i.fill(&shown.values, false, cx);
                }
                cx.notify();
            }
            _ => {}
        }
    }

    /// What is in field `key` was sent: the next layout may put its value there.
    fn settle(&mut self, key: &str, text: &str) {
        let mut inputs = self.elements.fields.inputs.iter_mut();
        if let Some(i) = inputs.find(|i| i.prop.key == key) {
            i.settled = text.to_string().into();
        }
    }

    /// Enter in a field: its value, or the token the open list found.
    fn submit_field(&mut self, p: &'static Prop, typed: &str, cx: &mut Context<Self>) {
        let listed = self.elements.fields.tokens.take() == Some(p.key);
        let found = (self.elements.fields.shown.as_ref())
            .filter(|_| listed)
            .and_then(|s| tokens::found(&s.colors, typed, &value(p, &s.values)));
        match found {
            Some(name) => self.pick_token(p.key, &name, cx),
            None => self.submit_prop(p, typed, cx),
        }
    }

    /// Sets a color to a token picked in the list.
    pub(super) fn pick_token(&mut self, key: &'static str, name: &str, cx: &mut Context<Self>) {
        self.elements.fields.tokens = None;
        if let Some(input) = self.elements.fields.input(key).cloned() {
            input.update(cx, |i, cx| {
                i.set_text(name.to_string(), cx);
                i.caret_to_start(cx);
            });
        }
        self.settle(key, name);
        self.submit_prop(at(key), name, cx);
    }

    /// Sets a field of every selected element to what was typed in it. A mixed one left
    /// empty stays as it is.
    fn submit_prop(&mut self, p: &'static Prop, typed: &str, cx: &mut Context<Self>) {
        cx.notify();
        let shown = self.elements.fields.shown.as_ref();
        if shown.is_none_or(|s| typed.trim() == value(p, &s.values)) {
            return;
        }
        let (key, typed) = (p.key, typed.to_string());
        let also = self.elements.also.clone();
        self.element_edit(Cmd::Field { key, typed, also }, cx);
    }

    fn submit_text(&mut self, typed: &str, cx: &mut Context<Self>) {
        let now = self
            .inspected()
            .and_then(|(page, n)| element::editable_text(page, n));
        if now.as_deref() != Some(typed) {
            self.element_edit(Cmd::Text(typed.to_string()), cx);
            cx.notify();
        }
    }

    /// Sets declarations of every selected element in one edit.
    fn set_styles(&mut self, decls: Decls, cx: &mut Context<Self>) {
        let e = &self.elements;
        let all = e.path.iter().chain(&e.also);
        let all = all.map(|p| (p.clone(), decls.clone())).collect();
        self.element_edit(Cmd::Each(all), cx);
        cx.notify();
    }

    /// Follows the pointer while a number is dragged.
    fn scrub_to(&mut self, x: f32, cx: &mut Context<Self>) {
        let Some(s) = self.elements.fields.scrub.as_mut() else {
            return;
        };
        let dx = x - s.x0;
        if s.now.is_none() && dx.abs() < SCRUB_SLOP {
            return;
        }
        let Some(range) = at(s.key).range else {
            return;
        };
        let v = scrubbed(range, s.v0, dx);
        if s.now != Some(v) {
            s.now = Some(v);
            cx.notify();
        }
    }

    /// Ends a drag: a moved one sets the value, a click opens the field to type in.
    fn scrub_release(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.elements.fields.scrub.take() else {
            return;
        };
        let p = at(s.key);
        match s.now {
            Some(v) => self.submit_prop(p, &typed(p, v), cx),
            None => {
                self.elements.fields.editing = Some(s.key);
                if let Some(input) = self.elements.fields.input(s.key).cloned() {
                    window.focus(&input.focus_handle(cx), cx);
                    input.update(cx, |i, cx| i.select_all_text(cx));
                }
                cx.notify();
            }
        }
    }

    /// The right panel while elements are selected inside a frame.
    pub(super) fn element_inspector(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        self.ensure_fields(window, cx);
        let shown = self.elements.fields.shown.clone()?;
        let c = &shown.values;
        let many = shown.count > 1;
        let name = if many {
            t!("canvas-view-elements-count", count = shown.count)
        } else {
            shown.name.clone().into()
        };
        let editable = self.remote.is_some();
        let ask = editable.then(|| self.ask_section(cx));
        let display = c.get("display").map_or("", String::as_str);
        let (flex, grid) = (display.contains("flex"), display.contains("grid"));
        let mut body = div().flex().flex_col().gap(ui::sp(8.)).p(ui::sp(12.));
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
                .when(!many, |d| {
                    let tag = format!("<{}>", shown.tag);
                    d.child(ui::text(Type::Mono, theme::text_faint(), tag))
                }),
        );
        if !editable {
            body = body.child(ui::text(
                Type::Caption,
                theme::text_subtle(),
                t!("canvas-view-read-only"),
            ));
        }
        if many && editable {
            body = body.child(ui::text(
                Type::Caption,
                theme::text_subtle(),
                t!("canvas-view-multi-all"),
            ));
        }
        body = body.children(ask);
        if let Some((input, _)) = &self.elements.fields.text {
            body = body
                .child(heading(&t!("canvas-view-text-heading")))
                .child(ui::field().child(input.clone()))
                .child(ui::text(
                    Type::Caption,
                    theme::text_faint(),
                    crate::platform::shortcut_label(&t!("canvas-view-text-hint")),
                ));
        }

        // the box: how it lays out its items, its size, its space inside and around
        body = body
            .child(heading("LAYOUT"))
            .child(choice("display", DISPLAY, c, cx));
        if flex {
            body = body.child(self.direction(c, cx));
        }
        if flex || grid {
            body = body.child(
                div()
                    .flex()
                    .gap(ui::sp(8.))
                    .child(self.align_pad(flex, c, cx))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(ui::sp(4.))
                            .child(self.slider("gap", c, cx))
                            .when(flex, |d| d.child(spread(c, cx))),
                    ),
            );
        }
        body = body
            .child(
                div()
                    .flex()
                    .gap(ui::sp(8.))
                    .child(cell(self.boxed("width", c)))
                    .child(cell(self.boxed("height", c))),
            )
            .child(self.sides_of("padding", &t!("canvas-view-field-padding"), c, cx))
            .child(self.sides_of("margin", &t!("canvas-view-field-margin"), c, cx));

        // how it looks
        let clip = c.get("overflow").is_some_and(|o| o != "visible");
        let corners = self.elements.fields.split.contains("border-radius")
            || c.uneven.contains("border-radius");
        body = body
            .child(heading("APPEARANCE"))
            .child(self.slider("opacity", c, cx))
            .child(
                div()
                    .flex()
                    .gap(ui::sp(8.))
                    .child(cell(self.slider("border-radius", c, cx)))
                    .child(
                        toggle(
                            "inspect-corners",
                            "dashboard-square01",
                            t!("canvas-view-each-corner"),
                            corners,
                        )
                        // action: none, opens more fields of this view's inspector.
                        .on_click(cx.listener(|this, _, _, cx| split(this, "border-radius", cx))),
                    )
                    .child(
                        // action: none, changes this view's selected element.
                        toggle("inspect-clip", "artboard", t!("canvas-view-clip"), clip).on_click(
                            cx.listener(move |this, _, _, cx| {
                                let v = if clip { "visible" } else { "hidden" };
                                this.set_styles(vec![("overflow", v.into())], cx);
                            }),
                        ),
                    ),
            )
            .when(corners, |d| {
                d.child(self.row(
                    &[
                        "border-top-left-radius",
                        "border-top-right-radius",
                        "border-bottom-right-radius",
                        "border-bottom-left-radius",
                    ],
                    c,
                ))
            })
            .child(self.shadow(c, cx))
            .when(self.elements.fields.shadow_open, |d| {
                d.child(self.boxed("box-shadow", c))
            });

        // its text
        body = body
            .child(heading("TYPE"))
            .child(self.boxed("font-family", c))
            .child(
                div()
                    .flex()
                    .gap(ui::sp(8.))
                    .child(cell(self.slider("font-size", c, cx)))
                    .child(cell(self.slider("font-weight", c, cx))),
            )
            .child(
                div()
                    .flex()
                    .gap(ui::sp(8.))
                    .child(cell(self.slider("line-height", c, cx)))
                    .child(cell(self.slider("letter-spacing", c, cx))),
            )
            .child(choice("text-align", TEXT_ALIGN, c, cx))
            .child(
                self.boxed("color", c)
                    .children(self.tokens_button("color", cx)),
            )
            .children(self.token_list("color", &value(at("color"), c), cx));

        // fill and stroke: a line with + until some element has one
        let fill = has_fill(c) || c.mixed.contains("background-color");
        body = body.child(section(
            "FILL",
            fill,
            t!("canvas-view-fill-add"),
            t!("canvas-view-fill-remove"),
            cx.listener(move |this, _, _, cx| {
                let v = if fill { "transparent" } else { "#ffffff" };
                this.set_styles(vec![("background-color", v.into())], cx);
            }),
        ));
        if fill {
            let key = "background-color";
            body = body
                .child(self.boxed(key, c).children(self.tokens_button(key, cx)))
                .children(self.token_list(key, &value(at(key), c), cx));
        }
        let stroke = has_border(c) || c.mixed.contains("border-width");
        body = body.child(section(
            "STROKE",
            stroke,
            t!("canvas-view-border-add"),
            t!("canvas-view-border-remove"),
            cx.listener(move |this, _, _, cx| {
                let decls = if stroke {
                    vec![("border-width", "0".into())]
                } else {
                    vec![
                        ("border-width", "1px".into()),
                        ("border-style", "solid".into()),
                        ("border-color", "#000000".into()),
                    ]
                };
                this.set_styles(decls, cx);
            }),
        ));
        if stroke {
            let key = "border-color";
            let color = self.boxed(key, c).children(self.tokens_button(key, cx));
            body = body
                .child(
                    div()
                        .flex()
                        .gap(ui::sp(8.))
                        .child(cell(self.slider("border-width", c, cx)))
                        .child(cell(color)),
                )
                .children(self.token_list(key, &value(at(key), c), cx));
        }

        // what is rarely changed
        let open = self.elements.fields.advanced;
        body = body.child(
            div()
                .id("inspect-advanced")
                .map(|d| ui::labelled(d, Role::Button, t!("canvas-view-advanced")))
                .aria_expanded(open)
                .flex()
                .items_center()
                .h(px(ui::BUTTON_H))
                .mt(ui::sp(4.))
                .cursor_pointer()
                .child(ui::overline(&t!("canvas-view-advanced")).flex_1())
                .child(
                    ui::icon(
                        if open {
                            "arrow-down01"
                        } else {
                            "arrow-right01"
                        },
                        12.,
                    )
                    .text_color(theme::text_subtle()),
                )
                // action: none, opens more fields of this view's inspector.
                .on_click(cx.listener(|this, _, _, cx| {
                    this.elements.fields.advanced = !this.elements.fields.advanced;
                    cx.notify();
                })),
        );
        if open {
            body = body
                .child(self.boxed("z-index", c))
                .child(self.boxed("transform", c));
        }

        let view = cx.entity().downgrade();
        let dragging = self.elements.fields.scrub.is_some();
        let content = div()
            .flex()
            .flex_col()
            .flex_none()
            .when(dragging, |d| d.child(scrub_listener(view)))
            .child(
                div()
                    .px(ui::sp(12.))
                    .pt(ui::sp(10.))
                    .child(ui::overline("ELEMENT")),
            )
            .child(body);
        Some(
            side::right_panel("canvas-element-inspector", self.right_kind()?, content)
                .into_any_element(),
        )
    }

    /// A number as a row one drags: the label on the left, the value on the right and a
    /// bar for where it sits in its range. A click types in it.
    fn slider(&self, key: &'static str, c: &Values, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = at(key);
        let Some((min, max, _)) = p.range else {
            return self.boxed(key, c).into_any_element();
        };
        let fields = &self.elements.fields;
        let input = fields.input(key).cloned();
        if fields.editing == Some(key)
            && let Some(input) = input
        {
            return ui::field()
                .w_full()
                .min_w_0()
                .child(label(p.label.get()))
                .child(div().flex_1().min_w_0().child(input))
                .into_any_element();
        }
        let mixed = c.mixed.contains(key);
        let now = fields
            .scrub
            .as_ref()
            .filter(|s| s.key == key)
            .and_then(|s| s.now);
        let v = now.or_else(|| number(p, &value(p, c)));
        let text: SharedString = match now {
            Some(v) => typed(p, v).into(),
            None if mixed => t!("canvas-view-mixed"),
            None => value(p, c).into(),
        };
        let frac = v.map_or(0., |v| ((v - min) / (max - min)).clamp(0., 1.));
        // a mixed one drags from the first element's
        let v0 = v.or_else(|| number(p, &plain(p, c)));
        let v0 = v0.unwrap_or(min.max(0.));
        ui::field()
            .id(key)
            .map(|d| ui::labelled(d, Role::Slider, p.label.get()))
            .aria_value(text.clone())
            .relative()
            .w_full()
            .min_w_0()
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .child(
                // the bar, under the words; its corners follow the field's inside
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(relative(frac))
                    .rounded_l(ui::nested(ui::RADIUS, 1.))
                    .when(frac >= 1., |d| d.rounded(ui::nested(ui::RADIUS, 1.)))
                    .bg(theme::fill_selected()),
            )
            .child(label(p.label.get()).relative())
            .child(div().flex_1())
            .child(
                ui::text(
                    Type::Label,
                    if mixed && now.is_none() {
                        theme::text_subtle()
                    } else {
                        theme::content()
                    },
                    text,
                )
                .relative()
                .truncate(),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.elements.fields.scrub = Some(Scrub {
                        key,
                        x0: e.position.x.as_f32(),
                        v0,
                        now: None,
                    });
                    cx.notify();
                }),
            )
            // a quick click lets go before the window-wide listener is there
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| this.scrub_release(window, cx)),
            )
            .into_any_element()
    }

    /// A field with its label inside, and a swatch of its color when it holds one.
    fn boxed(&self, key: &'static str, c: &Values) -> gpui::Div {
        let p = at(key);
        let swatch = (p.kind == Kind::Color && !c.mixed.contains(key))
            .then(|| props::parse_color(&plain(p, c)))
            .flatten();
        ui::field()
            .w_full()
            .min_w_0()
            .gap(ui::sp(6.))
            .when(swatch.is_none(), |d| d.child(label(p.label.get())))
            .when_some(swatch, |d, c| d.child(swatch_of(c)))
            .when_some(self.elements.fields.input(key).cloned(), |d, input| {
                d.child(div().flex_1().min_w_0().child(input))
            })
    }

    /// A row of fields that share it.
    fn row(&self, keys: &[&'static str], c: &Values) -> gpui::Div {
        div()
            .flex()
            .gap(ui::sp(6.))
            .children(keys.iter().map(|k| cell(self.boxed(k, c))))
    }

    /// Padding or margin: a vertical and a horizontal field, or one per side when they
    /// differ or the button beside them asks.
    fn sides_of(
        &self,
        shorthand: &'static str,
        title: &str,
        c: &Values,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let four = self.elements.fields.split.contains(shorthand) || c.uneven.contains(shorthand);
        let keys: Vec<&'static str> = PROPS
            .iter()
            .filter(|p| matches!(p.write, Write::Sides(s, w) if s == shorthand && (w.len() == 1) == four))
            .map(|p| p.key)
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(ui::sp(4.))
            .child(ui::text(
                Type::Caption,
                theme::text_subtle(),
                title.to_string(),
            ))
            .child(
                self.row(&keys, c).child(
                    toggle(
                        gpui::ElementId::Name(format!("inspect-sides-{shorthand}").into()),
                        "dashboard-square01",
                        t!("canvas-view-each-side"),
                        four,
                    )
                    // action: none, opens more fields of this view's inspector.
                    .on_click(cx.listener(move |this, _, _, cx| split(this, shorthand, cx))),
                ),
            )
    }

    /// The direction of a flex box's items, and whether they wrap.
    fn direction(&self, c: &HashMap<&str, String>, cx: &mut Context<Self>) -> gpui::Div {
        let column = c.get("flex-direction").map(|d| d.starts_with("column"));
        let wrap = c.get("flex-wrap").is_some_and(|w| w.starts_with("wrap"));
        let dir = |id: &'static str,
                   icon: &'static str,
                   label: &'static str,
                   v: &'static str,
                   on: bool| {
            ui::segment(id, Some(icon), label, on)
                .flex_1()
                .justify_center()
                // action: none, changes this view's selected element.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_styles(vec![("flex-direction", v.into())], cx);
                }))
        };
        div()
            .flex()
            .gap(ui::sp(8.))
            .child(
                ui::segmented()
                    .flex_1()
                    .child(dir(
                        "inspect-row",
                        "arrow-right01",
                        "Row",
                        "row",
                        column == Some(false),
                    ))
                    .child(dir(
                        "inspect-column",
                        "arrow-down01",
                        "Column",
                        "column",
                        column == Some(true),
                    )),
            )
            .child(
                toggle(
                    "inspect-wrap",
                    "arrow-turn-backward",
                    t!("canvas-view-wrap"),
                    wrap,
                )
                // action: none, changes this view's selected element.
                .on_click(cx.listener(move |this, _, _, cx| {
                    let v = if wrap { "nowrap" } else { "wrap" };
                    this.set_styles(vec![("flex-wrap", v.into())], cx);
                })),
            )
    }

    /// The 3×3 pad: the cell lit is where the items sit, and a click puts them there.
    /// Spread items light their whole line.
    fn align_pad(&self, flex: bool, c: &Values, cx: &mut Context<Self>) -> gpui::Div {
        let column = flex
            && c.get("flex-direction")
                .is_some_and(|d| d.starts_with("column"));
        let (main_key, cross_key) = if flex {
            ("justify-content", "align-items")
        } else {
            ("justify-items", "align-items")
        };
        let get = |k: &str| c.get(k).map_or("", String::as_str);
        let spread = flex && get(main_key) == "space-between";
        let main = third(get(main_key));
        let cross = third(get(cross_key));
        let at_ = if flex { FLEX_AT } else { GRID_AT };
        const CELL: f32 = 20.;
        let mut pad = div()
            .flex()
            .flex_col()
            .flex_none()
            .justify_center()
            .p(ui::sp(4.))
            .rounded(ui::rad(ui::RADIUS))
            .border_1()
            .border_color(theme::border_strong())
            .bg(theme::background());
        for row in 0..3 {
            let mut line = div().flex();
            for col in 0..3 {
                // a row box's main axis runs across, a column box's down
                let (m, x) = if column { (row, col) } else { (col, row) };
                let lit = cross == Some(x) && (spread || main == Some(m));
                line = line.child(
                    div()
                        .id(("inspect-align", row * 3 + col))
                        .map(|d| {
                            ui::labelled(
                                d,
                                Role::Button,
                                t!("canvas-view-align-cell", row = row + 1, column = col + 1),
                            )
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(CELL))
                        .rounded(ui::rad(ui::RADIUS_SM))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::fill_hover()))
                        .child(if lit {
                            div()
                                .w(px(if column { 4. } else { 10. }))
                                .h(px(if column { 10. } else { 4. }))
                                .rounded_full()
                                .bg(theme::accent())
                        } else {
                            div().size(px(3.)).rounded_full().bg(theme::text_faint())
                        })
                        // action: none, changes this view's selected element.
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let mut decls = vec![(cross_key, at_[x].to_string())];
                            if !spread {
                                decls.push((main_key, at_[m].to_string()));
                            }
                            this.set_styles(decls, cx);
                        })),
                );
            }
            pad = pad.child(line);
        }
        pad
    }

    /// The shadow in steps, none to large, and a button that opens its own field.
    fn shadow(&self, c: &HashMap<&str, String>, cx: &mut Context<Self>) -> gpui::Div {
        let step = c.get("box-shadow").map(|s| shadow_step(s));
        let open = self.elements.fields.shadow_open;
        div()
            .flex()
            .gap(ui::sp(8.))
            .child(
                ui::field()
                    .flex_1()
                    .min_w_0()
                    .child(label(t!("canvas-view-shadow")))
                    .child(div().flex_1())
                    .children(SHADOWS.iter().enumerate().map(|(i, css)| {
                        let on = Some(i) == step;
                        div()
                            .id(("inspect-shadow", i))
                            .map(|d| {
                                ui::labelled(
                                    d,
                                    Role::RadioButton,
                                    t!("canvas-view-shadow-step", step = i),
                                )
                            })
                            .aria_toggled(ui::toggled(on))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(20.))
                            .cursor_pointer()
                            .child(div().size(px(if on { 12. } else { 4. })).rounded_full().bg(
                                if on {
                                    theme::content()
                                } else {
                                    theme::text_subtle()
                                },
                            ))
                            // action: none, changes this view's selected element.
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_styles(vec![("box-shadow", (*css).into())], cx);
                            }))
                    })),
            )
            .child(
                toggle(
                    "inspect-shadow-adjust",
                    "preference-horizontal",
                    t!("canvas-view-shadow-adjust"),
                    open,
                )
                // action: none, opens more fields of this view's inspector.
                .on_click(cx.listener(|this, _, _, cx| {
                    this.elements.fields.shadow_open = !this.elements.fields.shadow_open;
                    cx.notify();
                })),
            )
    }
}

/// Shows a shorthand one field per side, or back in a pair when its sides match.
fn split(this: &mut CanvasView, shorthand: &'static str, cx: &mut Context<CanvasView>) {
    let s = &mut this.elements.fields.split;
    if !s.remove(shorthand) {
        s.insert(shorthand);
    }
    cx.notify();
}

/// Listens to the whole window while a number is dragged: the pointer leaves its row.
fn scrub_listener(view: gpui::WeakEntity<CanvasView>) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            let moves = view.clone();
            window.on_mouse_event(move |e: &gpui::MouseMoveEvent, phase, window, cx| {
                if phase != gpui::DispatchPhase::Capture {
                    return;
                }
                // a release the window never heard (outside it) ends the drag too
                let held = e.pressed_button == Some(gpui::MouseButton::Left);
                let _ = moves.update(cx, |this, cx| {
                    if held {
                        this.scrub_to(e.position.x.as_f32(), cx)
                    } else {
                        this.scrub_release(window, cx)
                    }
                });
            });
            window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Capture {
                    let _ = view.update(cx, |this, cx| this.scrub_release(window, cx));
                }
            });
        },
    )
    .absolute()
    .size_0()
}

/// A section's heading.
fn heading(title: &str) -> gpui::Div {
    ui::overline(title).mt(ui::sp(6.))
}

/// The heading of a part that may be empty, with + to add it or − to take it away.
fn section(
    title: &'static str,
    on: bool,
    add: SharedString,
    remove: SharedString,
    click: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .mt(ui::sp(6.))
        .child(ui::overline(title).flex_1())
        .child(
            ui::icon_button(
                gpui::ElementId::Name(format!("inspect-section-{title}").into()),
                if on { "minus-sign" } else { "add01" },
                14.,
                if on { remove } else { add },
            )
            // action: none, adds or removes a style of this view's selected element.
            .on_click(click),
        )
}

/// A field's label, inside it.
fn label(text: impl Into<SharedString>) -> gpui::Div {
    ui::text(Type::Caption, theme::text_subtle(), text.into()).flex_none()
}

/// A square button as tall as the fields beside it, lit while what it shows is on.
fn toggle(
    id: impl Into<gpui::ElementId>,
    icon: &str,
    name: SharedString,
    on: bool,
) -> gpui::Stateful<gpui::Div> {
    let tip = ui::tip_text(name.clone());
    div()
        .id(id)
        .map(|d| ui::labelled(d, Role::Button, name))
        .aria_toggled(ui::toggled(on))
        .tooltip(tip)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(ui::INPUT_H))
        .rounded(ui::rad(ui::RADIUS))
        .border_1()
        .border_color(theme::border_strong())
        .cursor_pointer()
        .map(ui::focusable)
        .bg(if on {
            theme::fill_selected()
        } else {
            theme::background()
        })
        .hover(|s| s.bg(theme::fill_hover()))
        .child(ui::icon(icon, 14.).text_color(if on {
            theme::content()
        } else {
            theme::text_subtle()
        }))
}

/// A share of a row for a field, which fills it.
fn cell(field: impl IntoElement) -> gpui::Div {
    div().flex_1().min_w_0().child(field)
}

/// A small square of a color.
pub(super) fn swatch_of(c: [u8; 4]) -> gpui::Div {
    let color = gpui::Rgba {
        r: c[0] as f32 / 255.,
        g: c[1] as f32 / 255.,
        b: c[2] as f32 / 255.,
        a: c[3] as f32 / 255.,
    };
    div()
        .size(px(12.))
        .flex_none()
        .rounded(ui::rad(ui::RADIUS_SM))
        .border_1()
        .border_color(theme::border())
        .bg(color)
}

/// A segmented control for a property picked from a few values, filling its row.
fn choice(
    key: &'static str,
    options: Choice,
    computed: &HashMap<&str, String>,
    cx: &mut Context<CanvasView>,
) -> gpui::Div {
    let current = computed.get(key).map_or("", String::as_str);
    let current = options
        .iter()
        .map(|(v, _)| *v)
        .find(|v| *v == current || (key == "text-align" && current == "start" && *v == "left"))
        .unwrap_or("");
    // the track fills the row and its segments share it, so every row ends where the
    // fields do
    ui::segmented()
        .flex_1()
        .children(options.iter().cloned().enumerate().map(|(i, (v, label))| {
            ui::segment((key, i), None, label, v == current)
                .flex_1()
                .justify_center()
                // action: none, changes this view's selected element.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_styles(vec![(key, v.to_string())], cx);
                }))
        }))
}

/// Packed or spread: whether a flex box's items keep together or share out the room.
fn spread(c: &HashMap<&str, String>, cx: &mut Context<CanvasView>) -> gpui::Div {
    let spread = c.get("justify-content").map(|j| j == "space-between");
    let seg = |i: usize, label: SharedString, on: bool, v: &'static str| {
        ui::segment(("inspect-spread", i), None, label, on)
            .flex_1()
            .justify_center()
            // action: none, changes this view's selected element.
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_styles(vec![("justify-content", v.into())], cx);
            }))
    };
    ui::segmented()
        .w_full()
        .child(seg(
            0,
            t!("canvas-view-packed"),
            spread == Some(false),
            "flex-start",
        ))
        .child(seg(
            1,
            t!("canvas-view-spread"),
            spread == Some(true),
            "space-between",
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(pairs: &[(&'static str, &str)]) -> Values {
        Values {
            styles: pairs.iter().map(|(k, v)| (*k, v.to_string())).collect(),
            ..Values::default()
        }
    }

    #[test]
    fn fields_read_their_side_of_a_shorthand() {
        let computed = c(&[
            ("padding", "8px 16px"),
            ("margin", "0px"),
            ("color", "rgb(255, 0, 0)"),
            ("border-color", "rgb(0, 0, 0) rgb(1, 2, 3)"),
            ("font-size", "14px"),
            ("opacity", "0.5"),
        ]);
        let get = |k: &str| value(at(k), &computed);
        assert_eq!(get("padding-y"), "8");
        assert_eq!(get("padding-x"), "16");
        assert_eq!(get("padding-left"), "16");
        assert_eq!(get("color"), "#ff0000");
        assert_eq!(get("border-color"), "#000000");
        assert_eq!(get("font-size"), "14");
        assert_eq!(get("margin-top"), "0");
        assert_eq!(get("opacity"), "50%");
    }

    #[test]
    fn every_field_has_its_own_key() {
        let mut keys: Vec<&str> = PROPS.iter().map(|p| p.key).collect();
        let n = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), n);
    }

    #[test]
    fn a_pair_writes_the_shorthand_and_keeps_the_other_sides() {
        let computed = c(&[("padding", "8px 16px 4px 16px")]);
        let decls = edit(at("padding-y"), "12", &computed).unwrap();
        assert_eq!(decls[0], ("padding", "12px 16px".to_string()));
        // the longhands go, or one set before would still win
        assert!(
            decls[1..]
                .iter()
                .all(|(k, v)| k.starts_with("padding-") && v.is_empty())
        );
        let decls = edit(at("padding-left"), "0", &computed).unwrap();
        assert_eq!(decls[0], ("padding", "8px 16px 4px 0px".to_string()));
    }

    #[test]
    fn opacity_reads_and_writes_in_percent() {
        let computed = c(&[("opacity", "1")]);
        assert_eq!(
            edit(at("opacity"), "40%", &computed),
            Some(vec![("opacity", "0.4".to_string())])
        );
        assert_eq!(number(at("opacity"), "40%"), Some(0.4));
        assert_eq!(typed(at("opacity"), 0.4), "40%");
    }

    #[test]
    fn a_drag_moves_by_steps_inside_the_range() {
        let r = (0., 64., 1.);
        assert_eq!(scrubbed(r, 8., 0.), 8.);
        assert_eq!(scrubbed(r, 8., SCRUB_SPAN / 4.), 24.);
        assert_eq!(scrubbed(r, 8., -SCRUB_SPAN), 0.);
        assert_eq!(scrubbed(r, 8., SCRUB_SPAN * 2.), 64.);
        // a value typed past the range is not pulled back by a small drag
        assert_eq!(scrubbed(r, 200., 0.), 200.);
        assert_eq!(scrubbed((100., 900., 100.), 400., 40.), 500.);
    }

    #[test]
    fn sides_that_differ_need_a_field_each() {
        assert!(!uneven("padding", &c(&[("padding", "8px 16px")])));
        assert!(uneven("margin", &c(&[("margin", "120px 0px 0px")])));
        assert!(!uneven("border-radius", &c(&[("border-radius", "28px")])));
        assert!(uneven(
            "border-radius",
            &c(&[("border-radius", "28px 28px 0px 0px")])
        ));
    }

    #[test]
    fn a_shadow_takes_the_step_of_its_blur() {
        assert_eq!(shadow_step("none"), 0);
        assert_eq!(shadow_step("rgba(0, 0, 0, 0.25) 0px 4px 12px 0px"), 2);
        assert_eq!(shadow_step("rgba(0, 0, 0, 0.3) 0px 30px 60px 0px"), 4);
        assert_eq!(shadow_step("rgb(0, 0, 0) 0px 0px 0px 0px"), 1);
    }

    #[test]
    fn fill_and_stroke_show_once_there_is_one() {
        assert!(!has_fill(&c(&[("background-color", "rgba(0, 0, 0, 0)")])));
        assert!(has_fill(&c(&[("background-color", "rgb(42, 36, 32)")])));
        assert!(!has_border(&c(&[("border-width", "0px")])));
        assert!(has_border(&c(&[("border-width", "0px 1px")])));
    }

    #[test]
    fn a_pad_cell_names_where_items_sit() {
        assert_eq!(third("normal"), Some(0));
        assert_eq!(third("center"), Some(1));
        assert_eq!(third("flex-end"), Some(2));
        assert_eq!(third("space-between"), None);
    }

    const CARDS: &str = "<body style='margin:0'>\
        <p style='padding:8px 16px;color:red'>a</p>\
        <p style='padding:8px 24px 8px 12px;color:red;border:2px solid blue'>b</p>\
        <p style='padding:8px 16px;display:flex'>c</p></body>";

    fn open(html: &str) -> element::Session {
        element::Session::open("f".into(), html.into(), 200, 200, None, 1., 0.)
    }

    fn paths() -> Vec<Vec<u32>> {
        (0..3).map(|i| vec![1, i]).collect()
    }

    /// The page after `typed` in the field `key` of the three cards.
    fn typed_in(html: &str, key: &str, typed: &str) -> Option<String> {
        let s = open(html);
        let each = field_edits(s.page(), &paths(), key, typed, &[])?;
        let edits: Vec<_> = each
            .iter()
            .filter_map(|(p, d)| {
                element::style_edit(s.page(), s.page().node_at_path(p).unwrap(), d)
            })
            .collect();
        let p = element::patch(html, &edits)?;
        // one undo takes all of it back
        let back = crate::canvas::model::apply_edits(&p.html, &p.inverse).unwrap();
        assert_eq!(back, html);
        Some(p.html)
    }

    #[test]
    fn a_change_reaches_every_selected_element_and_leaves_the_rest_of_each() {
        let html = typed_in(CARDS, "padding-y", "20").unwrap();
        assert_eq!(html.matches("padding:20px 16px").count(), 2, "{html}");
        assert!(html.contains("padding:20px 24px 20px 12px"), "{html}");
        // the ones that have the value already stay as they were written
        let html = typed_in(CARDS, "color", "#ff0000").unwrap();
        assert_eq!(html.matches("color:red").count(), 2, "{html}");
        assert_eq!(html.matches("color:#ff0000").count(), 1, "{html}");
        // a border width draws a border where there was none
        let html = typed_in(CARDS, "border-width", "2").unwrap();
        assert_eq!(html.matches("border-style:solid").count(), 2, "{html}");
        assert!(typed_in(CARDS, "color", "red;}").is_none());
    }

    #[test]
    fn what_the_selected_elements_dont_share_is_mixed() {
        let s = open(CARDS);
        let page = s.page();
        let nodes: Vec<NodeRef> = paths()
            .iter()
            .map(|p| page.node_at_path(p).unwrap())
            .collect();
        let c = shared(page, &nodes);
        let get = |k: &str| value(at(k), &c);
        assert_eq!(
            (get("padding-y"), get("padding-x")),
            ("8".into(), "".into())
        );
        assert!(c.mixed.contains("padding-left") && !c.mixed.contains("padding-top"));
        // one of them has a side of its own: a field per side
        assert!(c.uneven.contains("padding"));
        assert!(c.mixed.contains("color") && c.mixed.contains("border-width"));
        // no segment is lit for a display that differs, and a shared one stays
        assert_eq!(c.get("display"), None);
        assert_eq!(c.get("overflow").map(String::as_str), Some("visible"));
        let one = shared(page, &nodes[..1]);
        assert!(one.mixed.is_empty() && !one.uneven.contains("padding"));
        assert_eq!(value(at("padding-x"), &one), "16");
    }

    #[test]
    fn the_pad_reads_a_grid_from_its_computed_styles() {
        use crate::canvas::element::Session;
        use std::sync::Arc;
        let at = |style: &str| {
            let html = format!("<body><div style='display:grid;{style}'><p>hi</p></div></body>");
            let s = Session::open("f".into(), Arc::from(html), 200, 100, None, 1., 0.);
            let p = s.page();
            let c = computed(p, p.children(p.body().unwrap())[0]);
            ["justify-items", "align-items"].map(|k| c.get(k).and_then(|v| third(v)))
        };
        assert_eq!(at(""), [Some(0), Some(0)]);
        assert_eq!(
            at("justify-items:end;align-items:center"),
            [Some(2), Some(1)]
        );
    }

    #[test]
    fn a_typed_value_edits_the_page_and_undo_restores_it() {
        use crate::canvas::element::patch;
        use crate::canvas::model::apply_edits;
        use std::sync::Arc;
        let html = "<body style='margin:0'><p id=a style='opacity:1;color:red'>hi</p></body>";
        let mut s = open(html);
        let p = s.page();
        let n = p.children(p.body().unwrap())[0];
        let shown = |p: &Page, n, key: &str| value(at(key), &computed(p, n));
        assert_eq!(shown(p, n, "opacity"), "100%");
        let decls = edit(at("opacity"), "50%", &computed(p, n)).unwrap();
        let edits = element::style_edit(p, n, &decls).unwrap();
        let patch = patch(s.html(), &[edits]).unwrap();
        // the other declarations stay
        assert!(patch.html.contains("opacity:0.5") && patch.html.contains("color:red"));
        s.apply(Arc::from(patch.html.as_str()), 200, 200, None, 0.);
        assert_eq!(shown(s.page(), n, "opacity"), "50%");
        // the inverse patch is the undo
        let back = apply_edits(&patch.html, &patch.inverse).unwrap();
        assert_eq!(back, html);
        s.apply(Arc::from(back.as_str()), 200, 200, None, 0.);
        assert_eq!(shown(s.page(), n, "opacity"), "100%");
    }
}
