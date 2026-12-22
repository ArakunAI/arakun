//! Text: the font database, families with fallbacks, rich-text shaping with cosmic-text,
//! and drawing glyphs into a tiny-skia pixmap.

use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use cosmic_text::{
    Align, Attrs, Buffer, Color as CtColor, Family, FontSystem, Metrics, Shaping, Stretch, Style,
    SwashCache, Weight, Wrap,
};

use crate::style::{Computed, LineHeight};
use crate::value::Color;

/// A run of text and the style it carries.
#[derive(Clone)]
pub struct Span {
    pub text: String,
    pub style: Rc<Computed>,
}

pub struct Fonts {
    pub system: FontSystem,
    pub swash: SwashCache,
    /// family name (lowercase) → name as the database knows it
    families: HashMap<String, String>,
    generic: HashMap<&'static str, String>,
    normal_line: HashMap<(String, u16), f32>,
}

fn fc_match(pattern: &str) -> Option<String> {
    let out = std::process::Command::new("fc-match")
        .args(["-f", "%{family[0]}", pattern])
        .output()
        .ok()?;
    let s = String::from_utf8(out.stdout).ok()?;
    (!s.trim().is_empty()).then(|| s.trim().to_string())
}

impl Fonts {
    pub fn new(font_dirs: &[&Path]) -> Fonts {
        let mut db = cosmic_text::fontdb::Database::new();
        db.load_system_fonts();
        for d in font_dirs {
            db.load_fonts_dir(d);
        }
        let mut families = HashMap::new();
        for face in db.faces() {
            for (name, _) in &face.families {
                families
                    .entry(name.to_lowercase())
                    .or_insert_with(|| name.clone());
            }
        }
        // generic families resolve the way Chromium does here: through fontconfig
        let mut generic = HashMap::new();
        for g in [
            "serif",
            "sans-serif",
            "monospace",
            "system-ui",
            "cursive",
            "fantasy",
        ] {
            let pattern = if g == "system-ui" { "sans-serif" } else { g };
            if let Some(f) = fc_match(pattern) {
                generic.insert(g, f);
            }
        }
        let system = FontSystem::new_with_locale_and_db("en-US".into(), db);
        Fonts {
            system,
            swash: SwashCache::new(),
            families,
            generic,
            normal_line: HashMap::new(),
        }
    }

    /// The first family of the list the database has, else the default sans.
    pub fn resolve(&self, list: &[String]) -> String {
        for f in list {
            let lower = f.to_lowercase();
            if let Some(g) = self.generic.get(lower.as_str()) {
                return g.clone();
            }
            if let Some(name) = self.families.get(&lower) {
                return name.clone();
            }
            // "-apple-system", "Segoe UI"… fall through to the next
        }
        self.generic
            .get("serif")
            .cloned()
            .unwrap_or_else(|| "DejaVu Serif".into())
    }

    /// `line-height: normal` for a family: (ascent + descent + gap) / em, as browsers use it.
    fn normal_factor(&mut self, family: &str, weight: u16) -> f32 {
        let key = (family.to_string(), weight);
        if let Some(f) = self.normal_line.get(&key) {
            return *f;
        }
        let query = cosmic_text::fontdb::Query {
            families: &[cosmic_text::fontdb::Family::Name(family)],
            weight: cosmic_text::fontdb::Weight(weight),
            ..Default::default()
        };
        let factor = self
            .system
            .db()
            .query(&query)
            .and_then(|id| self.system.get_font(id, Weight(weight)))
            .map(|font| {
                let m = font.as_swash().metrics(&[]);
                let upem = m.units_per_em as f32;
                ((m.ascent + m.descent + m.leading) / upem).max(0.8)
            })
            .unwrap_or(1.2);
        self.normal_line.insert(key, factor);
        factor
    }

    pub fn line_height(&mut self, style: &Computed) -> f32 {
        match style.line_height {
            Some(LineHeight::Px(p)) => p,
            Some(LineHeight::Factor(f)) => f * style.font_size,
            None | Some(LineHeight::NoGap) => {
                let fam = self.resolve(&style.font_family);
                self.normal_factor(&fam, style.font_weight) * style.font_size
            }
        }
    }
}

fn transform(text: &str, how: &str) -> String {
    match how {
        "uppercase" => text.to_uppercase(),
        "lowercase" => text.to_lowercase(),
        "capitalize" => {
            let mut out = String::with_capacity(text.len());
            let mut start = true;
            for ch in text.chars() {
                if start && ch.is_alphabetic() {
                    out.extend(ch.to_uppercase());
                    start = false;
                } else {
                    out.push(ch);
                    if ch.is_whitespace() {
                        start = true;
                    }
                }
            }
            out
        }
        _ => text.to_string(),
    }
}

/// A shaped paragraph (an inline formatting context), re-laid out per width.
pub struct Paragraph {
    pub buffer: Buffer,
    pub block_style: Rc<Computed>,
    width: Option<f32>,
}

fn to_ct(c: Color) -> CtColor {
    CtColor::rgba(
        (c.r * 255.).round() as u8,
        (c.g * 255.).round() as u8,
        (c.b * 255.).round() as u8,
        (c.a * 255.).round() as u8,
    )
}

