//! The boxes inside a date or time field (Blink's DateTimeEditElement and its picker
//! indicator), with the formats and texts of Chromium's en-US interface.

use super::*;
use crate::style::DatePart;

/// Whether an `<input>` of type `t` holds date or time fields.
pub fn is_temporal(t: &str) -> bool {
    matches!(t, "date" | "time" | "month" | "week" | "datetime-local")
}

/// A piece of the edit: a field, or the text between two.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub field: Option<DatePart>,
    pub text: String,
    /// the other texts the piece makes room for
    pub room: Vec<String>,
}

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// The last year a date may have (DateComponents::MaximumYear).
const LAST_YEAR: u32 = 275_760;

/// The numbers of `v` when it has the digits and separators of `shape`, where `0` is a
/// digit; the year alone may have more digits.
fn numbers(v: &str, shape: &str) -> Option<Vec<u32>> {
    let extra = v.len().checked_sub(shape.len())?;
    let year = v.bytes().take_while(u8::is_ascii_digit).count();
    if extra > 0 && !(shape.starts_with("0000") && year == 4 + extra) {
        return None;
    }
    let same = v.bytes().skip(extra).zip(shape.bytes()).all(|(a, b)| {
        if b == b'0' {
            a.is_ascii_digit()
        } else {
            a == b
        }
    });
    if !same || !v.is_ascii() {
        return None;
    }
    v.split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .map(|p| p.parse().ok())
        .collect()
}

fn days_in(year: u32, month: u32) -> u32 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// `[year, month, day]`
fn date(v: &str) -> Option<Vec<u32>> {
    let n = numbers(v, "0000-00-00")?;
    let ok = (1..=LAST_YEAR).contains(&n[0])
        && (1..=12).contains(&n[1])
        && (1..=days_in(n[0], n[1])).contains(&n[2]);
    ok.then_some(n)
}

/// `[hour, minute, second, millisecond]`
fn time(v: &str) -> Option<Vec<u32>> {
    let (v, ms) = match v.split_once('.') {
        Some((v, f)) if (1..=3).contains(&f.len()) && v.len() == 8 => {
            (v, format!("{f:0<3}").parse().ok()?)
        }
        Some(_) => return None,
        None => (v, 0),
    };
    let mut n = numbers(v, "00:00:00").or_else(|| numbers(v, "00:00"))?;
    n.resize(3, 0);
    n.push(ms);
    (n[0] < 24 && n[1] < 60 && n[2] < 60).then_some(n)
}

/// The pieces of a field of type `t` (DateTimeEditBuilder on the locale's formats).
pub fn pieces(t: &str, value: &str, max: Option<&str>, step: Option<&str>) -> Vec<Piece> {
    use DatePart::*;
    let mut out: Vec<Piece> = Vec::new();
    let text = |s: &str| Piece {
        field: None,
        text: s.into(),
        room: Vec::new(),
    };
    let field = |part, v: Option<String>, empty: &str, room: Vec<String>| Piece {
        field: Some(part),
        text: v.unwrap_or_else(|| empty.into()),
        room: room.into_iter().chain([empty.to_string()]).collect(),
    };
    let two = |part, v: Option<u32>, empty: &str, most: u32| {
        field(
            part,
            v.map(|v| format!("{v:02}")),
            empty,
            vec![most.to_string()],
        )
    };
    let last = max
        .and_then(|m| {
            match t {
                "date" => date(m),
                "month" => numbers(m, "0000-00"),
                "week" => numbers(m, "0000-W00"),
                "datetime-local" => date(m.split(['T', ' ']).next()?),
                _ => None,
            }?
            .first()
            .copied()
        })
        .unwrap_or(LAST_YEAR);
    let year = |v: Option<u32>, empty: &str| {
        field(
            Year,
            v.map(|v| format!("{v:04}")),
            empty,
            vec![format!("{last:04}")],
        )
    };
    let (day, clock) = match t {
        "date" => (date(value), None),
        "time" => (None, time(value)),
        "datetime-local" => match value.split_once(['T', ' ']) {
            Some((d, c)) => match (date(d), time(c)) {
                (Some(d), Some(c)) => (Some(d), Some(c)),
                _ => (None, None),
            },
            None => (None, None),
        },
        _ => (None, None),
    };
    match t {
        "month" => {
            let v = numbers(value, "0000-00").filter(|n| (1..=12).contains(&n[1]));
            let name = v.as_ref().map(|n| MONTHS[n[1] as usize - 1].to_string());
            let room = MONTHS.iter().map(|m| m.to_string()).collect();
            out.push(field(Month, name, "---------", room));
            out.push(text(" "));
            out.push(year(v.map(|n| n[0]), "----"));
        }
        "week" => {
            let v = numbers(value, "0000-W00").filter(|n| (1..=53).contains(&n[1]));
            out.push(text("Week "));
            out.push(two(Week, v.as_ref().map(|n| n[1]), "--", 53));
            out.push(text(", "));
            out.push(year(v.map(|n| n[0]), "----"));
        }
        _ => {}
    }
    if matches!(t, "date" | "datetime-local") {
        let at = |i: usize| day.as_ref().map(|d| d[i]);
        out.push(two(Month, at(1), "mm", 12));
        out.push(text("/"));
        out.push(two(Day, at(2), "dd", 31));
        out.push(text("/"));
        out.push(year(at(0), "yyyy"));
    }
    if t == "datetime-local" {
        out.push(text(", "));
    }
    if matches!(t, "time" | "datetime-local") {
        let at = |i: usize| clock.as_ref().map(|c| c[i]);
        // seconds show when the value or the step has some
        let step = step.and_then(|s| s.trim().parse::<f64>().ok());
        let step = step.filter(|s| *s > 0.).unwrap_or(60.);
        let ms = at(3).is_some_and(|v| v > 0) || step % 1. != 0.;
        let seconds = ms || at(2).is_some_and(|v| v > 0) || step % 60. != 0.;
        out.push(two(Hour, at(0).map(|h| (h + 11) % 12 + 1), "--", 12));
        out.push(text(":"));
        out.push(two(Minute, at(1), "--", 59));
        if seconds {
            out.push(text(":"));
            out.push(two(Second, at(2), "--", 59));
        }
        if ms {
            out.push(text("."));
            let v = at(3).map(|v| format!("{v:03}"));
            out.push(field(Millisecond, v, "---", vec!["999".into()]));
        }
        // ICU's patterns have a narrow no-break space here
        out.push(text("\u{202f}"));
        let half = at(0).map(|h| if h < 12 { "AM" } else { "PM" }.to_string());
        out.push(field(AmPm, half, "--", vec!["AM".into(), "PM".into()]));
    }
    out
}

