//! CSS values as SVG content uses them: `var()` with fallbacks, `calc()` over numbers and
//! percentages, and colors, including `color-mix(in srgb, …)`, kept in float as Blink keeps
//! them.

use std::collections::HashMap;

use crate::value::split_top;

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
    // names, hsl(), oklch() and the rest, as the page parses them
    crate::value::parse_color(&l).map(|c| [c.r, c.g, c.b, c.a])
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
}
