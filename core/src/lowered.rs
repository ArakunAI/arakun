//! Text in lower case that still knows where it came from.

use std::ops::Range;

/// `s` lower-cased, with a way back from byte ranges of the lower text to
/// ranges of `s`, since some letters change length when lowered.
pub struct Lowered<'a> {
    orig: &'a str,
    pub text: String,
    /// Where in `orig` the letter that made each byte of `text` starts.
    from: Vec<usize>,
}

impl<'a> Lowered<'a> {
    pub fn new(orig: &'a str) -> Self {
        let mut text = String::with_capacity(orig.len());
        let mut from = Vec::with_capacity(orig.len());
        for (at, c) in orig.char_indices() {
            for l in c.to_lowercase() {
                text.push(l);
                from.extend(std::iter::repeat_n(at, l.len_utf8()));
            }
        }
        Lowered { orig, text, from }
    }

    /// The range of `orig` that `r` (in `text`) came from. A range that
    /// starts or ends inside one letter's lower case takes the whole letter.
    pub fn back(&self, r: Range<usize>) -> Range<usize> {
        let start = self.from.get(r.start).copied().unwrap_or(self.orig.len());
        let end = match r.end.checked_sub(1).and_then(|e| self.from.get(e)) {
            Some(&at) if r.end > r.start => {
                at + self.orig[at..].chars().next().map_or(0, char::len_utf8)
            }
            _ => start,
        };
        start..end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lowered_maps_ranges_back() {
        let s = "\u{130}x\u{212A}y";
        let low = Lowered::new(s);
        assert_eq!(low.text, "i\u{307}xky");
        // "x" sits after the three bytes of "i̇", which came from two.
        assert_eq!(low.back(3..4), 2..3);
        // Half of "i̇" still takes the whole "İ".
        assert_eq!(low.back(0..1), 0..2);
        assert_eq!(low.back(4..6), 3..7);
        assert_eq!(low.back(6..6), 7..7);
    }
}