impl<'a> Builder<'a> {
    /// What an `<input>` of date type `t` holds: a flex row (its box is returned) with the
    /// fields and the picker's icon (input_multiple_fields.css).
    pub(super) fn date_fields(
        &mut self,
        el: &ElementRef<'a>,
        t: &str,
        style: &Computed,
        idx: usize,
        host: usize,
    ) -> usize {
        let e = el.value();
        let parts = pieces(
            t,
            e.attr("value").unwrap_or(""),
            e.attr("max"),
            e.attr("step"),
        );
        let mut row = style.inherit();
        row.display = Display::Flex;
        row.align_items = Some("center".into());
        let row = self.push(Rc::new(row), Kind::Element, None, Some(host));

        let mut kids = Vec::new();
        let mut room = Some(parts.clone().into());
        if let Some(edit) = self.date_box(el, Pseudo::DateEdit, idx, row, |s| {
            s.field_room = room.take();
        }) {
            kids.push(edit);
            if let Some(wrap) = self.date_box(el, Pseudo::DateWrap, idx, edit, |_| {}) {
                let mut inner = Vec::new();
                for p in parts {
                    let pseudo = p.field.map_or(Pseudo::DateText, Pseudo::DateField);
                    let Some(b) = self.date_box(el, pseudo, idx, wrap, |_| {}) else {
                        continue;
                    };
                    let text = Rc::new(self.tree.boxes[b].style.inherit_text());
                    let t = self.push(text, Kind::Text(p.text), None, Some(b));
                    self.tree.boxes[b].children = vec![t];
                    inner.push(b);
                }
                self.tree.boxes[wrap].children = self.arrange(wrap, inner);
                self.tree.boxes[edit].children = self.arrange(edit, vec![wrap]);
            }
        }
        kids.extend(self.date_box(el, Pseudo::Picker, idx, row, |_| {}));
        self.tree.boxes[row].children = kids;
        row
    }

    /// The box of a date field's pseudo-element `pseudo` in `parent`, if it has one.
    fn date_box(
        &mut self,
        el: &ElementRef<'a>,
        pseudo: Pseudo,
        idx: usize,
        parent: usize,
        with: impl FnOnce(&mut Computed),
    ) -> Option<usize> {
        let around = self.tree.boxes[parent].style.clone();
        let mut s = style::compute(self.sheet, el, pseudo, &around);
        if s.display == Display::None {
            return None;
        }
        with(&mut s);
        let item = around.display.is_flex() || around.display.is_grid();
        if item && let Some(d) = blockify(&s) {
            s.display = d;
        }
        let b = self.push(
            fix_float(Rc::new(s), item),
            Kind::Element,
            None,
            Some(parent),
        );
        self.origin.insert(b, (idx, pseudo));
        Some(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(t: &str, value: &str, step: Option<&str>) -> String {
        let parts = pieces(t, value, None, step);
        parts
            .into_iter()
            .map(|p| p.text.replace('\u{202f}', " "))
            .collect()
    }

    #[test]
    fn date_fields_read_like_chromium() {
        for (t, value, want) in [
            ("date", "", "mm/dd/yyyy"),
            ("date", "2026-03-04", "03/04/2026"),
            ("date", "2026-02-30", "mm/dd/yyyy"),
            ("time", "", "--:-- --"),
            ("time", "00:07", "12:07 AM"),
            ("time", "14:05:09", "02:05:09 PM"),
            ("time", "14:05:09.5", "02:05:09.500 PM"),
            ("month", "2026-05", "May 2026"),
            ("month", "", "--------- ----"),
            ("week", "2026-W09", "Week 09, 2026"),
            ("datetime-local", "2026-03-04T12:30", "03/04/2026, 12:30 PM"),
            ("datetime-local", "2026-03-04", "mm/dd/yyyy, --:-- --"),
        ] {
            assert_eq!(shown(t, value, None), want, "{t} {value}");
        }
        assert_eq!(shown("time", "09:30", Some("1")), "09:30:00 AM");
    }

    #[test]
    fn the_year_makes_room_for_the_last_one_allowed() {
        let year = |max| pieces("date", "", max, None).pop().map(|p| p.room);
        let room = |y: &str| Some(vec![y.to_string(), "yyyy".to_string()]);
        assert_eq!(year(None), room("275760"));
        assert_eq!(year(Some("2030-01-01")), room("2030"));
    }
}
