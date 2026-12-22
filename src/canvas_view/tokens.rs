//! Colors by name. The design tokens an element's text color, fill and stroke can take:
//! the custom properties its page declares, and those of the canvas (`set_tokens`) the
//! page lacks. A color field shows the token its color comes from, lists the others and
//! writes `var(--name)`; any field takes a token's name typed in it.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Role,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use lienzo::embed::{NodeRef, Page, color};
use serde_json::Value;

use super::CanvasView;
use super::inspect::swatch_of;
use crate::canvas::{client, props};
use crate::t;
use crate::theme;
use crate::ui::{self, Type};

/// How many rows the list shows before it scrolls; the half says there is more.
const ROWS: f32 = 6.5;

/// A color with a name.
#[derive(Clone, Debug, PartialEq)]
struct Token {
    name: String,
    /// The value that uses it in a declaration.
    css: String,
    color: [u8; 4],
}

/// The color fields and the properties that set each: the last one declared wins.
const FIELDS: [(&str, &[&str]); 3] = [
    ("color", &["color"]),
    ("background-color", &["background-color", "background"]),
    (
        "border-color",
        &["border-color", "border-top-color", "border-top", "border"],
    ),
];

/// The CSS of a token the page doesn't declare: its value goes along.
fn with_value(t: &client::Token) -> String {
    format!("var({}, {})", t.name, t.value)
}

/// The color tokens among `page`, the custom properties an element sees, and `canvas`.
fn colors(page: &[(String, String)], canvas: &[client::Token]) -> Vec<Token> {
    let declared: HashSet<&str> = page.iter().map(|(name, _)| name.as_str()).collect();
    let own = page
        .iter()
        .map(|(name, value)| (name, value, format!("var({name})")));
    let rest = canvas
        .iter()
        .filter(|t| t.name.starts_with("--") && !declared.contains(t.name.as_str()))
        .map(|t| (&t.name, &t.value, with_value(t)));
    own.chain(rest)
        // Tailwind's working variables are nobody's palette
        .filter(|(name, ..)| !name.starts_with("--tw-"))
        .filter_map(|(name, value, css)| {
            Some(Token {
                name: name.clone(),
                css,
                color: color(value)?,
            })
        })
        .collect()
}

/// The custom properties a value names, each with its fallback, empty for none.
fn vars_in(css: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    for (i, open) in css.match_indices("var(") {
        let rest = &css[i + open.len()..];
        let mut depth = 1;
        let end = rest.find(|c| {
            depth += match c {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            depth == 0
        });
        let inner = &rest[..end.unwrap_or(rest.len())];
        let (name, fallback) = inner.split_once(',').unwrap_or((inner, ""));
        out.push((name.trim(), fallback.trim()));
    }
    out
}

/// The token each color of `n` comes from, by its field: the one named where the color is
/// declared, if its value is the color the element has.
pub(super) fn used(
    page: &Page,
    n: NodeRef,
    computed: &HashMap<&'static str, String>,
) -> HashMap<&'static str, String> {
    let vars: OnceCell<HashMap<String, String>> = OnceCell::new();
    let own = page.declarations(n);
    let last = |decls: &[(String, String)], props: &[&str]| {
        let set = decls.iter().rev().find(|(k, _)| props.contains(&&**k));
        set.map(|(_, v)| v.clone())
    };
    let mut out = HashMap::new();
    for (key, props) in FIELDS {
        let mut css = last(&own, props);
        // text takes its color from the nearest element that sets one
        let mut up = (key == "color").then(|| page.parent(n)).flatten();
        while let (None, Some(p)) = (&css, up) {
            css = last(&page.declarations(p), props);
            up = page.parent(p);
        }
        let shown = computed.get(key).map(|v| props::sides(v)[0].clone());
        let (Some(css), Some(now)) = (css, shown.and_then(|v| props::parse_color(&v))) else {
            continue;
        };
        let name = vars_in(&css).into_iter().find(|(name, fallback)| {
            let vars = vars.get_or_init(|| page.variables(n).into_iter().collect());
            color(vars.get(*name).map_or(*fallback, String::as_str)) == Some(now)
        });
        if let Some((name, _)) = name {
            out.insert(key, name.to_string());
        }
    }
    out
}

/// What is typed in a field, when it searches the tokens: not its value, nor a color.
fn query<'a>(typed: &'a str, value: &str) -> Option<&'a str> {
    let q = typed.trim();
    (!q.is_empty() && q != value && color(q).is_none()).then_some(q)
}

/// The tokens whose names have `query` in them, its dashes aside: `--sand` finds
/// `--color-sand`. All of them without one.
fn search(mut tokens: Vec<Token>, query: Option<&str>) -> Vec<Token> {
    if let Some(q) = query {
        let q = q.trim_start_matches('-').to_lowercase();
        tokens.retain(|t| t.name.to_lowercase().contains(&q));
    }
    tokens
}

