//! Lines of inline content as Blink's LayoutNG builds them: inline boxes with rounded
//! font metrics, line-height leading split in LayoutUnits (1/64 px), the line box taking
//! the deepest ascent and descent, items placed one after another.

use crate::text2::{Canvas, Fallback, FontData, Style, draw_run, run_width};

/// Blink's LayoutUnit: a 1/64 px fixed-point length.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Lu(pub i32);

impl Lu {
    pub const fn from_int(v: i32) -> Lu {
        Lu(v * 64)
    }
    /// LayoutUnit(float): truncates toward zero.
    pub fn from_f32(v: f32) -> Lu {
        Lu((v * 64.0) as i32)
    }
    pub fn from_f32_round(v: f32) -> Lu {
        Lu((v * 64.0).round() as i32)
    }
    pub fn from_f32_ceil(v: f32) -> Lu {
        Lu((v * 64.0).ceil() as i32)
    }
    pub fn to_f32(self) -> f32 {
        self.0 as f32 / 64.0
    }
}

impl std::ops::Add for Lu {
    type Output = Lu;
    fn add(self, o: Lu) -> Lu {
        Lu(self.0 + o.0)
    }
}
impl std::ops::Sub for Lu {
    type Output = Lu;
    fn sub(self, o: Lu) -> Lu {
        Lu(self.0 - o.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum LineHeight {
    Normal,
    Factor(f32),
    Px(f32),
}

/// Ascent, descent and line gap as Blink keeps them for a face (SimpleFontData and
/// FontMetrics::AscentDescentWithHacks on Linux with subpixel positioning).
pub fn font_metrics(font: &FontData, weight: f32, size: f32) -> (i32, i32, i32) {
    let (asc_raw, desc_raw, gap_raw) = crate::text2::raw_line_metrics(font, weight, size);
    // Blink's Linux hack that lends the descent a pixel of the ascent does not show in
    // Chrome 156's output (measured): plain rounding
    (
        asc_raw.round() as i32,
        desc_raw.round() as i32,
        gap_raw.round() as i32,
    )
}

/// One inline box's contribution to the line: ascent and descent with its leading.
fn box_height(font: &FontData, weight: f32, size: f32, lh: LineHeight) -> (Lu, Lu) {
    let (a, d, gap) = font_metrics(font, weight, size);
    let line_height = match lh {
        LineHeight::Normal => Lu::from_int(a + d + gap),
        LineHeight::Factor(f) => Lu::from_f32(size * f),
        LineHeight::Px(p) => Lu::from_f32(p),
    };
    let available = line_height - Lu::from_int(a + d);
    // half the leading goes on top, floored to whole pixels; the rest goes below
    let lead_ascent = Lu::from_int((available.0 as f32 / 64.0 / 2.0).floor() as i32);
    let lead_descent = available - lead_ascent;
    (
        Lu::from_int(a) + lead_ascent,
        Lu::from_int(d) + lead_descent,
    )
}

pub struct Item<'a> {
    pub text: String,
    pub style: Style<'a>,
    pub line_height: LineHeight,
}

/// Lays out one line of `items` in a block whose strut is `block`, its top at `top` and
/// its content starting at `left`, and paints it. Returns the line box height.
pub fn paint_line(
    canvas: &mut Canvas,
    items: &[Item],
    block: &Item,
    left: Lu,
    top: Lu,
    fallback: &mut Fallback,
) -> Lu {
    let (mut asc, mut desc) = box_height(
        block.style.font,
        block.style.weight,
        block.style.size,
        block.line_height,
    );
    for it in items {
        let (a, d) = box_height(
            it.style.font,
            it.style.weight,
            it.style.size,
            it.line_height,
        );
        asc = asc.max(a);
        desc = desc.max(d);
    }
    let baseline = (top + asc).to_f32();
    let baseline = (baseline + 0.5).floor();
    let mut x = left;
    for it in items {
        let start = x.to_f32();
        draw_run(canvas, &it.text, &it.style, start, baseline, fallback);
        let w = run_width(&it.text, &it.style, fallback);
        // an item's inline size is its width ceiled to a LayoutUnit
        x = x + Lu::from_f32_ceil(w);
    }
    asc + desc
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// A word with the spaces after it, inside one item.
struct Atom {
    item: usize,
    word: String,
    spaces: String,
    /// a break is allowed after this atom
    can_break: bool,
}

/// Where a line may break inside `text` (after the returned byte offsets): after a run
/// of spaces, and around an em dash.
fn break_after(text: &str) -> Vec<(usize, bool)> {
    let mut out = Vec::new();
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for (k, &(i, c)) in chars.iter().enumerate() {
        let end = i + c.len_utf8();
        let next = chars.get(k + 1).map(|p| p.1);
        let space_run_ends = c == ' ' && next != Some(' ');
        let dash = c == '—' && next != Some(' ') && next.is_some();
        let before_dash = next == Some('—') && c != ' ';
        if space_run_ends || dash || before_dash {
            out.push((end, true));
        }
    }
    out
}

fn atoms(items: &[Item], collapse: bool) -> Vec<Atom> {
    let mut out: Vec<Atom> = Vec::new();
    let mut prev_space = true;
    for (n, it) in items.iter().enumerate() {
        // white-space: normal collapses runs of spaces across items, and drops leading ones
        let mut text = String::new();
        for c in it.text.chars() {
            let c = if collapse && c.is_whitespace() {
                ' '
            } else {
                c
            };
            if collapse && c == ' ' && prev_space {
                continue;
            }
            prev_space = c == ' ';
            text.push(c);
        }
        let mut start = 0;
        let mut cuts = break_after(&text);
        if cuts.last().map(|c| c.0) != Some(text.len()) {
            cuts.push((text.len(), false));
        }
        for (end, can_break) in cuts {
            if end <= start {
                continue;
            }
            let piece = &text[start..end];
            let word = piece.trim_end_matches(' ');
            out.push(Atom {
                item: n,
                word: word.to_string(),
                spaces: piece[word.len()..].to_string(),
                can_break,
            });
            start = end;
        }
    }
    out
}

/// The width of a line made of `atoms`, item by item (each item's run ceiled to a
/// LayoutUnit), without the trailing spaces of the last one.
fn line_width(items: &[Item], atoms: &[&Atom], fallback: &mut Fallback) -> Lu {
    let mut total = Lu(0);
    let mut k = 0;
    while k < atoms.len() {
        let item = atoms[k].item;
        let mut text = String::new();
        while k < atoms.len() && atoms[k].item == item {
            text.push_str(&atoms[k].word);
            if k + 1 < atoms.len() {
                text.push_str(&atoms[k].spaces);
            }
            k += 1;
        }
        total = total + Lu::from_f32_ceil(run_width(&text, &items[item].style, fallback));
    }
    total
}

/// Lays out and paints a paragraph of `items` in a block `width` wide. Returns its height.
#[allow(clippy::too_many_arguments)]
pub fn paint_paragraph(
    canvas: &mut Canvas,
    items: &[Item],
    block: &Item,
    left: Lu,
    top: Lu,
    width: Lu,
    align: Align,
    nowrap: bool,
    fallback: &mut Fallback,
) -> Lu {
    let all = atoms(items, true);
    // greedy filling: an atom joins the line while the line still fits
    let mut lines: Vec<Vec<&Atom>> = Vec::new();
    let mut line: Vec<&Atom> = Vec::new();
    for atom in &all {
        line.push(atom);
        let fits = nowrap || line.len() == 1 || line_width(items, &line, fallback) <= width;
        if !fits {
            // break before this atom, at the last allowed break
            let back = line
                .iter()
                .rposition(|a| a.can_break)
                .map(|p| p + 1)
                .unwrap_or(line.len() - 1);
            let back = if back >= line.len() {
                line.len() - 1
            } else {
                back
            };
            let rest: Vec<&Atom> = line.split_off(back);
            lines.push(std::mem::take(&mut line));
            line = rest;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    let mut y = top;
    for line in &lines {
        // the line box: the strut and every item on this line
        let (mut asc, mut desc) = box_height(
            block.style.font,
            block.style.weight,
            block.style.size,
            block.line_height,
        );
        let mut seen: Vec<usize> = line.iter().map(|a| a.item).collect();
        seen.dedup();
        for &i in &seen {
            let it = &items[i];
            let (a, d) = box_height(
                it.style.font,
                it.style.weight,
                it.style.size,
                it.line_height,
            );
            asc = asc.max(a);
            desc = desc.max(d);
        }
        let used = line_width(items, line, fallback);
        let mut x = left
            + match align {
                Align::Left => Lu(0),
                Align::Right => width - used,
                Align::Center => Lu((width - used).0 / 2),
            };
        let baseline = ((y + asc).to_f32() + 0.5).floor();
        let mut k = 0;
        while k < line.len() {
            let item = line[k].item;
            let mut text = String::new();
            while k < line.len() && line[k].item == item {
                text.push_str(&line[k].word);
                if k + 1 < line.len() {
                    text.push_str(&line[k].spaces);
                }
                k += 1;
            }
            let st = &items[item].style;
            draw_run(canvas, &text, st, x.to_f32(), baseline, fallback);
            x = x + Lu::from_f32_ceil(run_width(&text, st, fallback));
        }
        y = y + asc + desc;
    }
    y - top
}