impl Paragraph {
    pub fn new(fonts: &mut Fonts, spans: &[Span], block: Rc<Computed>) -> Paragraph {
        let block_lh = fonts.line_height(&block);
        let mut buffer = Buffer::new(&mut fonts.system, Metrics::new(block.font_size, block_lh));
        let wrap = match block.white_space.as_str() {
            "nowrap" | "pre" => Wrap::None,
            _ => Wrap::WordOrGlyph,
        };
        buffer.set_wrap(wrap);
        // resolve families and metrics up front: Attrs borrow the names
        let resolved: Vec<(String, f32)> = spans
            .iter()
            .map(|s| {
                (
                    fonts.resolve(&s.style.font_family),
                    fonts.line_height(&s.style),
                )
            })
            .collect();
        let texts: Vec<String> = spans
            .iter()
            .map(|s| transform(&s.text, &s.style.text_transform))
            .collect();
        // the block's strut: every line is at least as tall as the block's own
        // font and line-height, as in CSS. A zero-width space in the block's style
        // carries it into the first line.
        let strut_family = fonts.resolve(&block.font_family);
        let strut_attrs = Attrs::new()
            .family(Family::Name(&strut_family))
            .weight(Weight(block.font_weight))
            .metrics(Metrics::new(block.font_size, block_lh));
        let mut rich: Vec<(&str, Attrs)> = vec![("\u{200B}", strut_attrs)];
        let rest: Vec<(&str, Attrs)> = spans
            .iter()
            .zip(&resolved)
            .zip(&texts)
            .map(|((s, (family, lh)), text)| {
                let st = &s.style;
                let mut attrs = Attrs::new()
                    .family(Family::Name(family))
                    .weight(Weight(st.font_weight))
                    .style(if st.italic {
                        Style::Italic
                    } else {
                        Style::Normal
                    })
                    .stretch(stretch(st.font_stretch))
                    .color(to_ct(st.color))
                    .metrics(Metrics::new(st.font_size, *lh));
                if st.letter_spacing != 0. {
                    // cosmic-text takes letter spacing in ems
                    attrs = attrs.letter_spacing(st.letter_spacing / st.font_size);
                }
                (text.as_str(), attrs)
            })
            .collect();
        rich.extend(rest);
        let default_attrs = Attrs::new();
        buffer.set_rich_text(rich, &default_attrs, Shaping::Advanced, None);
        let align = match block.text_align.as_str() {
            "center" => Some(Align::Center),
            "right" | "end" => Some(Align::Right),
            "justify" => Some(Align::Justified),
            _ => None,
        };
        for line in buffer.lines.iter_mut() {
            line.set_align(align);
        }
        Paragraph {
            buffer,
            block_style: block,
            width: Some(f32::NAN),
        }
    }

    /// Lays out at `width` (None: no wrapping) and returns (max line width, height).
    pub fn measure(&mut self, fonts: &mut Fonts, width: Option<f32>) -> (f32, f32) {
        if self.width != width {
            self.buffer.set_size(width, None);
            self.buffer.shape_until_scroll(&mut fonts.system, false);
            self.width = width;
        }
        let mut w: f32 = 0.;
        let mut h: f32 = 0.;
        for run in self.buffer.layout_runs() {
            w = w.max(run.line_w);
            h = h.max(run.line_top + run.line_height);
        }
        (w, h)
    }

    /// Draws the laid-out text with its top-left at (x, y).
    pub fn draw(
        &mut self,
        fonts: &mut Fonts,
        pixmap: &mut tiny_skia::Pixmap,
        x: f32,
        y: f32,
        clip: Option<[f32; 4]>,
        alpha: f32,
    ) {
        let pw = pixmap.width() as i32;
        let ph = pixmap.height() as i32;
        let (cx0, cy0, cx1, cy1) = match clip {
            Some([a, b, c, d]) => (a as i32, b as i32, c as i32, d as i32),
            None => (0, 0, pw, ph),
        };
        let data = pixmap.data_mut();
        let ox = x.round() as i32;
        let oy = y.round() as i32;
        let Fonts { system, swash, .. } = fonts;
        self.buffer.draw(
            system,
            swash,
            CtColor::rgb(0, 0, 0),
            |gx, gy, gw, gh, color| {
                let a = color.a() as f32 / 255. * alpha;
                if a <= 0. {
                    return;
                }
                for yy in gy..gy + gh as i32 {
                    for xx in gx..gx + gw as i32 {
                        let px = ox + xx;
                        let py = oy + yy;
                        if px < cx0.max(0)
                            || py < cy0.max(0)
                            || px >= cx1.min(pw)
                            || py >= cy1.min(ph)
                        {
                            continue;
                        }
                        let i = ((py * pw + px) * 4) as usize;
                        // premultiplied source-over
                        let (sr, sg, sb) = (
                            color.r() as f32 * a,
                            color.g() as f32 * a,
                            color.b() as f32 * a,
                        );
                        let inv = 1. - a;
                        data[i] = (sr + data[i] as f32 * inv).round().min(255.) as u8;
                        data[i + 1] = (sg + data[i + 1] as f32 * inv).round().min(255.) as u8;
                        data[i + 2] = (sb + data[i + 2] as f32 * inv).round().min(255.) as u8;
                        data[i + 3] = (a * 255. + data[i + 3] as f32 * inv).round().min(255.) as u8;
                    }
                }
            },
        );
    }
}

fn stretch(pct: f32) -> Stretch {
    match pct as u32 {
        0..=56 => Stretch::UltraCondensed,
        57..=68 => Stretch::ExtraCondensed,
        69..=81 => Stretch::Condensed,
        82..=93 => Stretch::SemiCondensed,
        94..=106 => Stretch::Normal,
        107..=118 => Stretch::SemiExpanded,
        119..=137 => Stretch::Expanded,
        138..=175 => Stretch::ExtraExpanded,
        _ => Stretch::UltraExpanded,
    }
}

/// Collapses whitespace the way `white-space: normal` does.
pub fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            space = true;
        } else {
            if space {
                out.push(' ');
            }
            space = false;
            out.push(ch);
        }
    }
    if space {
        out.push(' ');
    }
    out
}
