//! Parsing of the CSS values lienzo's dialect allows: lengths, colors, gradients,
//! shadows. Anything outside the dialect parses to `None` and the declaration is dropped.

use crate::transform2::{angle, degrees_as_px};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Color = Color {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 0.,
    };
    pub const BLACK: Color = Color {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 1.,
    };
    pub const WHITE: Color = Color {
        r: 1.,
        g: 1.,
        b: 1.,
        a: 1.,
    };

    pub fn rgba8(r: u8, g: u8, b: u8, a: f32) -> Color {
        Color {
            r: r as f32 / 255.,
            g: g as f32 / 255.,
            b: b as f32 / 255.,
            a,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.a > 0.001
    }

    pub fn with_alpha(self, k: f32) -> Color {
        Color {
            a: self.a * k,
            ..self
        }
    }
}

/// A length before layout: `em` already resolved against the element's font size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Len {
    Px(f32),
    Pct(f32),
    Auto,
    /// calc(a% + b px): a percentage of the base plus px
    Calc(f32, f32),
    /// A keyword of the sizing properties (width, min-height, flex-basis…)
    Size(Sizing),
}

/// The sizing keywords (css-sizing-3 §3.2, css-sizing-4 §4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sizing {
    MinContent,
    MaxContent,
    FitContent,
    Stretch,
}

impl Sizing {
    pub fn parse(s: &str) -> Option<Sizing> {
        Some(match s.strip_prefix("-webkit-").unwrap_or(s) {
            "min-content" => Sizing::MinContent,
            "max-content" => Sizing::MaxContent,
            "fit-content" => Sizing::FitContent,
            "stretch" if s == "stretch" => Sizing::Stretch,
            "fill-available" if s != "fill-available" => Sizing::Stretch,
            _ => return None,
        })
    }

    pub fn css(self) -> &'static str {
        match self {
            Sizing::MinContent => "min-content",
            Sizing::MaxContent => "max-content",
            Sizing::FitContent => "fit-content",
            Sizing::Stretch => "stretch",
        }
    }
}

impl Len {
    pub fn px_or(self, fallback: f32) -> f32 {
        match self {
            Len::Px(v) => v,
            _ => fallback,
        }
    }

    pub fn resolve(self, basis: f32) -> Option<f32> {
        match self {
            Len::Px(v) => Some(v),
            Len::Pct(p) => Some(basis * p / 100.),
            Len::Calc(p, px) => Some(basis * p / 100. + px),
            Len::Auto | Len::Size(_) => None,
        }
    }
}

/// Splits on `sep` at nesting depth 0 (outside parentheses and quotes).
pub fn split_top(s: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut cur = String::new();
    for c in s.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
                cur.push(c);
            }
            None => match c {
                '"' | '\'' => {
                    quote = Some(c);
                    cur.push(c);
                }
                '(' => {
                    depth += 1;
                    cur.push(c);
                }
                ')' => {
                    depth -= 1;
                    cur.push(c);
                }
                _ if c == sep && depth == 0 => {
                    out.push(std::mem::take(&mut cur));
                }
                _ => cur.push(c),
            },
        }
    }
    out.push(cur);
    out
}

