//! What a frame asks for and does not get, said by the commands that draw or write one.
//! CSS that lienzo does not take, or a font nobody brings, fails nothing: an agent that
//! wrote it can't tell.

use std::panic::{AssertUnwindSafe, catch_unwind};

use lienzo::embed::{Page, Unsupported};
use serde_json::{Value, json};

use super::{Fail, Res};
use crate::canvas::{client, query, raster};

/// The most lines a warning has; the rest are counted.
const MAX_LINES: usize = 12;

/// One thing a frame asks for that lienzo does not draw as a browser does.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Undrawn {
    /// The first element it applies to, as `find` names one; None for a rule of the
    /// frame's stylesheet.
    element: Option<(String, String)>,
    what: Unsupported,
}

/// What lienzo does not draw in `page`, a `w`×`h` frame.
pub(super) fn of(page: &Page, w: f64, h: f64) -> Vec<Undrawn> {
    page.unsupported(w.ceil() as u32, h.ceil() as u32)
        .into_iter()
        .map(|what| Undrawn {
            element: what
                .node
                .map(|n| (query::fmt_path(&page.path(n)), query::label(page, n))),
            what,
        })
        .collect()
}

/// `of` for a frame's HTML. A page lienzo chokes on has nothing to say here: drawing it
/// is what fails.
fn of_html(html: &str, w: f64, h: f64) -> Vec<Undrawn> {
    let base = format!("{}/", client::base_url());
    catch_unwind(AssertUnwindSafe(|| {
        of(&Page::new(html, &raster::options(Some(&base), 1.)), w, h)
    }))
    .unwrap_or_default()
}

impl Undrawn {
    /// `1.0.3 div.card, 4 elements: translate: 4px (not supported)`.
    fn line(&self) -> String {
        let place = match &self.element {
            Some((path, label)) if self.what.count > 1 => {
                format!("{path} {label}, {} elements: ", self.what.count)
            }
            Some((path, label)) => format!("{path} {label}: "),
            None => String::new(),
        };
        let css = super::write::snippet(&self.what.css);
        format!("{place}{css} ({})", self.what.problem)
    }

    pub(super) fn json(&self) -> Value {
        json!({
            "path": self.element.as_ref().map(|e| &e.0),
            "element": self.element.as_ref().map(|e| &e.1),
            "count": self.what.count,
            "css": self.what.css,
            "problem": self.what.problem,
        })
    }
}

/// The warning for `found`, a line per thing; None when lienzo draws it all.
fn message(found: &[Undrawn]) -> Option<String> {
    if found.is_empty() {
        return None;
    }
    let mut out = "not drawn as asked:".to_string();
    for u in found.iter().take(MAX_LINES) {
        out.push_str("\n  ");
        out.push_str(&u.line());
    }
    if let Some(more) = found.len().checked_sub(MAX_LINES).filter(|n| *n > 0) {
        out.push_str(&format!("\n  and {more} more"));
    }
    Some(out)
}

pub(super) fn warn(found: &[Undrawn]) {
    if let Some(m) = message(found) {
        eprintln!("warning: {m}");
    }
}

/// Warns about what lienzo does not draw in a frame about to be sent; with `strict` that
/// stops the command before it changes anything.
pub(super) fn check(html: &str, w: f64, h: f64, strict: bool) -> Res {
    said(&of_html(html, w, h), strict)
}

/// `check` for an edit of a frame: only what `after` has and `before` did not.
pub(super) fn check_edit(before: &str, after: &str, w: f64, h: f64, strict: bool) -> Res {
    let old = of_html(before, w, h);
    let new = of_html(after, w, h);
    said(&added(&old, new), strict)
}

/// The things in `new` that `old` does not have, or has on fewer elements.
pub(super) fn added(old: &[Undrawn], new: Vec<Undrawn>) -> Vec<Undrawn> {
    let had = |u: &Undrawn| {
        old.iter()
            .any(|o| o.what.css == u.what.css && o.what.count >= u.what.count)
    };
    new.into_iter().filter(|u| !had(u)).collect()
}

fn said(found: &[Undrawn], strict: bool) -> Res {
    match message(found) {
        Some(m) if strict => Err(Fail::Msg(format!("nothing changed, --strict: {m}"))),
        Some(m) => {
            eprintln!("warning: {m}");
            Ok(())
        }
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(found: &[Undrawn]) -> Vec<String> {
        found.iter().map(Undrawn::line).collect()
    }

    #[test]
    fn names_the_element_and_counts_the_rest() {
        let html = "<style>.card{translate:4px} .a{&:first-child{top:0}}</style>\
                    <div class='card big'>a</div><div class=card>b</div>\
                    <p id=x style='border-image:linear-gradient(red,blue) 1'>c</p>";
        assert_eq!(
            lines(&of_html(html, 400., 300.)),
            [
                ".a { &:first-child } (nested rules are not read)",
                "1.0 div.card.big, 2 elements: translate: 4px (not supported)",
                "1.2 p#x: border-image: linear-gradient(red,blue) 1 (not supported)",
            ]
        );
        assert!(of_html("<p style='color:red'>x</p>", 400., 300.).is_empty());
        assert_eq!(message(&[]), None);
    }

    #[test]
    fn an_edit_warns_only_about_what_it_brings() {
        let before = "<p style='zoom:2'>x</p>";
        let after = "<p style='zoom:2'>x</p><p style='rotate:3deg'>y</p>";
        let old = of_html(before, 100., 100.);
        let new = added(&old, of_html(after, 100., 100.));
        assert_eq!(lines(&new), ["1.1 p: rotate: 3deg (not supported)"]);
        check_edit(before, before, 100., 100., true).unwrap();
        let Err(Fail::Msg(m)) = check_edit(before, after, 100., 100., true) else {
            panic!("--strict let it through");
        };
        assert!(m.starts_with("nothing changed, --strict: "), "{m}");
        assert!(m.contains("rotate: 3deg"), "{m}");
    }

    #[test]
    fn a_long_list_is_cut_and_counted() {
        let html: String = (0..MAX_LINES + 3)
            .map(|i| format!("<p style='zoom:{}'>x</p>", i + 2))
            .collect();
        let m = message(&of_html(&html, 100., 100.)).unwrap();
        assert_eq!(m.lines().count(), 1 + MAX_LINES + 1);
        assert!(m.ends_with("and 3 more"), "{m}");
    }
}