/// Applies the `set_tokens` among `ops`, as the server sends them, to `tokens`.
pub(super) fn land(tokens: &mut Vec<client::Token>, ops: &Value) {
    let ops = ops.as_array().into_iter().flatten().map(|o| &o["op"]);
    for op in ops.filter(|op| op["op"] == "set_tokens") {
        let new: Vec<client::Token> =
            serde_json::from_value(op["tokens"].clone()).unwrap_or_default();
        let removed: Vec<String> = serde_json::from_value(op["remove"].clone()).unwrap_or_default();
        let replace = op["replace"] == true;
        tokens.retain(|t| {
            !removed.contains(&t.name) && (!replace || new.iter().any(|n| n.name == t.name))
        });
        for t in new {
            match tokens.iter_mut().find(|old| old.name == t.name) {
                Some(old) => *old = t,
                None => tokens.push(t),
            }
        }
    }
}

impl CanvasView {
    /// The color tokens the selected element can take.
    fn color_tokens(&self) -> Vec<Token> {
        let Some((page, n)) = self.inspected() else {
            return Vec::new();
        };
        let canvas = self.remote.as_ref().map_or(&[][..], |r| &r.tokens);
        colors(&page.variables(n), canvas)
    }

    /// The value that uses token `name`, whatever it holds; None when there isn't one.
    pub(super) fn token_css(&self, name: &str) -> Option<String> {
        let (page, n) = self.inspected()?;
        if page.variables(n).iter().any(|(k, _)| k == name) {
            return Some(format!("var({name})"));
        }
        let canvas = &self.remote.as_ref()?.tokens;
        canvas.iter().find(|t| t.name == name).map(with_value)
    }

    /// The token Enter picks in a color field with its list open: the first one found.
    pub(super) fn token_found(&self, typed: &str, value: &str) -> Option<String> {
        let q = query(typed, value)?;
        let first = search(self.color_tokens(), Some(q)).into_iter().next()?;
        Some(first.name)
    }

