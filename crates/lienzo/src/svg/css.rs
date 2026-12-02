//! The slice of the CSS cascade SVG content needs: style sheets with `@scope`, custom
//! properties with `var()` fallbacks, `calc()` over numbers and percentages, and colors
//! including `color-mix(in srgb, …)` kept in float as Blink keeps them.

use std::collections::HashMap;

use scraper::{ElementRef, Selector};

use crate::value::split_top;

struct Rule {
    selector: Selector,
    /// `@scope (…)`: the element or an ancestor must match
    scope: Option<Selector>,
    specificity: u32,
    order: usize,
    decls: Vec<(String, String, bool)>,
}

/// Author style rules, from `<style>` elements.
#[derive(Default)]
pub struct Sheet {
    rules: Vec<Rule>,
    /// `@keyframes name`: (offset, declarations) per keyframe selector, in source order
    pub keyframes: HashMap<String, Vec<(f32, Vec<(String, String)>)>>,
}

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        match rest[i + 2..].find("*/") {
            Some(j) => rest = &rest[i + 2 + j + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// The block from `open` (a '{') to its matching '}'.
fn block(s: &str, open: usize) -> Option<usize> {
    let mut depth = 0;
    for (i, b) in s.bytes().enumerate().skip(open) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// States a static rendering never has.
fn dynamic(sel: &str) -> bool {
    [":hover", ":focus", ":active", ":visited", "::"]
        .iter()
        .any(|s| sel.contains(s))
}

impl Sheet {
    pub fn parse(sources: &[String]) -> Sheet {
        let mut sheet = Sheet::default();
        let mut order = 0;
        for s in sources {
            sheet.parse_block(&strip_comments(s), None, &mut order);
        }
        sheet
    }

    fn parse_block(&mut self, css: &str, scope: Option<&str>, order: &mut usize) {
        let mut rest = css;
        while let Some(open) = rest.find('{') {
            let Some(close) = block(rest, open) else {
                return;
            };
            let prelude = rest[..open]
                .rsplit(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_string();
            let body = &rest[open + 1..close];
            if let Some(p) = prelude.strip_prefix("@scope") {
                // `@scope (root)`; a `to (limit)` is not modelled
                let p = p.trim();
                let root = p
                    .strip_prefix('(')
                    .and_then(|r| r.find(')').map(|e| r[..e].trim().to_string()));
                self.parse_block(body, root.as_deref().or(scope), order);
            } else if let Some(name) = prelude.strip_prefix("@keyframes") {
                let mut frames = Vec::new();
                let mut kb = body;
                while let Some(o) = kb.find('{') {
                    let Some(c) = block(kb, o) else { break };
                    let decls: Vec<(String, String)> = crate::style::parse_decls(&kb[o + 1..c])
                        .into_iter()
                        .map(|d| (d.0, d.1))
                        .collect();
                    for sel in kb[..o].split(',') {
                        let off = match sel.trim() {
                            "from" => Some(0.),
                            "to" => Some(1.),
                            v => v
                                .strip_suffix('%')
                                .and_then(|n| n.trim().parse::<f32>().ok())
                                .map(|n| n / 100.),
                        };
                        if let Some(off) = off {
                            frames.push((off, decls.clone()));
                        }
                    }
                    kb = &kb[c + 1..];
                }
                // a later @keyframes of the same name replaces the earlier one
                self.keyframes.insert(name.trim().to_string(), frames);
            } else if prelude.starts_with("@media")
                || prelude.starts_with("@supports")
                || prelude.starts_with("@layer")
            {
                self.parse_block(body, scope, order);
            } else if !prelude.starts_with('@') {
                let decls = crate::style::parse_decls(body);
                for sel in split_top(&prelude, ',') {
                    let sel = sel.trim();
                    if sel.is_empty() || dynamic(sel) {
                        continue;
                    }
                    let (text, scope_sel) = match scope {
                        Some(root) if sel.contains(":scope") => {
                            (sel.replace(":scope", &format!(":is({root})")), None)
                        }
                        Some(root) => (sel.to_string(), Selector::parse(root).ok()),
                        None => (sel.to_string(), None),
                    };
                    let Ok(selector) = Selector::parse(&text) else {
                        continue;
                    };
                    self.rules.push(Rule {
                        selector,
                        scope: scope_sel,
                        specificity: crate::style::specificity(sel),
                        order: *order,
                        decls: decls.clone(),
                    });
                    *order += 1;
                }
            }
            rest = &rest[close + 1..];
        }
    }

    /// Declarations that apply to `el` as (important, specificity, order, name, value).
    pub fn matching(&self, el: &ElementRef) -> Vec<(u32, u32, usize, String, String)> {
        let mut out = Vec::new();
        for r in &self.rules {
            if !r.selector.matches(el) {
                continue;
            }
            if let Some(scope) = &r.scope {
                let mut in_scope = scope.matches(el);
                let mut a = el.parent().and_then(ElementRef::wrap);
                while !in_scope && let Some(p) = a {
                    in_scope = scope.matches(&p);
                    a = p.parent().and_then(ElementRef::wrap);
                }
                if !in_scope {
                    continue;
                }
            }
            for (k, v, imp) in &r.decls {
                out.push((*imp as u32, r.specificity, r.order, k.clone(), v.clone()));
            }
        }
        out
    }
}

/// `var(--x, fallback)` substituted until none is left (None: an undefined variable
/// without fallback, which makes the declaration invalid at computed-value time).
pub fn substitute(v: &str, vars: &HashMap<String, String>) -> Option<String> {
    let mut s = v.to_string();
    for _ in 0..64 {
        let Some(i) = s.find("var(") else {
            return Some(s);
        };
        let after = &s[i + 4..];
        let mut d = 1;
        let mut end = None;
        for (j, ch) in after.char_indices() {
            match ch {
                '(' => d += 1,
                ')' => {
                    d -= 1;
                    if d == 0 {
                        end = Some(j);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = end?;
        let inner = &after[..end];
        let parts = split_top(inner, ',');
        let name = parts[0].trim();
        let value = match vars.get(name) {
            Some(v) => v.clone(),
            None if parts.len() > 1 => parts[1..].join(",").trim().to_string(),
            None => return None,
        };
        s = format!("{}{}{}", &s[..i], value, &after[end + 1..]);
    }
    None
}

/// A calc() operand: a number, a percentage or a length in px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Num {
    Number(f64),
    Pct(f64),
    Px(f64),
}

impl Num {
    fn value(self) -> f64 {
        match self {
            Num::Number(v) | Num::Pct(v) | Num::Px(v) => v,
        }
    }
    fn with(self, v: f64) -> Num {
        match self {
            Num::Number(_) => Num::Number(v),
            Num::Pct(_) => Num::Pct(v),
            Num::Px(_) => Num::Px(v),
        }
    }
}

/// A dimension token: `12`, `12.5px`, `40%`, `2em` (16px), `-.5`.
pub fn dimension(s: &str) -> Option<Num> {
    let s = s.trim();
    let split = s
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
        .unwrap_or(s.len());
    // an exponent needs digits after it; "1em" is one em, not 1e…
    let (mut num, mut unit) = (&s[..split], &s[split..]);
    if (num.ends_with('e') || num.ends_with('E')) && !unit.is_empty() {
        num = &s[..split - 1];
        unit = &s[split - 1..];
    }
    let v: f64 = num.parse().ok()?;
    Some(match unit.to_ascii_lowercase().as_str() {
        "" => Num::Number(v),
        "%" => Num::Pct(v),
        "px" => Num::Px(v),
        "em" | "rem" => Num::Px(v * 16.),
        "pt" => Num::Px(v * 4. / 3.),
        "in" => Num::Px(v * 96.),
        "cm" => Num::Px(v * 96. / 2.54),
        "mm" => Num::Px(v * 96. / 25.4),
        _ => return None,
    })
}

/// A numeric value: a dimension or a `calc()` of them (+ − × ÷ with parentheses).
pub fn numeric(s: &str) -> Option<Num> {
    let s = s.trim();
    if let Some(inner) = s.strip_prefix("calc(").and_then(|r| r.strip_suffix(')')) {
        let toks = calc_tokens(inner)?;
        let mut i = 0;
        let v = calc_sum(&toks, &mut i)?;
        return (i == toks.len()).then_some(v);
    }
    dimension(s)
}

#[derive(Clone, Debug)]
enum Tok {
    N(Num),
    Op(char),
    Open,
    Close,
}

fn calc_tokens(s: &str) -> Option<Vec<Tok>> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i] as char;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '(' => {
                out.push(Tok::Open);
                i += 1;
            }
            ')' => {
                out.push(Tok::Close);
                i += 1;
            }
            '*' | '/' => {
                out.push(Tok::Op(c));
                i += 1;
            }
            // + and − are operators only between operands (CSS requires spaces there)
            '+' | '-' if matches!(out.last(), Some(Tok::N(_)) | Some(Tok::Close)) => {
                out.push(Tok::Op(c));
                i += 1;
            }
            _ => {
                if s[i..].starts_with("calc(") {
                    out.push(Tok::Open);
                    i += 5;
                    continue;
                }
                let start = i;
                i += 1;
                while i < b.len()
                    && !b[i].is_ascii_whitespace()
                    && !matches!(b[i], b'(' | b')' | b'*' | b'/')
                {
                    i += 1;
                }
                out.push(Tok::N(dimension(&s[start..i])?));
            }
        }
    }
    Some(out)
}

fn calc_sum(t: &[Tok], i: &mut usize) -> Option<Num> {
    let mut acc = calc_product(t, i)?;
    while let Some(Tok::Op(op @ ('+' | '-'))) = t.get(*i) {
        *i += 1;
        let r = calc_product(t, i)?;
        // mixed units (a percentage of a length) stay with the left operand's kind
        let v = if *op == '+' {
            acc.value() + r.value()
        } else {
            acc.value() - r.value()
        };
        acc = if matches!(acc, Num::Number(_)) {
            r.with(v)
        } else {
            acc.with(v)
        };
    }
    Some(acc)
}

fn calc_product(t: &[Tok], i: &mut usize) -> Option<Num> {
    let mut acc = calc_atom(t, i)?;
    while let Some(Tok::Op(op @ ('*' | '/'))) = t.get(*i) {
        *i += 1;
        let r = calc_atom(t, i)?;
        acc = if *op == '*' {
            let v = acc.value() * r.value();
            if matches!(acc, Num::Number(_)) {
                r.with(v)
            } else {
                acc.with(v)
            }
        } else {
            acc.with(acc.value() / r.value())
        };
    }
    Some(acc)
}

fn calc_atom(t: &[Tok], i: &mut usize) -> Option<Num> {
    match t.get(*i)? {
        Tok::N(n) => {
            *i += 1;
            Some(*n)
        }
        Tok::Open => {
            *i += 1;
            let v = calc_sum(t, i)?;
            matches!(t.get(*i), Some(Tok::Close)).then(|| *i += 1)?;
            Some(v)
        }
        _ => None,
    }
}

/// A color as Blink holds it after parsing: float sRGB channels in [0, 1] and alpha.
pub type Rgba = [f32; 4];

const NAMED: &[(&str, u32)] = &[
    ("black", 0x000000),
    ("white", 0xffffff),
    ("red", 0xff0000),
    ("green", 0x008000),
    ("blue", 0x0000ff),
    ("yellow", 0xffff00),
    ("orange", 0xffa500),
    ("gray", 0x808080),
    ("grey", 0x808080),
    ("silver", 0xc0c0c0),
    ("maroon", 0x800000),
    ("purple", 0x800080),
    ("fuchsia", 0xff00ff),
    ("magenta", 0xff00ff),
    ("lime", 0x00ff00),
    ("olive", 0x808000),
    ("navy", 0x000080),
    ("teal", 0x008080),
    ("aqua", 0x00ffff),
    ("cyan", 0x00ffff),
    ("darkgray", 0xa9a9a9),
    ("darkgrey", 0xa9a9a9),
    ("lightgray", 0xd3d3d3),
    ("lightgrey", 0xd3d3d3),
    ("dimgray", 0x696969),
    ("gold", 0xffd700),
    ("pink", 0xffc0cb),
    ("brown", 0xa52a2a),
    ("crimson", 0xdc143c),
    ("tomato", 0xff6347),
    ("coral", 0xff7f50),
    ("salmon", 0xfa8072),
    ("khaki", 0xf0e68c),
    ("violet", 0xee82ee),
    ("indigo", 0x4b0082),
    ("tan", 0xd2b48c),
    ("beige", 0xf5f5dc),
    ("ivory", 0xfffff0),
    ("whitesmoke", 0xf5f5f5),
    ("gainsboro", 0xdcdcdc),
    ("darkgreen", 0x006400),
    ("darkblue", 0x00008b),
    ("darkred", 0x8b0000),
    ("skyblue", 0x87ceeb),
    ("steelblue", 0x4682b4),
    ("royalblue", 0x4169e1),
    ("slategray", 0x708090),
    ("orangered", 0xff4500),
    ("forestgreen", 0x228b22),
    ("seagreen", 0x2e8b57),
    ("turquoise", 0x40e0d0),
    ("chocolate", 0xd2691e),
    ("firebrick", 0xb22222),
    ("lightblue", 0xadd8e6),
    ("hotpink", 0xff69b4),
];

fn legacy(r: f32, g: f32, b: f32, a: f32) -> Rgba {
    // SRGBLegacyToSRGB: the 0–255 channels over 255
    [r / 255., g / 255., b / 255., a]
}

/// A color value; `current` stands for `currentcolor`.
pub fn color(s: &str, current: Rgba) -> Option<Rgba> {
    let s = s.trim();
    let l = s.to_ascii_lowercase();
    if l == "currentcolor" {
        return Some(current);
    }
    if l == "transparent" {
        return Some([0., 0., 0., 0.]);
    }
    if let Some(hex) = l.strip_prefix('#') {
        let h = |i: usize, n: usize| {
            u8::from_str_radix(hex.get(i..i + n)?, 16)
                .ok()
                .map(|v| v as f32)
        };
        return match hex.len() {
            3 => Some(legacy(h(0, 1)? * 17., h(1, 1)? * 17., h(2, 1)? * 17., 1.)),
            4 => Some(legacy(
                h(0, 1)? * 17.,
                h(1, 1)? * 17.,
                h(2, 1)? * 17.,
                h(3, 1)? * 17. / 255.,
            )),
            6 => Some(legacy(h(0, 2)?, h(2, 2)?, h(4, 2)?, 1.)),
            8 => Some(legacy(h(0, 2)?, h(2, 2)?, h(4, 2)?, h(6, 2)? / 255.)),
            _ => None,
        };
    }
    if let Some(inner) = l
        .strip_prefix("color-mix(")
        .and_then(|r| r.strip_suffix(')'))
    {
        return color_mix(inner, current);
    }
    if let Some(inner) = l
        .strip_prefix("rgba(")
        .or_else(|| l.strip_prefix("rgb("))
        .and_then(|r| r.strip_suffix(')'))
    {
        let parts: Vec<String> = if inner.contains(',') {
            inner.split(',').map(|p| p.trim().to_string()).collect()
        } else {
            inner
                .replace('/', " ")
                .split_whitespace()
                .map(String::from)
                .collect()
        };
        let ch = |p: &str| -> Option<f32> {
            let v = match numeric(p)? {
                Num::Pct(v) => v * 2.55,
                n => n.value(),
            };
            Some(v.round().clamp(0., 255.) as f32)
        };
        let a = match parts.get(3) {
            Some(p) => match numeric(p)? {
                Num::Pct(v) => v / 100.,
                n => n.value(),
            },
            None => 1.,
        };
        // legacy rgba() alpha is quantized to 8 bits
        let a = ((a.clamp(0., 1.) as f32 * 255.).round()) / 255.;
        return Some(legacy(
            ch(parts.first()?)?,
            ch(parts.get(1)?)?,
            ch(parts.get(2)?)?,
            a,
        ));
    }
    NAMED.iter().find(|(n, _)| *n == l).map(|(_, v)| {
        legacy(
            (v >> 16) as f32,
            ((v >> 8) & 255) as f32,
            (v & 255) as f32,
            1.,
        )
    })
}

/// color-mix(in srgb, c1 [p1], c2 [p2]): premultiplied interpolation in float
/// (Color::InterpolateColors), the amount p2 / (p1 + p2) and the alpha multiplier from
/// CSSColorMixValue.
fn color_mix(inner: &str, current: Rgba) -> Option<Rgba> {
    let parts = split_top(inner, ',');
    let space = parts.first()?.trim();
    if !(space == "in srgb" || space == "in srgb-legacy") {
        return None;
    }
    let item = |p: &str| -> Option<(Rgba, Option<f64>)> {
        let toks = crate::value::tokens(p);
        let mut c = None;
        let mut pct = None;
        for t in &toks {
            if let Some(Num::Pct(v)) = numeric(t) {
                pct = Some(v);
            } else {
                c = Some(color(t, current)?);
            }
        }
        Some((c?, pct))
    };
    let (c1, p1) = item(parts.get(1)?)?;
    let (c2, p2) = item(parts.get(2)?)?;
    let (mut q1, mut q2) = (0.5f64, 0.5f64);
    if let Some(p) = p1 {
        q1 = p.clamp(0., 100.) / 100.;
    }
    if let Some(p) = p2 {
        q2 = p.clamp(0., 100.) / 100.;
    }
    if p1.is_some() && p2.is_none() {
        q2 = 1. - q1;
    } else if p2.is_some() && p1.is_none() {
        q1 = 1. - q2;
    }
    let sum = q1 + q2;
    if sum == 0. {
        return Some([0., 0., 0., 0.]);
    }
    let amount = (q2 / sum) as f32;
    let alpha_mult = if sum <= 1. { sum as f32 } else { 1. };
    // PremultiplyColor, Blend (from + (to − from)·t), UnpremultiplyColor
    let pre = |c: Rgba| [c[0] * c[3], c[1] * c[3], c[2] * c[3]];
    let (a1, a2) = (pre(c1), pre(c2));
    let blend = |a: f32, b: f32| a + (b - a) * amount;
    let alpha = blend(c1[3], c2[3]);
    let mut out = [
        blend(a1[0], a2[0]),
        blend(a1[1], a2[1]),
        blend(a1[2], a2[2]),
        alpha,
    ];
    if alpha != 0. {
        for v in &mut out[..3] {
            *v /= alpha;
        }
    }
    out[3] *= alpha_mult;
    Some(out)
}

/// SkColor4f::toSkColor channel: pinned, ·255 + 0.5, truncated.
pub fn to_paint(c: Rgba) -> crate::paint2::Color {
    let ch = |v: f32| (v.clamp(0., 1.) * 255. + 0.5) as u8;
    crate::paint2::Color::rgba(ch(c[0]), ch(c[1]), ch(c[2]), c[3])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calc_with_vars_and_percentages() {
        let mut vars = HashMap::new();
        vars.insert("--d".to_string(), "1".to_string());
        let s = substitute("calc(var(--d) * 10% + (1 - var(--d)) * 0%)", &vars).unwrap();
        assert_eq!(numeric(&s), Some(Num::Pct(10.)));
        assert_eq!(
            substitute("var(--x,#9df0a6)", &vars).as_deref(),
            Some("#9df0a6")
        );
        assert_eq!(substitute("var(--x)", &vars), None);
    }

    #[test]
    fn color_mix_in_srgb() {
        let c = color("color-mix(in srgb,#9df0a6 10%,#06110a)", [0., 0., 0., 1.]).unwrap();
        let p = to_paint(c);
        // 0.1·157 + 0.9·6 = 21.1, 0.1·240 + 0.9·17 = 39.3, 0.1·166 + 0.9·10 = 25.6
        assert_eq!((p.r, p.g, p.b), (21, 39, 26));
        assert_eq!(c[3], 1.);
    }

    #[test]
    fn scoped_rules_match_inside_their_root() {
        let doc = scraper::Html::parse_fragment(
            r#"<svg class="iso"><path class="top"/></svg><svg><path class="top"/></svg>"#,
        );
        let sheet =
            Sheet::parse(&["@scope (svg.iso) { :scope{--k:1} .top{fill:red} }".to_string()]);
        let sel = Selector::parse("path").unwrap();
        let paths: Vec<_> = doc.select(&sel).collect();
        assert_eq!(sheet.matching(&paths[0]).len(), 1);
        assert_eq!(sheet.matching(&paths[1]).len(), 0);
        let svg = doc.select(&Selector::parse("svg").unwrap()).next().unwrap();
        assert_eq!(sheet.matching(&svg)[0].3, "--k");
    }
}
