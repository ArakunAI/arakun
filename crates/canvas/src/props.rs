//! The inspector's values: CSS as lienzo computes it, shown short (`16` for `16px`, hex
//! for colors), and what is typed turned back into CSS for an inline style.

/// How a property's value is shown and read back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A length: a bare number means px.
    Px,
    Color,
    /// A plain number (opacity, a font weight).
    Number,
    /// Anything else, as written (a font family).
    Plain,
}

/// The computed value `computed` as the inspector shows it.
pub fn shown(kind: Kind, computed: &str) -> String {
    let v = computed.trim();
    match kind {
        Kind::Px => {
            let lengths: Vec<String> = words(v)
                .into_iter()
                .map(
                    |w| match w.strip_suffix("px").map(|n| n.trim().parse::<f32>()) {
                        Some(Ok(n)) if n.is_finite() => short(n),
                        _ => w.to_string(),
                    },
                )
                .collect();
            collapse(lengths).join(" ")
        }
        // nothing shows through it: the word says so, where #00000000 reads as black
        Kind::Color => match parse_color(v) {
            Some([.., 0]) => "transparent".into(),
            Some(c) => hex(c),
            None => v.to_string(),
        },
        Kind::Number | Kind::Plain => v.to_string(),
    }
}

/// What `typed` sets as the property's inline value: Some("") removes the declaration,
/// None refuses it (it would break out of the declaration).
pub fn css(kind: Kind, typed: &str) -> Option<String> {
    let v = typed.trim().trim_end_matches(';').trim();
    if v.contains([';', '{', '}', '<', '>']) {
        return None;
    }
    if v.is_empty() {
        return Some(String::new());
    }
    Some(match kind {
        // each bare number of a value is px: `8 16` is `8px 16px`
        Kind::Px => {
            let mut out = Vec::new();
            for w in v.split_whitespace() {
                out.push(match w.parse::<f32>() {
                    Ok(n) if n.is_finite() => format!("{}px", num(n)),
                    Ok(_) => return None,
                    Err(_) => w.to_string(),
                });
            }
            out.join(" ")
        }
        Kind::Color => {
            let bare = v.trim_start_matches('#');
            if !v.starts_with('#')
                && matches!(bare.len(), 3 | 4 | 6 | 8)
                && bare.chars().all(|c| c.is_ascii_hexdigit())
            {
                format!("#{bare}")
            } else {
                v.to_string()
            }
        }
        Kind::Number => match v.parse::<f32>() {
            Ok(n) if n.is_finite() => num(n),
            Ok(_) => return None,
            Err(_) => v.to_string(),
        },
        Kind::Plain => v.to_string(),
    })
}

/// How the command line reads a value typed for `prop`: lengths take bare numbers as
/// px, colors take hex without `#`, the rest goes as written.
pub fn kind_of(prop: &str) -> Kind {
    const PX: &[&str] = &[
        "width",
        "height",
        "min-width",
        "min-height",
        "max-width",
        "max-height",
        "top",
        "right",
        "bottom",
        "left",
        "inset",
        "padding",
        "padding-top",
        "padding-right",
        "padding-bottom",
        "padding-left",
        "margin",
        "margin-top",
        "margin-right",
        "margin-bottom",
        "margin-left",
        "gap",
        "row-gap",
        "column-gap",
        "font-size",
        "letter-spacing",
        "word-spacing",
        "text-indent",
        "border-width",
        "border-top-width",
        "border-right-width",
        "border-bottom-width",
        "border-left-width",
        "border-radius",
        "border-top-left-radius",
        "border-top-right-radius",
        "border-bottom-right-radius",
        "border-bottom-left-radius",
        "outline-width",
        "outline-offset",
        "flex-basis",
    ];
    if prop.starts_with("--") {
        Kind::Plain
    } else if PX.contains(&prop) {
        Kind::Px
    } else if prop.ends_with("color") || matches!(prop, "fill" | "stroke") {
        Kind::Color
    } else if matches!(
        prop,
        "opacity"
            | "font-weight"
            | "z-index"
            | "line-height"
            | "flex-grow"
            | "flex-shrink"
            | "order"
    ) {
        Kind::Number
    } else {
        Kind::Plain
    }
}

