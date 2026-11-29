//! Parsing of the CSS values lienzo's dialect allows: lengths, colors, gradients,
//! shadows. Anything outside the dialect parses to `None` and the declaration is dropped.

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

    pub fn to_skia(self) -> tiny_skia::Color {
        tiny_skia::Color::from_rgba(
            self.r.clamp(0., 1.),
            self.g.clamp(0., 1.),
            self.b.clamp(0., 1.),
            self.a.clamp(0., 1.),
        )
        .unwrap_or(tiny_skia::Color::TRANSPARENT)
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
            Len::Auto => None,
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
    let mut cur = String::new();
    for c in s.chars() {
        match c {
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
    // clamp(min, v, max) = max(min, min(v, max)) of absolute lengths
    if let Some(inner) = s.strip_prefix("clamp(").and_then(|r| r.strip_suffix(')')) {
        let parts = split_top(inner, ',');
        if let [a, b, c] = parts.as_slice() {
            let px = |t: &str| match parse_len(t, font_size)? {
                Len::Px(v) => Some(v),
                _ => None,
            };
            return Some(Len::Px(px(a)?.max(px(b)?.min(px(c)?))));
        }
        return None;
    }
    // max(a, b) / min(a, b) of absolute lengths
    for (f, pick) in [
        ("max(", f32::max as fn(f32, f32) -> f32),
        ("min(", f32::min),
    ] {
        if let Some(inner) = s.strip_prefix(f).and_then(|r| r.strip_suffix(')')) {
            let vals: Option<Vec<f32>> = split_top(inner, ',')
                .iter()
                .map(|t| match parse_len(t, font_size)? {
                    Len::Px(v) => Some(v),
                    _ => None,
                })
                .collect();
            return vals.and_then(|v| v.into_iter().reduce(pick)).map(Len::Px);
        }
    }
    if let Some(inner) = s.strip_prefix("calc(").and_then(|r| r.strip_suffix(')')) {
        let (pct, px) = parse_calc_pct(inner, font_size)?;
        return Some(if pct == 0. {
            Len::Px(px)
        } else {
            Len::Calc(pct, px)
        });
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
    let units = [
        ("px", 1.0),
        ("rem", root_font_size()),
        ("em", font_size),
        ("pt", 4. / 3.),
    ];
    for (u, k) in units {
        if let Some(v) = s.strip_suffix(u) {
            return v.trim().parse::<f32>().ok().map(|v| v * k);
        }
    }
    s.parse::<f32>().ok().filter(|_| false)
}

/// `a% + b - c` with percentage and length terms: (sum of %, sum of px).
fn parse_calc_pct(s: &str, font_size: f32) -> Option<(f32, f32)> {
    let (mut pct, mut px) = (0f32, 0f32);
    let mut sign = 1.;
    // terms split at the top level (min(a, b) is one term); a term is a product of
    // numbers and at most one length (`3 * 14px * -1`, `100% / 2`)
    let parts = split_top(s, ' ');
    let toks: Vec<&str> = parts
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .collect();
    let mut i = 0;
    while i < toks.len() {
        match toks[i] {
            "+" => {
                sign = 1.;
                i += 1;
                continue;
            }
            "-" => {
                sign = -1.;
                i += 1;
                continue;
            }
            _ => {}
        }
        let (mut k, mut len, mut divide) = (1f32, None::<(f32, f32)>, false);
        loop {
            let t = toks[i];
            match t.parse::<f32>() {
                Ok(n) if divide => {
                    if n == 0. {
                        return None;
                    }
                    k /= n;
                }
                Ok(n) => k *= n,
                Err(_) => {
                    if divide || len.is_some() {
                        return None;
                    }
                    len = Some(match parse_len(t, font_size)? {
                        Len::Px(v) => (0., v),
                        Len::Pct(p) => (p, 0.),
                        Len::Calc(p, v) => (p, v),
                        Len::Auto => return None,
                    });
                }
            }
            i += 1;
            match toks.get(i) {
                Some(&"*") | Some(&"/") => {
                    divide = toks[i] == "/";
                    i += 1;
                    if i >= toks.len() {
                        return None;
                    }
                }
                _ => break,
            }
        }
        // a bare number is only a length when it is zero
        let (p, v) = match len {
            Some(l) => l,
            None if k == 0. => (0., 0.),
            None => return None,
        };
        pct += sign * k * p;
        px += sign * k * v;
        sign = 1.;
    }
    Some((pct, px))
}

#[allow(dead_code)]
fn parse_calc(s: &str, font_size: f32) -> Option<f32> {
    // `a + b - c`; terms are lengths
    let mut total = 0.;
    let mut sign = 1.;
    for tok in s.split_whitespace() {
        match tok {
            "+" => sign = 1.,
            "-" => sign = -1.,
            _ => {
                total += sign * parse_px(tok, font_size)?;
                sign = 1.;
            }
        }
    }
    Some(total)
}

pub fn parse_number(s: &str) -> Option<f32> {
    s.trim().parse().ok()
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
    if let Some(hex) = s.strip_prefix('#') {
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

#[derive(Clone, Debug)]
pub struct Stop {
    pub color: Color,
    /// where along the gradient line, when given: a percentage or a length
    pub pos: Option<Len>,
}

#[derive(Clone, Debug)]
pub enum Image {
    /// angle in degrees, CSS convention (0 = to top, 90 = to right)
    /// `corner`: `to <x> <y>` as (right, bottom), whose angle depends on the box
    Linear {
        angle: f32,
        stops: Vec<Stop>,
        repeating: bool,
        corner: Option<(bool, bool)>,
    },
    /// ellipse at `at` (fractions of the box); `circle` when true
    Radial {
        at: (f32, f32),
        circle: bool,
        size: Option<(Len, Len)>,
        stops: Vec<Stop>,
    },
    Url(String),
}

fn parse_stops(parts: &[String]) -> Option<Vec<Stop>> {
    let mut stops = Vec::new();
    for p in parts {
        let toks = tokens(p);
        let color = parse_color(toks.first()?)?;
        let positions: Vec<Option<Len>> = toks[1..].iter().map(|t| parse_len(t, 16.)).collect();
        if positions.is_empty() {
            stops.push(Stop { color, pos: None });
        }
        for pos in positions {
            stops.push(Stop { color, pos });
        }
    }
    (stops.len() >= 2).then_some(stops)
}

pub fn parse_image(s: &str) -> Option<Image> {
    let s = s.trim();
    if let Some(inner) = s.strip_prefix("url(").and_then(|r| r.strip_suffix(')')) {
        return Some(Image::Url(
            inner
                .trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .to_string(),
        ));
    }
    let (repeating, rest) = match s.strip_prefix("repeating-") {
        Some(r) => (true, r),
        None => (false, s),
    };
    if let Some(inner) = rest
        .strip_prefix("linear-gradient(")
        .and_then(|r| r.strip_suffix(')'))
    {
        let parts: Vec<String> = split_top(inner, ',')
            .into_iter()
            .map(|p| p.trim().to_string())
            .collect();
        let first = parts.first()?;
        let mut corner = None;
        let (angle, stops_from) = if let Some(d) = first.strip_suffix("deg") {
            (d.trim().parse().ok()?, 1)
        } else if let Some(dir) = first.strip_prefix("to ") {
            let a = match dir.trim() {
                "top" => 0.,
                "right" => 90.,
                "bottom" => 180.,
                "left" => 270.,
                "top right" | "right top" => 45.,
                "bottom right" | "right bottom" => 135.,
                "bottom left" | "left bottom" => 225.,
                "top left" | "left top" => 315.,
                _ => 180.,
            };
            if a % 90. != 0. {
                corner = Some((a < 180., a > 90. && a < 270.));
            }
            (a, 1)
        } else {
            (180., 0)
        };
        return Some(Image::Linear {
            angle,
            stops: parse_stops(&parts[stops_from..])?,
            repeating,
            corner,
        });
    }
    if let Some(inner) = rest
        .strip_prefix("radial-gradient(")
        .and_then(|r| r.strip_suffix(')'))
    {
        let parts: Vec<String> = split_top(inner, ',')
            .into_iter()
            .map(|p| p.trim().to_string())
            .collect();
        let first = parts.first()?;
        let starts_with_color = parse_color(tokens(first).first()?).is_some();
        let (mut at, mut circle, mut size) = ((0.5, 0.5), false, None);
        let stops_from = if starts_with_color {
            0
        } else {
            let (shape, pos) = match first.split_once(" at ") {
                Some((a, b)) => (a.trim().to_string(), Some(b.trim().to_string())),
                None if first.starts_with("at ") => (String::new(), Some(first[3..].to_string())),
                None => (first.clone(), None),
            };
            circle = shape.contains("circle");
            let dims: Vec<Len> = tokens(&shape)
                .iter()
                .filter_map(|t| parse_len(t, 16.))
                .collect();
            if dims.len() == 2 {
                size = Some((dims[0], dims[1]));
            } else if dims.len() == 1 {
                size = Some((dims[0], dims[0]));
                circle = true;
            }
            if let Some(pos) = pos {
                at = parse_position(&pos);
            }
            1
        };
        return Some(Image::Radial {
            at,
            circle,
            size,
            stops: parse_stops(&parts[stops_from..])?,
        });
    }
    None
}

/// `background-position`-like keywords and percentages, as fractions of the box.
pub fn parse_position(s: &str) -> (f32, f32) {
    let toks = tokens(s);
    let frac = |t: &str, horizontal: bool| -> Option<f32> {
        Some(match t {
            "left" | "top" => 0.,
            "right" | "bottom" => 1.,
            "center" => 0.5,
            // a zero length is 0% whatever the box
            "0" | "0px" => 0.,
            _ => {
                let _ = horizontal;
                t.strip_suffix('%')?.parse::<f32>().ok()? / 100.
            }
        })
    };
    match toks.as_slice() {
        [a] => match a.as_str() {
            "top" | "bottom" => (0.5, frac(a, false).unwrap_or(0.5)),
            _ => (frac(a, true).unwrap_or(0.5), 0.5),
        },
        [a, b, ..] => {
            // keywords may come in either order
            let (h, v) = if matches!(a.as_str(), "top" | "bottom")
                || matches!(b.as_str(), "left" | "right")
            {
                (b, a)
            } else {
                (a, b)
            };
            (frac(h, true).unwrap_or(0.5), frac(v, false).unwrap_or(0.5))
        }
        _ => (0.5, 0.5),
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
    fn calc_multiplies_and_divides_lengths_by_numbers() {
        assert_eq!(parse_len("calc(3 * 14px * -1)", 16.), Some(Len::Px(-42.)));
        assert_eq!(parse_len("calc(0 * 14px * -1)", 16.), Some(Len::Px(0.)));
        assert_eq!(
            parse_len("calc(100% / 2 - 4px)", 16.),
            Some(Len::Calc(50., -4.))
        );
        assert_eq!(parse_len("calc(10px + 2em)", 16.), Some(Len::Px(42.)));
        assert_eq!(parse_len("calc(2 * 3)", 16.), None);
    }
}
