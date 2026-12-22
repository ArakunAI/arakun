//! What marks a list item (`list-style-type`) and how counters are written
//! (CSS Counter Styles 3, the styles pages use).

use std::sync::Arc;

/// The elements that number the items in them (IsListOwner).
pub fn is_list(tag: &str) -> bool {
    matches!(tag, "ol" | "ul" | "menu" | "dir")
}

/// A marker that is drawn as a shape, not written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Symbol {
    Disc,
    Circle,
    Square,
    /// a <summary>'s triangle, for open and closed details
    Open,
    Closed,
}

/// A counter style written with characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Counter {
    Decimal,
    LeadingZero,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
    LowerGreek,
}

/// `list-style-type`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ListStyle {
    None,
    Symbol(Symbol),
    Counter(Counter),
    Text(Arc<str>),
}

impl ListStyle {
    /// `none`, a string or a counter style's name. A name nothing defines counts in
    /// decimal, as the specification asks.
    pub fn parse(v: &str) -> Option<ListStyle> {
        let v = v.trim();
        if let Some(q) = v.chars().next().filter(|c| matches!(c, '"' | '\'')) {
            let end = crate::layout2::tree::closing_quote(&v[1..], q)?;
            let text = crate::layout2::tree::unescape(&v[1..1 + end]);
            return (end + 2 == v.len()).then(|| ListStyle::Text(text.into()));
        }
        Some(match v.to_ascii_lowercase().as_str() {
            "none" => ListStyle::None,
            "disc" => ListStyle::Symbol(Symbol::Disc),
            "circle" => ListStyle::Symbol(Symbol::Circle),
            "square" => ListStyle::Symbol(Symbol::Square),
            "disclosure-open" => ListStyle::Symbol(Symbol::Open),
            "disclosure-closed" => ListStyle::Symbol(Symbol::Closed),
            "decimal-leading-zero" => ListStyle::Counter(Counter::LeadingZero),
            "lower-alpha" | "lower-latin" => ListStyle::Counter(Counter::LowerAlpha),
            "upper-alpha" | "upper-latin" => ListStyle::Counter(Counter::UpperAlpha),
            "lower-roman" => ListStyle::Counter(Counter::LowerRoman),
            "upper-roman" => ListStyle::Counter(Counter::UpperRoman),
            "lower-greek" => ListStyle::Counter(Counter::LowerGreek),
            name if name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '-')
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_')) =>
            {
                ListStyle::Counter(Counter::Decimal)
            }
            _ => return None,
        })
    }

    /// The text `counter()` generates for `n`.
    pub fn counter_text(&self, n: i32) -> String {
        match self {
            ListStyle::None => String::new(),
            ListStyle::Text(t) => t.to_string(),
            ListStyle::Counter(c) => c.text(n),
            ListStyle::Symbol(s) => match s {
                Symbol::Disc => "\u{2022}",
                Symbol::Circle => "\u{25e6}",
                Symbol::Square => "\u{25aa}",
                Symbol::Open => "\u{25be}",
                Symbol::Closed => "\u{25b8}",
            }
            .into(),
        }
    }

    /// The text of item `n`'s marker, `None` for a marker that is drawn or absent.
    pub fn marker_text(&self, n: i32) -> Option<String> {
        match self {
            ListStyle::Text(t) => Some(t.to_string()),
            ListStyle::Counter(c) => Some(format!("{}. ", c.text(n))),
            ListStyle::None | ListStyle::Symbol(_) => None,
        }
    }
}

impl Counter {
    /// `n` in this style; in decimal when the style has no way to write it.
    pub fn text(self, n: i32) -> String {
        let special = match self {
            Counter::Decimal => None,
            Counter::LeadingZero => Some(if n < 0 {
                format!("-{:02}", n.unsigned_abs())
            } else {
                format!("{n:02}")
            }),
            Counter::LowerAlpha => alphabetic(n, 'a'..='z'),
            Counter::UpperAlpha => alphabetic(n, 'A'..='Z'),
            // the final sigma is not one of the numerals
            Counter::LowerGreek => alphabetic(n, ('α'..='ω').filter(|c| *c != 'ς')),
            Counter::LowerRoman => roman(n).map(|s| s.to_lowercase()),
            Counter::UpperRoman => roman(n),
        };
        special.unwrap_or_else(|| n.to_string())
    }
}

/// a … z, aa, ab …: bijective base-n digits.
fn alphabetic(n: i32, digits: impl IntoIterator<Item = char>) -> Option<String> {
    let digits: Vec<char> = digits.into_iter().collect();
    let mut n = u32::try_from(n).ok().filter(|n| *n > 0)?;
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push(digits[n as usize % digits.len()]);
        n /= digits.len() as u32;
    }
    Some(out.into_iter().rev().collect())
}

fn roman(n: i32) -> Option<String> {
    const NUMERALS: [(i32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut n = Some(n).filter(|n| (1..4000).contains(n))?;
    let mut out = String::new();
    for (value, numeral) in NUMERALS {
        while n >= value {
            out.push_str(numeral);
            n -= value;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_are_written_in_their_style() {
        let text = |style: &str, n: i32| ListStyle::parse(style).unwrap().counter_text(n);
        assert_eq!(text("decimal", -3), "-3");
        assert_eq!(text("decimal-leading-zero", 7), "07");
        assert_eq!(text("decimal-leading-zero", 123), "123");
        assert_eq!(text("lower-alpha", 26), "z");
        assert_eq!(text("lower-alpha", 27), "aa");
        assert_eq!(text("upper-latin", 703), "AAA");
        assert_eq!(text("upper-roman", 1994), "MCMXCIV");
        assert_eq!(text("lower-roman", 4), "iv");
        assert_eq!(text("lower-greek", 18), "σ");
        // out of the style's range, and a style nothing defines
        assert_eq!(text("lower-alpha", 0), "0");
        assert_eq!(text("lower-roman", 4000), "4000");
        assert_eq!(text("my-style", 5), "5");
    }

    #[test]
    fn a_string_marks_every_item_as_written() {
        let s = ListStyle::parse(r#""\2192  ""#).unwrap();
        assert_eq!(s.marker_text(3).as_deref(), Some("\u{2192} "));
        assert_eq!(
            ListStyle::parse("decimal")
                .unwrap()
                .marker_text(3)
                .as_deref(),
            Some("3. ")
        );
        assert_eq!(ListStyle::parse("disc").unwrap().marker_text(3), None);
        assert_eq!(ListStyle::parse("url(a.png)"), None);
    }
}