/// A number without trailing zeros: `16`, `1.5`.
pub fn num(v: f32) -> String {
    let r = (v * 1000.).round() / 1000.;
    if r == r.trunc() {
        format!("{}", r as i64)
    } else {
        format!("{r}")
    }
}

/// A length as the inspector shows it: a tenth of a pixel is as fine as anyone types.
fn short(v: f32) -> String {
    num((v * 10.).round() / 10.)
}

/// Four sides (top, right, bottom, left) as the shortest shorthand that says them,
/// as CSS writes `8px 16px` for `8px 16px 8px 16px`.
pub fn collapse(mut v: Vec<String>) -> Vec<String> {
    if v.len() == 4 && v[1] == v[3] {
        v.pop();
    }
    if v.len() == 3 && v[0] == v[2] {
        v.pop();
    }
    if v.len() == 2 && v[0] == v[1] {
        v.pop();
    }
    v
}

/// A shorthand's four sides (top, right, bottom, left), as CSS expands one to four
/// values.
pub fn sides(shorthand: &str) -> [String; 4] {
    let v = words(shorthand);
    let pick = |i: usize| v.get(i).copied().unwrap_or("0").to_string();
    match v.len() {
        0 => std::array::from_fn(|_| "0".into()),
        1 => std::array::from_fn(|_| pick(0)),
        2 => [pick(0), pick(1), pick(0), pick(1)],
        3 => [pick(0), pick(1), pick(2), pick(1)],
        _ => [pick(0), pick(1), pick(2), pick(3)],
    }
}