/// Whitespace-separated tokens, keeping function calls whole.
pub fn tokens(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut quote = None;
    let mut cur = String::new();
    for c in s.chars() {
        match c {
            // white space in a string is part of it
            c if quote.is_some() => {
                if quote == Some(c) {
                    quote = None;
                }
                cur.push(c)
            }
            '"' | '\'' => {
                quote = Some(c);
                cur.push(c)
            }
            '(' => {
                depth += 1;
                cur.push(c)
            }
            ')' => {
                depth -= 1;
                cur.push(c)
            }
            c if c.is_whitespace() && depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// A length in px; `em` against `font_size`. `calc()` with + and - of px/em terms.
pub fn parse_len(s: &str, font_size: f32) -> Option<Len> {
    let s = s.trim();
    if s == "auto" {
        return Some(Len::Auto);
    }
    if is_math(s) {
        return match math(s, font_size)? {
            Math::Length(0., px) => Some(Len::Px(clamped(px))),
            Math::Length(pct, px) => Some(Len::Calc(pct as f32, clamped(px))),
            // a bare number is only a length when it is zero
            Math::Number(n) => (n == 0.).then_some(Len::Px(0.)),
        };
    }
    if let Some(v) = s.strip_suffix('%') {
        return v.trim().parse().ok().map(Len::Pct);
    }
    parse_px(s, font_size).map(Len::Px)
}

pub fn parse_px(s: &str, font_size: f32) -> Option<f32> {
    let s = s.trim();
    if s == "0" {
        return Some(0.);
    }
    // ex and ch need the font's x-height and "0" advance, which styles don't have here:
    // only a zero is known
    if let Some(v) = s.strip_suffix("ex").or_else(|| s.strip_suffix("ch")) {
        return v
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|v| *v == 0.)
            .map(|_| 0.);
    }
    // absolute units: 96px per inch
    let units = [
        ("px", 1.0),
        ("rem", root_font_size()),
        ("em", font_size),
        ("pt", 4. / 3.),
        ("pc", 16.),
        ("in", 96.),
        ("cm", 96. / 2.54),
        ("mm", 96. / 25.4),
        ("q", 96. / 101.6),
        ("Q", 96. / 101.6),
    ];
    for (u, k) in units {
        if let Some(v) = s.strip_suffix(u) {
            return v.trim().parse::<f32>().ok().map(|v| v * k);
        }
    }
    // a unitless length is only allowed as zero
    s.parse::<f32>().ok().filter(|v| *v == 0.).map(|_| 0.)
}

/// What a math function comes to: a number, or a percentage and px.
#[derive(Clone, Copy, Debug)]
enum Math {
    Number(f64),
    Length(f64, f64),
}

const MATH: [&str; 4] = ["calc(", "min(", "max(", "clamp("];

fn is_math(s: &str) -> bool {
    s.ends_with(')') && MATH.iter().any(|f| s.starts_with(f))
}

/// `calc(infinity * 1px)` is the longest length layout knows, as in Blink.
fn clamped(px: f64) -> f32 {
    px.clamp(-33554428., 33554428.) as f32
}

/// A math function, or a sum inside one, in doubles as Blink works it out. `min()`, `max()`
/// and `clamp()` compare numbers or px, not percentages, whose base is not known here.
fn math(s: &str, font_size: f32) -> Option<Math> {
    let s = s.trim();
    let arguments = |f: &str| {
        let inner = s.strip_prefix(f)?.strip_suffix(')')?;
        // the parenthesis at the end is the one the function opens
        (crate::style::closing_paren(&s[f.len()..]) == Some(inner.len())).then_some(inner)
    };
    if let Some(inner) = arguments("calc(").or_else(|| arguments("(")) {
        return math(inner, font_size);
    }
    for f in ["min(", "max(", "clamp("] {
        let Some(inner) = arguments(f) else { continue };
        let (mut values, mut length) = (Vec::new(), false);
        for a in split_top(inner, ',') {
            values.push(match math(&a, font_size)? {
                Math::Number(n) => n,
                Math::Length(0., px) => {
                    length = true;
                    px
                }
                Math::Length(..) => return None,
            });
        }
        let v = match (f, values.as_slice()) {
            ("min(", v) => v.iter().copied().reduce(f64::min)?,
            ("max(", v) => v.iter().copied().reduce(f64::max)?,
            (_, [low, v, high]) => low.max(v.min(*high)),
            _ => return None,
        };
        return Some(if length {
            Math::Length(0., v)
        } else {
            Math::Number(v)
        });
    }
    // `*` and `/` need no white space around them (`12.5%*2`)
    let spaced = s.replace('*', " * ").replace('/', " / ");
    let terms = split_top(&spaced, ' ');
    let mut terms = terms.iter().map(|t| t.trim()).filter(|t| !t.is_empty());
    let value = |t: &str| {
        if let Ok(n) = t.parse::<f64>() {
            return Some(Math::Number(n));
        }
        if t.starts_with('(') || is_math(t) {
            return math(t, font_size);
        }
        match parse_len(t, font_size)? {
            Len::Px(px) => Some(Math::Length(0., px as f64)),
            Len::Pct(pct) => Some(Math::Length(pct as f64, 0.)),
            _ => None,
        }
    };
    // the sum so far, and the product being read with its sign
    let mut sum: Option<Math> = None;
    let mut product = value(terms.next()?)?;
    let mut sign = 1.;
    let add = |sum: Option<Math>, sign: f64, v: Math| {
        Some(match (sum, v) {
            (None, v) => scaled(v, sign),
            (Some(Math::Number(a)), Math::Number(b)) => Math::Number(a + sign * b),
            (Some(Math::Length(p, a)), Math::Length(q, b)) => {
                Math::Length(p + sign * q, a + sign * b)
            }
            // a bare zero passes for a length
            (Some(Math::Number(0.)), v @ Math::Length(..)) => scaled(v, sign),
            (Some(v @ Math::Length(..)), Math::Number(0.)) => v,
            _ => return None,
        })
    };
    while let Some(op) = terms.next() {
        let next = value(terms.next()?)?;
        match (op, product, next) {
            ("*", v, Math::Number(n)) | ("*", Math::Number(n), v) => product = scaled(v, n),
            ("/", v, Math::Number(n)) if n != 0. => {
                product = match v {
                    Math::Number(a) => Math::Number(a / n),
                    Math::Length(p, a) => Math::Length(p / n, a / n),
                }
            }
            ("+" | "-", ..) => {
                sum = add(sum, sign, product);
                sum?;
                (product, sign) = (next, if op == "-" { -1. } else { 1. });
            }
            _ => return None,
        }
    }
    add(sum, sign, product)
}

fn scaled(v: Math, k: f64) -> Math {
    // no part of a length stays none of it, times infinity too
    let times = |a: f64| if a == 0. { 0. } else { a * k };
    match v {
        Math::Number(n) => Math::Number(times(n)),
        Math::Length(pct, px) => Math::Length(times(pct), times(px)),
    }
}

pub fn parse_number(s: &str) -> Option<f32> {
    let s = s.trim();
    if is_math(s) {
        return number(s).map(|n| n as f32);
    }
    s.parse().ok()
}

/// A number, written out or as a math function.
pub fn number(s: &str) -> Option<f64> {
    let s = s.trim();
    if is_math(s) {
        return match math(s, 16.)? {
            Math::Number(n) => Some(n),
            Math::Length(..) => None,
        };
    }
    s.parse().ok()
}

/// A whole number, as `z-index` and `order` take: a math function's rounds.
pub fn parse_integer(s: &str) -> Option<i32> {
    let s = s.trim();
    s.parse().ok().or_else(|| {
        is_math(s)
            .then(|| number(s))?
            .map(|n| (n + 0.5).floor() as i32)
    })
}

/// A color function's components: up to `n` numbers (percentages as given fractions of
/// `pct`, angles in degrees, `none` as 0) and the alpha after `/` (or a 4th, legacy).
fn color_args(inner: &str, pct: [f32; 3]) -> Option<([f32; 3], f32)> {
    let legacy = inner.contains(',');
    let (main, alpha) = if legacy {
        let p: Vec<&str> = inner.split(',').map(str::trim).collect();
        match p.len() {
            3 => (p[..3].join(" "), None),
            4 => (p[..3].join(" "), Some(p[3].to_string())),
            _ => return None,
        }
    } else {
        match inner.split_once('/') {
            Some((m, a)) => (m.to_string(), Some(a.trim().to_string())),
            None => (inner.to_string(), None),
        }
    };
    let num = |t: &str, pct: f32| -> Option<f32> {
        let t = t.trim();
        if t == "none" {
            return Some(0.);
        }
        if let Some(v) = t.strip_suffix('%') {
            return Some(v.parse::<f32>().ok()? / 100. * pct);
        }
        for (u, k) in [
            ("deg", 1.),
            ("grad", 0.9),
            ("rad", 180. / std::f32::consts::PI),
            ("turn", 360.),
        ] {
            if let Some(v) = t.strip_suffix(u) {
                return Some(v.parse::<f32>().ok()? * k);
            }
        }
        t.parse::<f32>().ok().filter(|v| v.is_finite())
    };
    let parts: Vec<&str> = main.split_whitespace().collect();
    if parts.len() != 3 {
        return None;
    }
    let c = [
        num(parts[0], pct[0])?,
        num(parts[1], pct[1])?,
        num(parts[2], pct[2])?,
    ];
    let a = match alpha {
        Some(a) => num(&a, 1.)?.clamp(0., 1.),
        None => 1.,
    };
    Some((c, a))
}

fn hsl_rgb(h: f32, s: f32, l: f32) -> [f32; 3] {
    let h = h.rem_euclid(360.);
    let s = s.clamp(0., 1.);
    let f = |n: f32| {
        let k = (n + h / 30.) % 12.;
        let a = s * l.min(1. - l);
        l - a * (k - 3.).min(9. - k).clamp(-1., 1.)
    };
    [f(0.), f(8.), f(4.)]
}

fn gamma(v: f32) -> f32 {
    let a = v.abs();
    let g = if a <= 0.0031308 {
        12.92 * a
    } else {
        1.055 * a.powf(1. / 2.4) - 0.055
    };
    g.copysign(v)
}

fn linear(v: f32) -> f32 {
    let a = v.abs();
    let l = if a <= 0.04045 {
        a / 12.92
    } else {
        ((a + 0.055) / 1.055).powf(2.4)
    };
    l.copysign(v)
}

fn oklab_lin(l: f32, a: f32, b: f32) -> [f32; 3] {
    let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    [
        4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_94 * s_,
        -1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_38 * s_,
        -0.004_196_086_3 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_,
    ]
}

fn lin_oklab(c: [f32; 3]) -> [f32; 3] {
    let l = (0.412_221_46 * c[0] + 0.536_332_55 * c[1] + 0.051_445_995 * c[2]).cbrt();
    let m = (0.211_903_5 * c[0] + 0.680_699_5 * c[1] + 0.107_396_96 * c[2]).cbrt();
    let s = (0.088_302_46 * c[0] + 0.281_718_85 * c[1] + 0.629_978_7 * c[2]).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// CIE Lab (D50) to linear sRGB.
fn lab_lin(l: f32, a: f32, b: f32) -> [f32; 3] {
    let (k, e) = (24389. / 27., 216. / 24389.);
    let f1 = (l + 16.) / 116.;
    let f0 = a / 500. + f1;
    let f2 = f1 - b / 200.;
    let x = if f0.powi(3) > e {
        f0.powi(3)
    } else {
        (116. * f0 - 16.) / k
    };
    let y = if l > k * e {
        ((l + 16.) / 116.).powi(3)
    } else {
        l / k
    };
    let z = if f2.powi(3) > e {
        f2.powi(3)
    } else {
        (116. * f2 - 16.) / k
    };
    let (x, y, z) = (x * 0.3457 / 0.3585, y, z * (1. - 0.3457 - 0.3585) / 0.3585);
    // Bradford D50 to D65, then XYZ to linear sRGB
    let (x, y, z) = (
        0.955_473_4 * x - 0.023_098_538 * y + 0.063_259_31 * z,
        -0.028_369_706 * x + 1.009_995_5 * y + 0.021_041_399 * z,
        0.012_314_002 * x - 0.020_507_696 * y + 1.330_365_9 * z,
    );
    [
        3.240_97 * x - 1.537_383_2 * y - 0.498_610_76 * z,
        -0.969_243_6 * x + 1.875_967_5 * y + 0.041_555_06 * z,
        0.055_630_08 * x - 0.203_976_96 * y + 1.056_971_5 * z,
    ]
}

fn rgb_color(c: [f32; 3], a: f32) -> Color {
    Color {
        r: c[0].clamp(0., 1.),
        g: c[1].clamp(0., 1.),
        b: c[2].clamp(0., 1.),
        a,
    }
}

/// hsl(), hwb(), lab(), lch(), oklab(), oklch(), color() and color-mix() (CSS Color 4
/// and 5), in sRGB with out-of-gamut channels clipped.
fn parse_color_fn(s: &str) -> Option<Color> {
    let (name, rest) = s.split_once('(')?;
    let inner = rest.strip_suffix(')')?;
    let polar = |l: f32, c: f32, h: f32| (l, c * h.to_radians().cos(), c * h.to_radians().sin());
    match name.trim() {
        "hsl" | "hsla" => {
            let (c, a) = color_args(inner, [1., 1., 1.])?;
            // legacy numbers without % are percentages too
            let pc = |v: f32, t: &str| if t.contains('%') { v } else { v / 100. };
            let toks: Vec<&str> = inner
                .split([',', '/'])
                .flat_map(|t| t.split_whitespace())
                .collect();
            let (s_, l_) = (
                pc(c[1], toks.get(1).copied().unwrap_or("%")),
                pc(c[2], toks.get(2).copied().unwrap_or("%")),
            );
            Some(rgb_color(hsl_rgb(c[0], s_, l_), a))
        }
        "hwb" => {
            let (c, a) = color_args(inner, [1., 1., 1.])?;
            let toks: Vec<&str> = inner.split('/').next()?.split_whitespace().collect();
            let pc = |v: f32, t: &str| if t.contains('%') { v } else { v / 100. };
            let (w, b) = (pc(c[1], toks.get(1)?), pc(c[2], toks.get(2)?));
            if w + b >= 1. {
                let g = w / (w + b);
                return Some(rgb_color([g, g, g], a));
            }
            let rgb = hsl_rgb(c[0], 1., 0.5).map(|v| v * (1. - w - b) + w);
            Some(rgb_color(rgb, a))
        }
        "lab" => {
            let (c, a) = color_args(inner, [100., 125., 125.])?;
            Some(rgb_color(
                lab_lin(c[0].clamp(0., 100.), c[1], c[2]).map(gamma),
                a,
            ))
        }
        "lch" => {
            let (c, a) = color_args(inner, [100., 150., 1.])?;
            let (l, x, y) = polar(c[0].clamp(0., 100.), c[1].max(0.), c[2]);
            Some(rgb_color(lab_lin(l, x, y).map(gamma), a))
        }
        "oklab" => {
            let (c, a) = color_args(inner, [1., 0.4, 0.4])?;
            Some(rgb_color(
                oklab_lin(c[0].clamp(0., 1.), c[1], c[2]).map(gamma),
                a,
            ))
        }
        "oklch" => {
            let (c, a) = color_args(inner, [1., 0.4, 1.])?;
            let (l, x, y) = polar(c[0].clamp(0., 1.), c[1].max(0.), c[2]);
            Some(rgb_color(oklab_lin(l, x, y).map(gamma), a))
        }
        "color" => {
            let (space, args) = inner.trim().split_once(char::is_whitespace)?;
            let (c, a) = color_args(args, [1., 1., 1.])?;
            let rgb = match space {
                "srgb" => c,
                "srgb-linear" => c.map(gamma),
                "display-p3" => {
                    let l = c.map(linear);
                    [
                        1.224_940_2 * l[0] - 0.224_940_18 * l[1],
                        -0.042_056_955 * l[0] + 1.042_056_9 * l[1],
                        -0.019_637_555 * l[0] - 0.078_636_04 * l[1] + 1.098_273_6 * l[2],
                    ]
                    .map(gamma)
                }
                _ => return None,
            };
            Some(rgb_color(rgb, a))
        }
        "color-mix" => color_mix(inner),
        _ => None,
    }
}

/// linear sRGB to CIE Lab (D50).
fn lin_lab(c: [f32; 3]) -> [f32; 3] {
    let x = 0.412_390_8 * c[0] + 0.357_584_33 * c[1] + 0.180_480_8 * c[2];
    let y = 0.212_639 * c[0] + 0.715_168_65 * c[1] + 0.072_192_32 * c[2];
    let z = 0.019_330_818 * c[0] + 0.119_194_78 * c[1] + 0.950_532_14 * c[2];
    // Bradford D65 to D50
    let (x, y, z) = (
        1.047_929_8 * x + 0.022_946_793 * y - 0.050_192_23 * z,
        0.029_627_815 * x + 0.990_434_5 * y - 0.017_073_825 * z,
        -0.009_243_058 * x + 0.015_055_144 * y + 0.751_874_3 * z,
    );
    let (k, e) = (24389. / 27., 216. / 24389.);
    let f = |v: f32| {
        if v > e {
            v.cbrt()
        } else {
            (k * v + 16.) / 116.
        }
    };
    let (fx, fy, fz) = (
        f(x / (0.3457 / 0.3585)),
        f(y),
        f(z / ((1. - 0.3457 - 0.3585) / 0.3585)),
    );
    [116. * fy - 16., 500. * (fx - fy), 200. * (fy - fz)]
}

fn rgb_hsl(c: [f32; 3]) -> [f32; 3] {
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let l = (mx + mn) / 2.;
    let d = mx - mn;
    if d == 0. {
        return [0., 0., l];
    }
    let s = if l == 0. || l == 1. {
        0.
    } else {
        (mx - l) / l.min(1. - l)
    };
    let h = if mx == c[0] {
        (c[1] - c[2]) / d + if c[1] < c[2] { 6. } else { 0. }
    } else if mx == c[1] {
        (c[2] - c[0]) / d + 2.
    } else {
        (c[0] - c[1]) / d + 4.
    };
    [h * 60., s, l]
}

/// Whether a color space's third component is a hue.
fn polar(space: &str) -> bool {
    matches!(space, "hsl" | "hwb" | "lch" | "oklch")
}

/// An sRGB color's components in an interpolation color space.
fn to_space(c: &Color, space: &str) -> [f32; 3] {
    let rgb = [c.r, c.g, c.b];
    let lch = |l: [f32; 3]| {
        [
            l[0],
            (l[1] * l[1] + l[2] * l[2]).sqrt(),
            l[2].atan2(l[1]).to_degrees().rem_euclid(360.),
        ]
    };
    match space {
        "srgb-linear" => rgb.map(linear),
        "oklab" => lin_oklab(rgb.map(linear)),
        "oklch" => lch(lin_oklab(rgb.map(linear))),
        "lab" => lin_lab(rgb.map(linear)),
        "lch" => lch(lin_lab(rgb.map(linear))),
        "hsl" => rgb_hsl(rgb),
        "hwb" => {
            let h = rgb_hsl(rgb)[0];
            [
                h,
                rgb[0].min(rgb[1]).min(rgb[2]),
                1. - rgb[0].max(rgb[1]).max(rgb[2]),
            ]
        }
        _ => rgb,
    }
}

/// Components in `space` back to (unclipped) sRGB.
fn from_space(v: [f32; 3], space: &str) -> [f32; 3] {
    let lab = |v: [f32; 3]| {
        [
            v[0],
            v[1] * v[2].to_radians().cos(),
            v[1] * v[2].to_radians().sin(),
        ]
    };
    match space {
        "srgb-linear" => v.map(gamma),
        "oklab" => oklab_lin(v[0], v[1], v[2]).map(gamma),
        "oklch" => {
            let l = lab(v);
            oklab_lin(l[0], l[1], l[2]).map(gamma)
        }
        "lab" => lab_lin(v[0], v[1], v[2]).map(gamma),
        "lch" => {
            let l = lab(v);
            lab_lin(l[0], l[1], l[2]).map(gamma)
        }
        "hsl" => hsl_rgb(v[0], v[1], v[2]),
        "hwb" => {
            let (w, b) = (v[1], v[2]);
            if w + b >= 1. {
                let g = w / (w + b);
                [g, g, g]
            } else {
                hsl_rgb(v[0], 1., 0.5).map(|x| x * (1. - w - b) + w)
            }
        }
        _ => v,
    }
}

/// Interpolates `a` to `b` at `t` in `space` (premultiplied alpha, hues by `hue`:
/// shorter, longer, increasing or decreasing), as CSS Color 4 §12 does.
pub fn mix_in(a: &Color, b: &Color, t: f32, space: &str, hue: &str) -> Color {
    let (va, vb) = (to_space(a, space), to_space(b, space));
    let alpha = a.a * (1. - t) + b.a * t;
    let mut out = [0f32; 3];
    for i in 0..3 {
        if polar(space) && i == 0 && matches!(space, "hsl" | "hwb")
            || polar(space) && i == 2 && matches!(space, "lch" | "oklch")
        {
            let (h1, mut h2) = (va[i], vb[i]);
            let d = h2 - h1;
            match hue {
                "longer" if d.abs() < 180. && d != 0. => h2 += if d > 0. { -360. } else { 360. },
                "increasing" if d < 0. => h2 += 360.,
                "decreasing" if d > 0. => h2 -= 360.,
                "shorter" | "" if d > 180. => h2 -= 360.,
                "shorter" | "" if d < -180. => h2 += 360.,
                _ => {}
            }
            out[i] = (h1 + (h2 - h1) * t).rem_euclid(360.);
        } else if alpha > 0. {
            out[i] = (va[i] * a.a * (1. - t) + vb[i] * b.a * t) / alpha;
        }
    }
    rgb_color(from_space(out, space), alpha)
}

/// color-mix(in <space> [<hue> hue]?, <color> <p>?, <color> <p>?).
fn color_mix(inner: &str) -> Option<Color> {
    let parts = split_top(inner, ',');
    if parts.len() != 3 {
        return None;
    }
    let method: Vec<&str> = parts[0]
        .trim()
        .strip_prefix("in ")?
        .split_whitespace()
        .collect();
    let space = *method.first()?;
    let hue = method.get(1).copied().unwrap_or("shorter");
    let item = |p: &str| -> Option<(Color, Option<f32>)> {
        // the percentage may come before or after the color
        let toks: Vec<String> = split_top(p.trim(), ' ')
            .into_iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .collect();
        let pct = toks
            .iter()
            .find(|t| t.ends_with('%') && t[..t.len() - 1].parse::<f32>().is_ok())
            .cloned();
        let col: String = toks
            .iter()
            .filter(|t| Some(*t) != pct.as_ref())
            .cloned()
            .collect::<Vec<_>>()
            .join(" ");
        Some((
            parse_color(&col)?,
            pct.map(|t| t[..t.len() - 1].parse::<f32>().unwrap() / 100.),
        ))
    };
    let (c1, p1) = item(&parts[1])?;
    let (c2, p2) = item(&parts[2])?;
    let (p1, p2) = match (p1, p2) {
        (None, None) => (0.5, 0.5),
        (Some(a), None) => (a, 1. - a),
        (None, Some(b)) => (1. - b, b),
        (Some(a), Some(b)) => (a, b),
    };
    let sum = p1 + p2;
    if sum <= 0. {
        return None;
    }
    let mut c = mix_in(&c1, &c2, p2 / sum, space, hue);
    c.a *= sum.min(1.);
    Some(c)
}

pub fn parse_color(s: &str) -> Option<Color> {
    // light-dark(a, b) under a light color scheme
    if let Some(inner) = s
        .trim()
        .strip_prefix("light-dark(")
        .and_then(|r| r.strip_suffix(')'))
    {
        return parse_color(split_top(inner, ',').first()?.trim());
    }
    let s = s.trim().to_ascii_lowercase();
    if let Some(c) = parse_color_fn(&s) {
        return Some(c);
    }
    if let Some(hex) = s.strip_prefix('#') {
        // the digits are cut out by bytes
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let h = |i: usize, n: usize| u8::from_str_radix(&hex[i..i + n], 16).ok();
        return match hex.len() {
            3 => Some(Color::rgba8(
                h(0, 1)? * 17,
                h(1, 1)? * 17,
                h(2, 1)? * 17,
                1.,
            )),
            4 => Some(Color::rgba8(
                h(0, 1)? * 17,
                h(1, 1)? * 17,
                h(2, 1)? * 17,
                h(3, 1)? as f32 * 17. / 255.,
            )),
            6 => Some(Color::rgba8(h(0, 2)?, h(2, 2)?, h(4, 2)?, 1.)),
            8 => Some(Color::rgba8(
                h(0, 2)?,
                h(2, 2)?,
                h(4, 2)?,
                h(6, 2)? as f32 / 255.,
            )),
            _ => None,
        };
    }
    if let Some(inner) = s
        .strip_prefix("rgba(")
        .or_else(|| s.strip_prefix("rgb("))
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
        let ch = |p: &str| -> Option<u8> {
            if let Some(v) = p.strip_suffix('%') {
                Some((v.parse::<f32>().ok()? * 2.55).round().clamp(0., 255.) as u8)
            } else {
                Some(p.parse::<f32>().ok()?.round().clamp(0., 255.) as u8)
            }
        };
        let a = match parts.get(3) {
            Some(p) => match p.strip_suffix('%') {
                Some(v) => v.parse::<f32>().ok()? / 100.,
                None => p.parse::<f32>().ok()?,
            },
            None => 1.,
        };
        return Some(Color::rgba8(
            ch(parts.first()?)?,
            ch(parts.get(1)?)?,
            ch(parts.get(2)?)?,
            a,
        ));
    }
    Some(match s.as_str() {
        "transparent" => Color::TRANSPARENT,
        "black" => Color::BLACK,
        "white" => Color::WHITE,
        // the CSS named colors
        "aliceblue" => Color::rgba8(0xf0, 0xf8, 0xff, 1.),
        "antiquewhite" => Color::rgba8(0xfa, 0xeb, 0xd7, 1.),
        "aqua" => Color::rgba8(0x00, 0xff, 0xff, 1.),
        "aquamarine" => Color::rgba8(0x7f, 0xff, 0xd4, 1.),
        "azure" => Color::rgba8(0xf0, 0xff, 0xff, 1.),
        "beige" => Color::rgba8(0xf5, 0xf5, 0xdc, 1.),
        "bisque" => Color::rgba8(0xff, 0xe4, 0xc4, 1.),
        "blanchedalmond" => Color::rgba8(0xff, 0xeb, 0xcd, 1.),
        "blue" => Color::rgba8(0x00, 0x00, 0xff, 1.),
        "blueviolet" => Color::rgba8(0x8a, 0x2b, 0xe2, 1.),
        "brown" => Color::rgba8(0xa5, 0x2a, 0x2a, 1.),
        "burlywood" => Color::rgba8(0xde, 0xb8, 0x87, 1.),
        "cadetblue" => Color::rgba8(0x5f, 0x9e, 0xa0, 1.),
        "chartreuse" => Color::rgba8(0x7f, 0xff, 0x00, 1.),
        "chocolate" => Color::rgba8(0xd2, 0x69, 0x1e, 1.),
        "coral" => Color::rgba8(0xff, 0x7f, 0x50, 1.),
        "cornflowerblue" => Color::rgba8(0x64, 0x95, 0xed, 1.),
        "cornsilk" => Color::rgba8(0xff, 0xf8, 0xdc, 1.),
        "crimson" => Color::rgba8(0xdc, 0x14, 0x3c, 1.),
        "cyan" => Color::rgba8(0x00, 0xff, 0xff, 1.),
        "darkblue" => Color::rgba8(0x00, 0x00, 0x8b, 1.),
        "darkcyan" => Color::rgba8(0x00, 0x8b, 0x8b, 1.),
        "darkgoldenrod" => Color::rgba8(0xb8, 0x86, 0x0b, 1.),
        "darkgray" => Color::rgba8(0xa9, 0xa9, 0xa9, 1.),
        "darkgreen" => Color::rgba8(0x00, 0x64, 0x00, 1.),
        "darkgrey" => Color::rgba8(0xa9, 0xa9, 0xa9, 1.),
        "darkkhaki" => Color::rgba8(0xbd, 0xb7, 0x6b, 1.),
        "darkmagenta" => Color::rgba8(0x8b, 0x00, 0x8b, 1.),
        "darkolivegreen" => Color::rgba8(0x55, 0x6b, 0x2f, 1.),
        "darkorange" => Color::rgba8(0xff, 0x8c, 0x00, 1.),
        "darkorchid" => Color::rgba8(0x99, 0x32, 0xcc, 1.),
        "darkred" => Color::rgba8(0x8b, 0x00, 0x00, 1.),
        "darksalmon" => Color::rgba8(0xe9, 0x96, 0x7a, 1.),
        "darkseagreen" => Color::rgba8(0x8f, 0xbc, 0x8f, 1.),
        "darkslateblue" => Color::rgba8(0x48, 0x3d, 0x8b, 1.),
        "darkslategray" => Color::rgba8(0x2f, 0x4f, 0x4f, 1.),
        "darkslategrey" => Color::rgba8(0x2f, 0x4f, 0x4f, 1.),
        "darkturquoise" => Color::rgba8(0x00, 0xce, 0xd1, 1.),
        "darkviolet" => Color::rgba8(0x94, 0x00, 0xd3, 1.),
        "deeppink" => Color::rgba8(0xff, 0x14, 0x93, 1.),
        "deepskyblue" => Color::rgba8(0x00, 0xbf, 0xff, 1.),
        "dimgray" => Color::rgba8(0x69, 0x69, 0x69, 1.),
        "dimgrey" => Color::rgba8(0x69, 0x69, 0x69, 1.),
        "dodgerblue" => Color::rgba8(0x1e, 0x90, 0xff, 1.),
        "firebrick" => Color::rgba8(0xb2, 0x22, 0x22, 1.),
        "floralwhite" => Color::rgba8(0xff, 0xfa, 0xf0, 1.),
        "forestgreen" => Color::rgba8(0x22, 0x8b, 0x22, 1.),
        "fuchsia" => Color::rgba8(0xff, 0x00, 0xff, 1.),
        "gainsboro" => Color::rgba8(0xdc, 0xdc, 0xdc, 1.),
        "ghostwhite" => Color::rgba8(0xf8, 0xf8, 0xff, 1.),
        "gold" => Color::rgba8(0xff, 0xd7, 0x00, 1.),
        "goldenrod" => Color::rgba8(0xda, 0xa5, 0x20, 1.),
        "gray" => Color::rgba8(0x80, 0x80, 0x80, 1.),
        "green" => Color::rgba8(0x00, 0x80, 0x00, 1.),
        "greenyellow" => Color::rgba8(0xad, 0xff, 0x2f, 1.),
        "grey" => Color::rgba8(0x80, 0x80, 0x80, 1.),
        "honeydew" => Color::rgba8(0xf0, 0xff, 0xf0, 1.),
        "hotpink" => Color::rgba8(0xff, 0x69, 0xb4, 1.),
        "indianred" => Color::rgba8(0xcd, 0x5c, 0x5c, 1.),
        "indigo" => Color::rgba8(0x4b, 0x00, 0x82, 1.),
        "ivory" => Color::rgba8(0xff, 0xff, 0xf0, 1.),
        "khaki" => Color::rgba8(0xf0, 0xe6, 0x8c, 1.),
        "lavender" => Color::rgba8(0xe6, 0xe6, 0xfa, 1.),
        "lavenderblush" => Color::rgba8(0xff, 0xf0, 0xf5, 1.),
        "lawngreen" => Color::rgba8(0x7c, 0xfc, 0x00, 1.),
        "lemonchiffon" => Color::rgba8(0xff, 0xfa, 0xcd, 1.),
        "lightblue" => Color::rgba8(0xad, 0xd8, 0xe6, 1.),
        "lightcoral" => Color::rgba8(0xf0, 0x80, 0x80, 1.),
        "lightcyan" => Color::rgba8(0xe0, 0xff, 0xff, 1.),
        "lightgoldenrodyellow" => Color::rgba8(0xfa, 0xfa, 0xd2, 1.),
        "lightgray" => Color::rgba8(0xd3, 0xd3, 0xd3, 1.),
        "lightgreen" => Color::rgba8(0x90, 0xee, 0x90, 1.),
        "lightgrey" => Color::rgba8(0xd3, 0xd3, 0xd3, 1.),
        "lightpink" => Color::rgba8(0xff, 0xb6, 0xc1, 1.),
        "lightsalmon" => Color::rgba8(0xff, 0xa0, 0x7a, 1.),
        "lightseagreen" => Color::rgba8(0x20, 0xb2, 0xaa, 1.),
        "lightskyblue" => Color::rgba8(0x87, 0xce, 0xfa, 1.),
        "lightslategray" => Color::rgba8(0x77, 0x88, 0x99, 1.),
        "lightslategrey" => Color::rgba8(0x77, 0x88, 0x99, 1.),
        "lightsteelblue" => Color::rgba8(0xb0, 0xc4, 0xde, 1.),
        "lightyellow" => Color::rgba8(0xff, 0xff, 0xe0, 1.),
        "lime" => Color::rgba8(0x00, 0xff, 0x00, 1.),
        "limegreen" => Color::rgba8(0x32, 0xcd, 0x32, 1.),
        "linen" => Color::rgba8(0xfa, 0xf0, 0xe6, 1.),
        "magenta" => Color::rgba8(0xff, 0x00, 0xff, 1.),
        "maroon" => Color::rgba8(0x80, 0x00, 0x00, 1.),
        "mediumaquamarine" => Color::rgba8(0x66, 0xcd, 0xaa, 1.),
        "mediumblue" => Color::rgba8(0x00, 0x00, 0xcd, 1.),
        "mediumorchid" => Color::rgba8(0xba, 0x55, 0xd3, 1.),
        "mediumpurple" => Color::rgba8(0x93, 0x70, 0xdb, 1.),
        "mediumseagreen" => Color::rgba8(0x3c, 0xb3, 0x71, 1.),
        "mediumslateblue" => Color::rgba8(0x7b, 0x68, 0xee, 1.),
        "mediumspringgreen" => Color::rgba8(0x00, 0xfa, 0x9a, 1.),
        "mediumturquoise" => Color::rgba8(0x48, 0xd1, 0xcc, 1.),
        "mediumvioletred" => Color::rgba8(0xc7, 0x15, 0x85, 1.),
        "midnightblue" => Color::rgba8(0x19, 0x19, 0x70, 1.),
        "mintcream" => Color::rgba8(0xf5, 0xff, 0xfa, 1.),
        "mistyrose" => Color::rgba8(0xff, 0xe4, 0xe1, 1.),
        "moccasin" => Color::rgba8(0xff, 0xe4, 0xb5, 1.),
        "navajowhite" => Color::rgba8(0xff, 0xde, 0xad, 1.),
        "navy" => Color::rgba8(0x00, 0x00, 0x80, 1.),
        "oldlace" => Color::rgba8(0xfd, 0xf5, 0xe6, 1.),
        "olive" => Color::rgba8(0x80, 0x80, 0x00, 1.),
        "olivedrab" => Color::rgba8(0x6b, 0x8e, 0x23, 1.),
        "orange" => Color::rgba8(0xff, 0xa5, 0x00, 1.),
        "orangered" => Color::rgba8(0xff, 0x45, 0x00, 1.),
        "orchid" => Color::rgba8(0xda, 0x70, 0xd6, 1.),
        "palegoldenrod" => Color::rgba8(0xee, 0xe8, 0xaa, 1.),
        "palegreen" => Color::rgba8(0x98, 0xfb, 0x98, 1.),
        "paleturquoise" => Color::rgba8(0xaf, 0xee, 0xee, 1.),
        "palevioletred" => Color::rgba8(0xdb, 0x70, 0x93, 1.),
        "papayawhip" => Color::rgba8(0xff, 0xef, 0xd5, 1.),
        "peachpuff" => Color::rgba8(0xff, 0xda, 0xb9, 1.),
        "peru" => Color::rgba8(0xcd, 0x85, 0x3f, 1.),
        "pink" => Color::rgba8(0xff, 0xc0, 0xcb, 1.),
        "plum" => Color::rgba8(0xdd, 0xa0, 0xdd, 1.),
        "powderblue" => Color::rgba8(0xb0, 0xe0, 0xe6, 1.),
        "purple" => Color::rgba8(0x80, 0x00, 0x80, 1.),
        "rebeccapurple" => Color::rgba8(0x66, 0x33, 0x99, 1.),
        "red" => Color::rgba8(0xff, 0x00, 0x00, 1.),
        "rosybrown" => Color::rgba8(0xbc, 0x8f, 0x8f, 1.),
        "royalblue" => Color::rgba8(0x41, 0x69, 0xe1, 1.),
        "saddlebrown" => Color::rgba8(0x8b, 0x45, 0x13, 1.),
        "salmon" => Color::rgba8(0xfa, 0x80, 0x72, 1.),
        "sandybrown" => Color::rgba8(0xf4, 0xa4, 0x60, 1.),
        "seagreen" => Color::rgba8(0x2e, 0x8b, 0x57, 1.),
        "seashell" => Color::rgba8(0xff, 0xf5, 0xee, 1.),
        "sienna" => Color::rgba8(0xa0, 0x52, 0x2d, 1.),
        "silver" => Color::rgba8(0xc0, 0xc0, 0xc0, 1.),
        "skyblue" => Color::rgba8(0x87, 0xce, 0xeb, 1.),
        "slateblue" => Color::rgba8(0x6a, 0x5a, 0xcd, 1.),
        "slategray" => Color::rgba8(0x70, 0x80, 0x90, 1.),
        "slategrey" => Color::rgba8(0x70, 0x80, 0x90, 1.),
        "snow" => Color::rgba8(0xff, 0xfa, 0xfa, 1.),
        "springgreen" => Color::rgba8(0x00, 0xff, 0x7f, 1.),
        "steelblue" => Color::rgba8(0x46, 0x82, 0xb4, 1.),
        "tan" => Color::rgba8(0xd2, 0xb4, 0x8c, 1.),
        "teal" => Color::rgba8(0x00, 0x80, 0x80, 1.),
        "thistle" => Color::rgba8(0xd8, 0xbf, 0xd8, 1.),
        "tomato" => Color::rgba8(0xff, 0x63, 0x47, 1.),
        "turquoise" => Color::rgba8(0x40, 0xe0, 0xd0, 1.),
        "violet" => Color::rgba8(0xee, 0x82, 0xee, 1.),
        "wheat" => Color::rgba8(0xf5, 0xde, 0xb3, 1.),
        "whitesmoke" => Color::rgba8(0xf5, 0xf5, 0xf5, 1.),
        "yellow" => Color::rgba8(0xff, 0xff, 0x00, 1.),
        "yellowgreen" => Color::rgba8(0x9a, 0xcd, 0x32, 1.),
        _ => return None,
    })
}

/// A gradient's color stop, or a color hint between two of them.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    /// None: a hint, the point where its neighbours mix evenly
    pub color: Option<Color>,
    /// where along the gradient line, when given: a percentage or a length
    pub pos: Option<Len>,
}

/// How far a radial gradient reaches.
#[derive(Clone, Debug, PartialEq)]
pub enum RadialSize {
    ClosestSide,
    ClosestCorner,
    FarthestSide,
    FarthestCorner,
    /// a circle's radius, or an ellipse's two
    Explicit(Len, Option<Len>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Image {
    /// angle in degrees, CSS convention (0 = to top, 90 = to right)
    /// `corner`: `to <x> <y>` as (right, bottom), whose angle depends on the box
    Linear {
        angle: f32,
        stops: Vec<Stop>,
        repeating: bool,
        corner: Option<(bool, bool)>,
    },
    /// ellipse at `at`; `circle` when true
    Radial {
        at: (Len, Len),
        circle: bool,
        size: RadialSize,
        stops: Vec<Stop>,
        repeating: bool,
    },
    /// around `at` from `from` degrees (0 = the top), clockwise; stops as percentages of a
    /// turn
    Conic {
        from: f32,
        at: (Len, Len),
        stops: Vec<Stop>,
        repeating: bool,
    },
    Url(String),
}

/// A gradient's `in <space> [<hue> hue]` (CSS Images 4): stripped from its first
/// argument, which may also hold the direction or shape. ("", "") for sRGB.
fn interpolation(first: &str) -> (String, (String, String)) {
    let toks: Vec<&str> = first.split_whitespace().collect();
    let Some(i) = toks.iter().position(|t| *t == "in") else {
        return (first.to_string(), (String::new(), String::new()));
    };
    let space = toks.get(i + 1).copied().unwrap_or("").to_string();
    let (hue, used) = match (toks.get(i + 2), toks.get(i + 3)) {
        (Some(h), Some(&"hue")) => (h.to_string(), 4),
        _ => (String::new(), 2),
    };
    let rest: Vec<&str> = toks[..i]
        .iter()
        .chain(toks[(i + used).min(toks.len())..].iter())
        .copied()
        .collect();
    (rest.join(" "), (space, hue))
}

/// Stops interpolated in another color space, approximated for the sRGB painter with
/// stops in between: positions resolved first (CSS Images 3 §3.5.3, as linear
/// combinations of percentages and lengths), then 16 steps between each pair.
fn stops_in_space(stops: Vec<Stop>, space: &str, hue: &str) -> Vec<Stop> {
    if space.is_empty() || space == "srgb" || stops.len() < 2 {
        return stops;
    }
    // hints keep the sRGB mix
    let Some(colors) = stops
        .iter()
        .map(|s| s.color)
        .collect::<Option<Vec<Color>>>()
    else {
        return stops;
    };
    let as_calc = |l: Len| match l {
        Len::Pct(p) => (p, 0.),
        Len::Px(v) => (0., v),
        Len::Calc(p, v) => (p, v),
        Len::Auto | Len::Size(_) => (0., 0.),
    };
    let n = stops.len();
    let mut pos: Vec<Option<(f32, f32)>> = stops.iter().map(|s| s.pos.map(as_calc)).collect();
    if pos[0].is_none() {
        pos[0] = Some((0., 0.));
    }
    if pos[n - 1].is_none() {
        pos[n - 1] = Some((100., 0.));
    }
    let mut i = 0;
    while i < n {
        if pos[i].is_none() {
            let a = i - 1;
            let b = (i..n).find(|&k| pos[k].is_some()).unwrap();
            let (pa, pb) = (pos[a].unwrap(), pos[b].unwrap());
            for (k, p) in pos.iter_mut().enumerate().take(b).skip(i) {
                let t = (k - a) as f32 / (b - a) as f32;
                *p = Some((pa.0 + (pb.0 - pa.0) * t, pa.1 + (pb.1 - pa.1) * t));
            }
            i = b;
        }
        i += 1;
    }
    let len = |p: (f32, f32)| {
        if p.1 == 0. {
            Len::Pct(p.0)
        } else if p.0 == 0. {
            Len::Px(p.1)
        } else {
            Len::Calc(p.0, p.1)
        }
    };
    let mut out = Vec::new();
    for k in 0..n {
        let p = pos[k].unwrap();
        out.push(Stop {
            color: Some(colors[k]),
            pos: Some(len(p)),
        });
        if k + 1 < n {
            let q = pos[k + 1].unwrap();
            for step in 1..16 {
                let t = step as f32 / 16.;
                out.push(Stop {
                    color: Some(mix_in(&colors[k], &colors[k + 1], t, space, hue)),
                    pos: Some(len((p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t))),
                });
            }
        }
    }
    out
}

/// The color stops and hints of a gradient; `angles`: a conic one's, whose positions come out
/// as percentages of a turn.
fn parse_stops(
    parts: &[String],
    angles: bool,
    font_size: f32,
    color: impl Fn(&str) -> Option<Color>,
) -> Option<Vec<Stop>> {
    let place = |t: &str| {
        if angles && let Some(a) = angle(t) {
            return Some(Len::Pct((a / 3.6) as f32));
        }
        let t = if angles { &degrees_as_px(t) } else { t };
        match parse_len(t, font_size)? {
            Len::Px(_) if angles => None,
            Len::Calc(p, degrees) if angles => Some(Len::Pct(p + degrees / 3.6)),
            l @ (Len::Px(_) | Len::Pct(_) | Len::Calc(..)) => Some(l),
            Len::Auto | Len::Size(_) => None,
        }
    };
    let mut stops: Vec<Stop> = Vec::new();
    for p in parts {
        let toks = tokens(p);
        let (color, at) = match color(toks.first()?) {
            Some(c) => (Some(c), &toks[1..]),
            None => (None, &toks[..]),
        };
        let at: Vec<Len> = at.iter().map(|t| place(t)).collect::<Option<_>>()?;
        match (color, &at[..]) {
            (Some(_), []) => stops.push(Stop { color, pos: None }),
            (Some(_), [_] | [_, _]) => {
                stops.extend(at.iter().map(|&l| Stop {
                    color,
                    pos: Some(l),
                }));
            }
            // a hint sits between two colors
            (None, [l]) if stops.last().is_some_and(|s| s.color.is_some()) => stops.push(Stop {
                color,
                pos: Some(*l),
            }),
            _ => return None,
        }
    }
    (stops.len() >= 2 && stops.last()?.color.is_some()).then_some(stops)
}

/// A linear gradient's angle, or the corner it runs to as (right, bottom).
fn linear_direction(s: &str) -> Option<(f32, Option<(bool, bool)>)> {
    if s.is_empty() {
        return Some((180., None));
    }
    let Some(to) = s.strip_prefix("to ") else {
        return Some((angle(s)? as f32, None));
    };
    let (mut right, mut bottom) = (None, None);
    for t in to.split_whitespace() {
        let (axis, end) = match t {
            "left" => (&mut right, false),
            "right" => (&mut right, true),
            "top" => (&mut bottom, false),
            "bottom" => (&mut bottom, true),
            _ => return None,
        };
        if axis.replace(end).is_some() {
            return None;
        }
    }
    match (right, bottom) {
        (Some(r), Some(b)) => Some((0., Some((r, b)))),
        (Some(r), None) => Some((if r { 90. } else { 270. }, None)),
        (None, Some(b)) => Some((if b { 180. } else { 0. }, None)),
        (None, None) => None,
    }
}

const CENTER: (Len, Len) = (Len::Pct(50.), Len::Pct(50.));

/// A radial gradient's `[<shape> || <size>]? [at <position>]?`.
fn radial_shape(s: &str, font_size: f32) -> Option<(bool, RadialSize, (Len, Len))> {
    let toks = tokens(s);
    let at = toks.iter().position(|t| t == "at").unwrap_or(toks.len());
    let center = match toks.get(at + 1..) {
        Some(p) => parse_position_len(&p.join(" "), font_size)?,
        None => CENTER,
    };
    let (mut circle, mut size, mut radii) = (None, None, Vec::new());
    for t in &toks[..at] {
        let named = match t.as_str() {
            "circle" | "ellipse" => {
                if circle.replace(t == "circle").is_some() {
                    return None;
                }
                continue;
            }
            "closest-side" => RadialSize::ClosestSide,
            "closest-corner" => RadialSize::ClosestCorner,
            "farthest-side" => RadialSize::FarthestSide,
            "farthest-corner" => RadialSize::FarthestCorner,
            _ => {
                radii.push(parse_len(t, font_size)?);
                continue;
            }
        };
        if size.replace(named).is_some() {
            return None;
        }
    }
    let size = match (size, &radii[..], circle) {
        (size, [], _) => size.unwrap_or(RadialSize::FarthestCorner),
        (None, [r], None | Some(true)) => {
            circle = Some(true);
            RadialSize::Explicit(*r, None)
        }
        (None, [x, y], None | Some(false)) => RadialSize::Explicit(*x, Some(*y)),
        _ => return None,
    };
    Some((circle.unwrap_or(false), size, center))
}

/// A conic gradient's `[from <angle>]? [at <position>]?`.
fn conic_shape(s: &str, font_size: f32) -> Option<(f32, (Len, Len))> {
    let toks = tokens(s);
    let (from, rest) = match &toks[..] {
        [f, a, rest @ ..] if f == "from" => (angle(a)? as f32, rest),
        rest => (0., rest),
    };
    let at = match rest {
        [] => CENTER,
        [a, p @ ..] if a == "at" => parse_position_len(&p.join(" "), font_size)?,
        _ => return None,
    };
    Some((from, at))
}

/// A CSS `<image>`: `url()` or a gradient. `current` is the element's color.
pub fn parse_image(s: &str, font_size: f32, current: Color) -> Option<Image> {
    let (name, inner) = s.trim().strip_suffix(')')?.split_once('(')?;
    let name = name.to_ascii_lowercase();
    if name == "url" {
        let url = inner.trim().trim_matches(|c| c == '"' || c == '\'');
        return Some(Image::Url(url.to_string()));
    }
    let (name, repeating) = match name.strip_prefix("repeating-") {
        Some(n) => (n, true),
        None => (name.as_str(), false),
    };
    if !matches!(
        name,
        "linear-gradient" | "radial-gradient" | "conic-gradient"
    ) {
        return None;
    }
    let color = |t: &str| {
        if t.eq_ignore_ascii_case("currentcolor") {
            Some(current)
        } else {
            parse_color(t)
        }
    };
    let mut parts: Vec<String> = split_top(inner, ',')
        .into_iter()
        .map(|p| p.trim().to_string())
        .collect();
    let (first, (space, hue)) = interpolation(parts.first()?);
    // the first argument says the shape, unless it is a stop already
    let shape = if tokens(&first).first().is_some_and(|t| color(t).is_some()) {
        parts[0] = first;
        String::new()
    } else {
        parts.remove(0);
        first
    };
    let stops = parse_stops(&parts, name == "conic-gradient", font_size, color)?;
    let stops = stops_in_space(stops, &space, &hue);
    Some(match name {
        "linear-gradient" => {
            let (angle, corner) = linear_direction(&shape)?;
            Image::Linear {
                angle,
                stops,
                repeating,
                corner,
            }
        }
        "radial-gradient" => {
            let (circle, size, at) = radial_shape(&shape, font_size)?;
            Image::Radial {
                at,
                circle,
                size,
                stops,
                repeating,
            }
        }
        _ => {
            let (from, at) = conic_shape(&shape, font_size)?;
            Image::Conic {
                from,
                at,
                stops,
                repeating,
            }
        }
    })
}

/// A `<position>` (css-values-4, with the 3- and 4-value `<bg-position>` forms) as
/// offsets from the left and top edges: `right 2px` is calc(100% - 2px), `center` 50%.
/// None for anything else, so the caller can keep its fallback.
pub fn parse_position_len(s: &str, font_size: f32) -> Option<(Len, Len)> {
    #[derive(Clone, Copy, PartialEq)]
    enum T {
        Left,
        Right,
        Top,
        Bottom,
        Center,
        L(Len),
    }
    let toks: Vec<T> = tokens(s)
        .iter()
        .map(|t| match t.as_str() {
            "left" => Some(T::Left),
            "right" => Some(T::Right),
            "top" => Some(T::Top),
            "bottom" => Some(T::Bottom),
            "center" => Some(T::Center),
            _ => match parse_len(t, font_size)? {
                Len::Auto => None,
                l => Some(T::L(l)),
            },
        })
        .collect::<Option<_>>()?;
    // an offset from the far edge
    let from_end = |l: Len| match l {
        Len::Px(v) => Len::Calc(100., -v),
        Len::Pct(p) => Len::Pct(100. - p),
        Len::Calc(p, v) => Len::Calc(100. - p, -v),
        l @ (Len::Auto | Len::Size(_)) => l,
    };
    let kw = |t: T| match t {
        T::Left | T::Top => Some(Len::Pct(0.)),
        T::Right | T::Bottom => Some(Len::Pct(100.)),
        T::Center => Some(Len::Pct(50.)),
        T::L(l) => Some(l),
    };
    let horiz = |t: T| matches!(t, T::Left | T::Right);
    let vert = |t: T| matches!(t, T::Top | T::Bottom);
    match toks.as_slice() {
        [a] => Some(if vert(*a) {
            (Len::Pct(50.), kw(*a)?)
        } else {
            (kw(*a)?, Len::Pct(50.))
        }),
        [a, b] => {
            // keywords may come in either order; a length fixes the order
            let swap = (vert(*a) || horiz(*b)) && !matches!(a, T::L(_)) && !matches!(b, T::L(_));
            let (x, y) = if swap { (*b, *a) } else { (*a, *b) };
            if vert(x) || horiz(y) {
                return None;
            }
            Some((kw(x)?, kw(y)?))
        }
        [_, _, _] | [_, _, _, _] => {
            // keyword-offset pairs: `bottom 1px right 2px`, `right 10px top`, `center left 25%`
            let (mut x, mut y) = (None, None);
            let mut i = 0;
            while i < toks.len() {
                let t = toks[i];
                let off = match toks.get(i + 1) {
                    Some(T::L(l)) if t != T::Center => {
                        i += 1;
                        Some(*l)
                    }
                    _ => None,
                };
                let v = match (t, off) {
                    (T::Left | T::Top, Some(l)) => l,
                    (T::Right | T::Bottom, Some(l)) => from_end(l),
                    (T::L(_), _) => return None,
                    (t, None) => kw(t)?,
                    _ => return None,
                };
                let slot = if horiz(t) {
                    &mut x
                } else if vert(t) {
                    &mut y
                } else if x.is_none() && !toks[i + 1..].iter().any(|&u| horiz(u)) {
                    // center takes the axis the other keyword leaves
                    &mut x
                } else {
                    &mut y
                };
                if slot.is_some() {
                    return None;
                }
                *slot = Some(v);
                i += 1;
            }
            Some((x.unwrap_or(Len::Pct(50.)), y.unwrap_or(Len::Pct(50.))))
        }
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct Shadow {
    pub x: f32,
    pub y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
    pub inset: bool,
}

pub fn parse_shadows(s: &str, font_size: f32) -> Vec<Shadow> {
    if s.trim() == "none" {
        return Vec::new();
    }
    split_top(s, ',')
        .iter()
        .filter_map(|one| {
            let mut lens = Vec::new();
            let mut color = Color::rgba8(0, 0, 0, 1.);
            let mut inset = false;
            for t in tokens(one) {
                if t == "inset" {
                    inset = true;
                } else if let Some(px) = parse_px(&t, font_size) {
                    lens.push(px);
                } else if let Some(c) = parse_color(&t) {
                    color = c;
                }
            }
            (lens.len() >= 2).then(|| Shadow {
                x: lens[0],
                y: lens[1],
                blur: lens.get(2).copied().unwrap_or(0.),
                spread: lens.get(3).copied().unwrap_or(0.),
                color,
                inset,
            })
        })
        .collect()
}

/// The line of a border or an outline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum LineStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
    Double,
    // the carved ones: lit from the top left
    Inset,
    Outset,
    Groove,
    Ridge,
}

impl LineStyle {
    /// border-style and outline-style: `Some(None)` draws nothing, None isn't a style.
    pub fn parse(s: &str) -> Option<Option<LineStyle>> {
        Some(Some(match s {
            "none" | "hidden" => return Some(None),
            "solid" => LineStyle::Solid,
            "groove" => LineStyle::Groove,
            "ridge" => LineStyle::Ridge,
            "inset" => LineStyle::Inset,
            "outset" => LineStyle::Outset,
            "dashed" => LineStyle::Dashed,
            "dotted" => LineStyle::Dotted,
            "double" => LineStyle::Double,
            _ => return None,
        }))
    }

    pub fn css(self) -> &'static str {
        match self {
            LineStyle::Solid => "solid",
            LineStyle::Dashed => "dashed",
            LineStyle::Dotted => "dotted",
            LineStyle::Double => "double",
            LineStyle::Inset => "inset",
            LineStyle::Outset => "outset",
            LineStyle::Groove => "groove",
            LineStyle::Ridge => "ridge",
        }
    }

    /// Whether a side of it covers all of its width.
    pub fn fills(self) -> bool {
        !matches!(
            self,
            LineStyle::Dashed | LineStyle::Dotted | LineStyle::Double
        )
    }

    /// Whether its sides are lighter or darker than its color.
    pub fn is_carved(self) -> bool {
        self.fills() && self != LineStyle::Solid
    }
}

/// Expands a 1-4 value box shorthand (margin, padding, inset) to top, right, bottom, left.
pub fn four<T: Clone>(v: &[T]) -> Option<[T; 4]> {
    Some(match v {
        [a] => [a.clone(), a.clone(), a.clone(), a.clone()],
        [a, b] => [a.clone(), b.clone(), a.clone(), b.clone()],
        [a, b, c] => [a.clone(), b.clone(), c.clone(), b.clone()],
        [a, b, c, d] => [a.clone(), b.clone(), c.clone(), d.clone()],
        _ => return None,
    })
}

thread_local! {
    /// The root element's computed font size: what `rem` means (16px until the root's
    /// style is computed, and for the root's own declarations)
    static ROOT_FONT_SIZE: std::cell::Cell<f32> = const { std::cell::Cell::new(16.) };
}

pub fn root_font_size() -> f32 {
    ROOT_FONT_SIZE.with(|c| c.get())
}

pub fn set_root_font_size(v: f32) {
    ROOT_FONT_SIZE.with(|c| c.set(v));
}

thread_local! {
    /// The device scale factor of the page being rendered on this thread. Layout stays in
    /// CSS px; recording uses it where Chrome's raster depends on the device scale (glyph
    /// sizes, picture shader tiles, image decode sizes), and media queries see it.
    static DSF: std::cell::Cell<f32> = const { std::cell::Cell::new(1.) };
}

/// The device scale factor of the page being rendered on this thread.
pub fn dsf() -> f32 {
    DSF.with(|c| c.get())
}

/// Sets the device scale factor for this thread until the guard drops.
pub fn dsf_scope(s: f32) -> DsfScope {
    DsfScope(DSF.with(|c| c.replace(s)))
}

/// Restores the previous device scale factor when dropped.
pub struct DsfScope(f32);

impl Drop for DsfScope {
    fn drop(&mut self) {
        DSF.with(|c| c.set(self.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn absolute_units_and_zero() {
        assert_eq!(parse_px("1in", 16.), Some(96.));
        assert_eq!(parse_px("2.54cm", 16.), Some(96.));
        assert_eq!(parse_px("1pc", 16.), Some(16.));
        assert_eq!(parse_px("-0", 16.), Some(0.));
        assert_eq!(parse_px("0ex", 16.), Some(0.));
        assert_eq!(parse_px("1ex", 16.), None);
        assert_eq!(parse_px("5", 16.), None);
    }

    #[test]
    fn calc_multiplies_and_divides_lengths_by_numbers() {
        assert_eq!(parse_len("calc(3 * 14px * -1)", 16.), Some(Len::Px(-42.)));
        assert_eq!(parse_len("calc(0 * 14px * -1)", 16.), Some(Len::Px(0.)));
        assert_eq!(
            parse_len("calc(100% / 2 - 4px)", 16.),
            Some(Len::Calc(50., -4.))
        );
        assert_eq!(parse_len("calc(10px + 2em)", 16.), Some(Len::Px(42.)));
        assert_eq!(parse_len("calc(2 * 3)", 16.), None);
        assert_eq!(
            parse_len("calc(25% - 3px + 12.5%*2)", 16.),
            Some(Len::Calc(50., -3.))
        );
        assert_eq!(
            parse_len("calc(25% - 3px + 2*12.5%)", 16.),
            Some(Len::Calc(50., -3.))
        );
        assert_eq!(parse_len("calc(10px/2)", 16.), Some(Len::Px(5.)));
    }

    #[test]
    fn math_functions_nest_and_take_sums() {
        let len = |s: &str| parse_len(s, 16.);
        assert_eq!(len("calc((100% - 20px) / 2)"), Some(Len::Calc(50., -10.)));
        assert_eq!(len("calc((1 - .5) * 100%)"), Some(Len::Calc(50., 0.)));
        assert_eq!(len("calc(2 * (3px + (1em - 4px)))"), Some(Len::Px(30.)));
        assert_eq!(len("calc(calc(2px * 3) - 1px)"), Some(Len::Px(5.)));
        assert_eq!(len("calc(10px - (4px - 1px) - 2px)"), Some(Len::Px(5.)));
        assert_eq!(len("clamp(1rem, 8px + 1em, 3rem)"), Some(Len::Px(24.)));
        assert_eq!(len("clamp(20px, 8px, 30px)"), Some(Len::Px(20.)));
        assert_eq!(len("max(10px, calc(4px * 3), 1px)"), Some(Len::Px(12.)));
        assert_eq!(len("calc(infinity * 1px)"), Some(Len::Px(33554428.)));
        // not a length, or not one yet
        for bad in [
            "calc(2 + 3)",
            "calc(1px + 1)",
            "calc(2px * 3px)",
            "calc(1px / 0)",
            "calc(1px +)",
            "calc()",
            "min(100%, 640px)",
            "calc(1px) solid (2px)",
        ] {
            assert_eq!(len(bad), None, "{bad}");
        }
    }

    #[test]
    fn numbers_may_be_math_functions() {
        assert_eq!(parse_number("calc(.5 + .25)"), Some(0.75));
        assert_eq!(parse_number("clamp(0, 4, 1)"), Some(1.));
        assert_eq!(parse_number("calc(1px * 2)"), None);
        assert_eq!(parse_integer("calc(9 + 1)"), Some(10));
        assert_eq!(parse_integer("calc(-1 * 2.5)"), Some(-2));
        assert_eq!(parse_integer("-3"), Some(-3));
        assert_eq!(parse_integer("1.5"), None);
    }

    #[test]
    fn positions_as_offsets_from_left_and_top() {
        let p = |s: &str| parse_position_len(s, 16.);
        assert_eq!(p("center"), Some((Len::Pct(50.), Len::Pct(50.))));
        assert_eq!(p("top"), Some((Len::Pct(50.), Len::Pct(0.))));
        assert_eq!(p("10px 1em"), Some((Len::Px(10.), Len::Px(16.))));
        assert_eq!(p("top right"), Some((Len::Pct(100.), Len::Pct(0.))));
        assert_eq!(
            p("bottom 1px right 2px"),
            Some((Len::Calc(100., -2.), Len::Calc(100., -1.)))
        );
        assert_eq!(p("top 3px left 50%"), Some((Len::Pct(50.), Len::Px(3.))));
        assert_eq!(p("top 50% right 25%"), Some((Len::Pct(75.), Len::Pct(50.))));
        assert_eq!(p("center right 25%"), Some((Len::Pct(75.), Len::Pct(50.))));
        assert_eq!(
            p("right 10px top"),
            Some((Len::Calc(100., -10.), Len::Pct(0.)))
        );
        assert_eq!(p("left left"), None);
        assert_eq!(p("10px top 5px"), None);
    }
}