    /// The button in a color field that opens its list of tokens, when there are any.
    pub(super) fn tokens_button(
        &self,
        key: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if self.color_tokens().is_empty() {
            return None;
        }
        let open = self.elements.fields.tokens == Some(key);
        Some(
            div()
                .id(("inspect-tokens", key.len()))
                .map(|d| ui::labelled(d, Role::Button, t!("canvas-view-tokens")))
                .aria_expanded(open)
                .tooltip(ui::tip_text(t!("canvas-view-tokens")))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(ui::ICON_BUTTON))
                // as far from the field's side as from its top
                .mr(ui::sp(-7.))
                .rounded(ui::nested(ui::RADIUS, 4.))
                .cursor_pointer()
                .map(ui::focusable)
                .when(open, |d| d.bg(theme::fill_selected()))
                .hover(|s| s.bg(theme::fill_hover()))
                .child(ui::icon("paint-board", 14.).text_color(theme::text_subtle()))
                // action: none, opens more fields of this view's inspector.
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.elements.fields.tokens = (!open).then_some(key);
                    cx.notify();
                })),
        )
    }

    /// The tokens under a color field while they are open. What is typed in the field
    /// searches them.
    pub(super) fn token_list(
        &self,
        key: &'static str,
        value: &str,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let fields = &self.elements.fields;
        if fields.tokens != Some(key) {
            return None;
        }
        let typed = fields.input(key)?.read(cx).text().to_string();
        let tokens = search(self.color_tokens(), query(&typed, value));
        let mut list = div()
            .id("inspect-token-list")
            .flex()
            .flex_col()
            .p(ui::sp(4.))
            .max_h(px(ui::MENU_ROW_H * ROWS) + ui::sp(4.))
            .overflow_y_scroll()
            .rounded(ui::rad(ui::RADIUS))
            .border_1()
            .border_color(theme::border_subtle());
        if tokens.is_empty() {
            list = list.child(div().px(ui::sp(6.)).py(ui::sp(4.)).child(ui::text(
                Type::Caption,
                theme::text_subtle(),
                t!("canvas-view-tokens-none"),
            )));
        }
        for (i, t) in tokens.into_iter().enumerate() {
            let on = t.name == value;
            let hex = props::hex(t.color);
            let name = t.name.clone();
            list = list.child(
                div()
                    .id(("inspect-token", i))
                    .map(|d| ui::labelled(d, Role::ListItem, format!("{name}, {hex}")))
                    .aria_selected(on)
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(ui::sp(8.))
                    .h(px(ui::MENU_ROW_H))
                    .px(ui::sp(6.))
                    .rounded(ui::nested(ui::RADIUS, 5.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(theme::fill_selected()))
                    .when(!on, |d| d.hover(|s| s.bg(theme::fill_hover())))
                    .child(swatch_of(t.color))
                    .child(
                        ui::text(Type::Label, theme::text(), name.clone())
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(ui::text(Type::Caption, theme::text_faint(), hex).flex_none())
                    // action: none, changes this view's selected element.
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick_token(key, &name, cx);
                        this.focus(window, cx);
                    })),
            );
        }
        Some(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn token(name: &str, value: &str) -> client::Token {
        serde_json::from_value(json!({"name": name, "type": "color", "value": value})).unwrap()
    }

    fn page(html: &str) -> Page {
        let mut p = Page::new(html, &lienzo::embed::Options::default());
        p.record(200, 200, 0., 1.);
        p
    }

    fn find(p: &Page, id: &str) -> NodeRef {
        (0..p.node_count() as u32)
            .map(NodeRef)
            .find(|n| p.attr(*n, "id") == Some(id))
            .unwrap()
    }

    #[test]
    fn the_pages_colors_come_first_and_the_canvass_carry_their_value() {
        let vars = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        };
        let page = vars(&[
            ("--accent", "#d97706"),
            ("--gap", "12px"),
            ("--tw-ring-color", "#fff"),
        ]);
        let canvas = [
            token("--accent", "#000"),
            token("--line", "rgb(1, 2, 3)"),
            token("--size", "12px"),
        ];
        let got = colors(&page, &canvas);
        let css: Vec<&str> = got.iter().map(|t| t.css.as_str()).collect();
        assert_eq!(css, ["var(--accent)", "var(--line, rgb(1, 2, 3))"]);
        assert_eq!(got[0].color, [0xd9, 0x77, 0x06, 255]);
    }

    #[test]
    fn a_value_names_its_variables_and_their_fallbacks() {
        assert_eq!(vars_in("1px solid var(--line)"), [("--line", "")]);
        assert_eq!(
            vars_in("var( --a , rgb(1, 2, 3)) var(--b)"),
            [("--a", "rgb(1, 2, 3)"), ("--b", "")]
        );
        assert_eq!(vars_in("red"), []);
    }

    #[test]
    fn a_color_names_the_token_it_comes_from() {
        let p = page(
            "<style>:root{--ink:#111;--line:#ccc;--accent:#d97706}\
             body{color:var(--ink)}.b{border:1px solid var(--line);background:var(--gone, #0f0)}\
             a{color:var(--accent)}.plain{color:#111}</style>\
             <div id=box class=b><b id=in>x</b><a id=link>y</a></div>\
             <p id=own class=plain style='background:var(--accent)'>z</p>",
        );
        let used = |id: &str| {
            let n = find(&p, id);
            used(&p, n, &p.computed(n).into_iter().collect())
        };
        let name = |id: &str, key: &str| used(id).get(key).cloned();
        assert_eq!(name("box", "border-color").as_deref(), Some("--line"));
        // the fallback's color is still the token's to name
        assert_eq!(name("box", "background-color").as_deref(), Some("--gone"));
        // text inherits its color, and the token with it
        assert_eq!(name("in", "color").as_deref(), Some("--ink"));
        assert_eq!(name("link", "color").as_deref(), Some("--accent"));
        // the same color written out is not the token
        assert_eq!(name("own", "color"), None);
        assert_eq!(name("own", "background-color").as_deref(), Some("--accent"));
        assert_eq!(name("own", "border-color"), None);
    }

    #[test]
    fn typing_in_the_field_searches_the_list() {
        let all = || {
            colors(
                &[
                    ("--color-accent".to_string(), "#fa0".to_string()),
                    ("--color-line".to_string(), "#ccc".to_string()),
                ],
                &[],
            )
        };
        let found = |typed: &str| search(all(), query(typed, "--color-line")).len();
        assert_eq!((found("ACC"), found("--acc"), found("--")), (1, 1, 2));
        assert_eq!(found("--color"), 2);
        assert_eq!(found("nothing"), 0);
        // the field's own value and a color don't search
        assert_eq!((found("--color-line"), found("#fff"), found("")), (2, 2, 2));
        assert_eq!(query("", "x"), None);
    }

    #[test]
    fn the_canvass_tokens_follow_its_ops() {
        let mut tokens = vec![token("--a", "#111"), token("--b", "#222")];
        let ops = |op: Value| json!([{"seq": 1, "op": op}]);
        land(
            &mut tokens,
            &ops(json!({"op": "set_tokens", "remove": ["--b"], "tokens":
                [{"name": "--a", "type": "color", "value": "#fff"},
                 {"name": "--c", "type": "color", "value": "#333"}]})),
        );
        let now = |t: &[client::Token]| -> Vec<String> {
            t.iter()
                .map(|t| format!("{}={}", t.name, t.value))
                .collect()
        };
        assert_eq!(now(&tokens), ["--a=#fff", "--c=#333"]);
        land(
            &mut tokens,
            &ops(json!({"op": "set_tokens", "replace": true, "tokens":
                [{"name": "--c", "type": "color", "value": "#444"}]})),
        );
        assert_eq!(now(&tokens), ["--c=#444"]);
        land(
            &mut tokens,
            &ops(json!({"op": "move", "frame": "f", "x": 1, "y": 1})),
        );
        assert_eq!(tokens.len(), 1);
    }
}