/// The space-separated values of `s`, a function's spaces kept: `rgb(0, 0, 0) 1px`.
fn words(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut depth, mut start) = (0i32, None);
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if c.is_whitespace() && depth <= 0 {
            if let Some(st) = start.take() {
                out.push(&s[st..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(st) = start {
        out.push(&s[st..]);
    }
    out
}

/// A CSS color as RGBA bytes: hex (3, 4, 6 or 8 digits), `rgb()`/`rgba()` with commas
/// or spaces, `transparent`, `white` and `black`. None for the rest (names, `var()`).
pub fn parse_color(s: &str) -> Option<[u8; 4]> {
    let s = s.trim().to_ascii_lowercase();
    match s.as_str() {
        "transparent" => return Some([0, 0, 0, 0]),
        "white" => return Some([255, 255, 255, 255]),
        "black" => return Some([0, 0, 0, 255]),
        _ => {}
    }
    if let Some(h) = s.strip_prefix('#') {
        if !h.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let d = |i: usize| u8::from_str_radix(&h[i..i + 1], 16).ok().map(|v| v * 17);
        let dd = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        return match h.len() {
            3 => Some([d(0)?, d(1)?, d(2)?, 255]),
            4 => Some([d(0)?, d(1)?, d(2)?, d(3)?]),
            6 => Some([dd(0)?, dd(2)?, dd(4)?, 255]),
            8 => Some([dd(0)?, dd(2)?, dd(4)?, dd(6)?]),
            _ => None,
        };
    }
    let inner = s
        .strip_prefix("rgba(")
        .or_else(|| s.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<&str> = inner
        .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .collect();
    if !(3..=4).contains(&parts.len()) {
        return None;
    }
    let channel = |p: &str| -> Option<u8> {
        match p.strip_suffix('%') {
            Some(pc) => Some((pc.parse::<f32>().ok()? * 2.55).round().clamp(0., 255.) as u8),
            None => Some(p.parse::<f32>().ok()?.round().clamp(0., 255.) as u8),
        }
    };
    let alpha = match parts.get(3) {
        None => 255,
        Some(p) => match p.strip_suffix('%') {
            Some(pc) => (pc.parse::<f32>().ok()? * 2.55).round().clamp(0., 255.) as u8,
            None => (p.parse::<f32>().ok()? * 255.).round().clamp(0., 255.) as u8,
        },
    };
    Some([
        channel(parts[0])?,
        channel(parts[1])?,
        channel(parts[2])?,
        alpha,
    ])
}

/// `#rrggbb`, or `#rrggbbaa` when not opaque.
pub fn hex(c: [u8; 4]) -> String {
    if c[3] == 255 {
        format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
    } else {
        format!("#{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_show_without_px_and_read_back_with_it() {
        assert_eq!(shown(Kind::Px, "16px"), "16");
        assert_eq!(shown(Kind::Px, "normal"), "normal");
        assert_eq!(shown(Kind::Px, "193.438px"), "193.4");
        assert_eq!(shown(Kind::Px, "12px 12px 12px 12px"), "12");
        assert_eq!(shown(Kind::Px, "8px 16px 8px 16px"), "8 16");
        assert_eq!(shown(Kind::Px, "1px 2px 3px 2px"), "1 2 3");
        assert_eq!(shown(Kind::Px, "1px 2px 3px 4px"), "1 2 3 4");
        assert_eq!(shown(Kind::Px, "0px auto"), "0 auto");
        assert_eq!(css(Kind::Px, "16"), Some("16px".into()));
        assert_eq!(css(Kind::Px, " 1.50 "), Some("1.5px".into()));
        assert_eq!(css(Kind::Px, "2em"), Some("2em".into()));
        assert_eq!(css(Kind::Px, "auto"), Some("auto".into()));
        assert_eq!(css(Kind::Px, ""), Some(String::new()));
        assert_eq!(css(Kind::Px, "1px; color: red"), None);
        assert_eq!(css(Kind::Px, "inf"), None);
        assert_eq!(css(Kind::Px, "8 16"), Some("8px 16px".into()));
        assert_eq!(css(Kind::Px, "0 auto"), Some("0px auto".into()));
    }

    #[test]
    fn colors_show_as_hex_and_take_hex_without_the_hash() {
        assert_eq!(shown(Kind::Color, "rgb(255, 181, 71)"), "#ffb547");
        assert_eq!(shown(Kind::Color, "rgba(0, 0, 0, 0.5)"), "#00000080");
        assert_eq!(shown(Kind::Color, "rgba(0, 0, 0, 0)"), "transparent");
        assert_eq!(css(Kind::Color, "7c5cff"), Some("#7c5cff".into()));
        assert_eq!(css(Kind::Color, "#abc"), Some("#abc".into()));
        assert_eq!(css(Kind::Color, "red"), Some("red".into()));
        assert_eq!(css(Kind::Color, "bad"), Some("#bad".into()));
        assert_eq!(parse_color("#fff"), Some([255, 255, 255, 255]));
        assert_eq!(parse_color("#11223380"), Some([0x11, 0x22, 0x33, 0x80]));
        assert_eq!(parse_color("rgb(10 20 30 / 50%)"), Some([10, 20, 30, 128]));
        assert_eq!(parse_color("rgb(100%, 0%, 0%)"), Some([255, 0, 0, 255]));
        assert_eq!(parse_color("var(--x)"), None);
        assert_eq!(parse_color("#ggg"), None);
    }

    #[test]
    fn shorthands_expand_to_four_sides() {
        assert_eq!(sides("8px"), ["8px", "8px", "8px", "8px"]);
        assert_eq!(sides("8px 16px"), ["8px", "16px", "8px", "16px"]);
        assert_eq!(sides("1px 2px 3px"), ["1px", "2px", "3px", "2px"]);
        assert_eq!(sides("1px 2px 3px 4px"), ["1px", "2px", "3px", "4px"]);
        assert_eq!(sides(""), ["0", "0", "0", "0"]);
        assert_eq!(
            sides("rgb(0, 0, 0) rgb(1, 2, 3)"),
            [
                "rgb(0, 0, 0)",
                "rgb(1, 2, 3)",
                "rgb(0, 0, 0)",
                "rgb(1, 2, 3)"
            ]
        );
    }

    #[test]
    fn the_command_line_reads_values_by_property() {
        assert_eq!(kind_of("padding"), Kind::Px);
        assert_eq!(kind_of("color"), Kind::Color);
        assert_eq!(kind_of("border-color"), Kind::Color);
        assert_eq!(kind_of("line-height"), Kind::Number);
        assert_eq!(kind_of("--accent-color"), Kind::Plain);
        assert_eq!(kind_of("background"), Kind::Plain);
    }

    #[test]
    fn numbers_drop_trailing_zeros() {
        assert_eq!(css(Kind::Number, "0.50"), Some("0.5".into()));
        assert_eq!(css(Kind::Number, "700"), Some("700".into()));
        assert_eq!(css(Kind::Number, "50%"), Some("50%".into()));
        assert_eq!(num(1.0), "1");
    }
}
