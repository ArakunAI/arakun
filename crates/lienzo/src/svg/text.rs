//! `<text>`: its characters with the positions the page gives them, cut into runs, placed
//! as Blink's SvgTextLayoutAlgorithm places them and painted run by run.
//!
//! The layout is one line with the font scaled to the screen
//! (LayoutSVGInlineText::ComputeNewScaledFontForStyle: the size times
//! √((a² + b² + c² + d²) / 2) of the transform to the layer), then `x`, `y`, `dx`, `dy`
//! and `rotate` move its runs and `text-anchor` shifts each chunk.

use std::sync::Arc;

use super::style::{Anchor, Baseline, Len, Shift, font_length};
use super::*;
use crate::layout2::Lu;
use crate::layout2::fonts::{FontDb, FontSpec, Glyph};

/// Characters of one element with one font, shaped together.
#[derive(Clone, Debug)]
pub struct Run {
    pub text: String,
    /// the font at its size in user space
    pub font: FontSpec,
    pub(super) anchor: Anchor,
    pub(super) baseline: Baseline,
    pub(super) rtl: bool,
    /// where the run starts; either one starts a text chunk
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub dx: f32,
    pub dy: f32,
    /// degrees, around the run's start
    pub rotate: f32,
    /// `baseline-shift` of the element and of those around it
    pub(super) shifts: Vec<Shift>,
}

/// A run laid out: positions are in user space times `factor`.
#[derive(Clone, Debug)]
pub struct Placed {
    pub glyphs: Arc<Vec<Glyph>>,
    pub factor: f32,
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
    /// the requested weight, for faces that lack it
    pub weight: f32,
    pub rotate: f32,
}

impl Placed {
    /// The run's box in user space, before its rotation.
    fn rect(&self) -> RF {
        let k = 1. / self.factor;
        RF {
            x: self.left * k,
            y: self.top * k,
            w: self.width * k,
            h: (self.ascent + self.descent) * k,
        }
    }

    /// The rotation around the run's start.
    fn turn(&self) -> Option<Aff> {
        if self.rotate == 0. {
            return None;
        }
        let k = 1. / self.factor as f64;
        let (x, y) = (self.left as f64 * k, (self.top + self.ascent) as f64 * k);
        Some(
            Aff::translate(x, y)
                .mul(&Aff::rotate(self.rotate as f64))
                .mul(&Aff::translate(-x, -y)),
        )
    }

    /// The outlines of the run's glyphs, in user space.
    pub fn outline(&self, fonts: &mut FontDb) -> Path {
        let mut out = Path::new(FillRule::Winding);
        let mut pen: i64 = 0;
        for g in self.glyphs.iter() {
            let x = self.left + ((pen + g.dx as i64) as f64 / 65536.) as f32;
            let y = self.top + self.ascent - g.dy as f32 / 65536.;
            pen += g.adv;
            let font = fonts.face_font(g.face);
            let italic = g.face.synthetic_italic;
            if let Some(p) = crate::text2::glyph_path(&font, italic, g.id, g.face.size, x, y) {
                out.append(&p);
            }
        }
        let k = 1. / self.factor;
        path::transformed(&out, &Matrix::scale_translate(k, k, 0., 0.))
    }
}

/// FontMetrics::FloatAscentInternal: what a baseline keeps above it of the font's box.
fn ascent_over(m: &crate::layout2::fonts::Metrics, b: Baseline) -> f32 {
    let (a, d) = (m.ascent.to_f32(), m.descent.to_f32());
    match b {
        Baseline::Alphabetic => a,
        Baseline::Middle => a - m.x_height / 2.,
        Baseline::Central => (a + d) / 2.,
        Baseline::Hanging => a * 2. / 10.,
        Baseline::Mathematical => a / 2.,
        Baseline::Over => 0.,
        Baseline::Under => a + d,
    }
}

/// Each run's glyphs with its font scaled by `factor`. Runs next to each other in one font
/// are shaped together, so their letters kern (ShouldBreakShapingBeforeText).
fn shaped(fonts: &mut FontDb, runs: &[Run], factor: f32) -> Vec<(FontSpec, Arc<Vec<Glyph>>)> {
    let mut out = Vec::with_capacity(runs.len());
    for group in runs.chunk_by(|a, b| a.font == b.font && a.rtl == b.rtl) {
        let font = &group[0].font;
        let spec = FontSpec {
            size: font.size * factor,
            letter_spacing: font.letter_spacing * factor,
            // no vertical text in SVG
            lines: Default::default(),
            ..font.clone()
        };
        let text: String = group.iter().map(|r| r.text.as_str()).collect();
        let all = fonts.shape(&text, &spec);
        if let [_] = group {
            out.push((spec, all));
            continue;
        }
        let mut start = 0;
        for r in group {
            let end = start + r.text.chars().count();
            let own = all.iter().filter(|g| (start..end).contains(&g.ch));
            out.push((spec.clone(), Arc::new(own.cloned().collect())));
            start = end;
        }
    }
    out
}

/// SvgTextLayoutAlgorithm over `runs`, with the font scaled by `factor`; `length` is the
/// element's `textLength`.
pub fn place(fonts: &mut FontDb, runs: &[Run], length: Option<f32>, factor: f32) -> Vec<Placed> {
    if !(factor.is_finite() && factor > 0.) {
        return Vec::new();
    }
    let mut out: Vec<Placed> = Vec::with_capacity(runs.len());
    // each run is an inline item after the ones before it, at their snapped widths
    // (ShapeResult::SnappedWidth); x and y move it and everything after it
    let mut item = Lu::ZERO;
    let mut shift = (0f32, 0f32);
    let mut chunks: Vec<usize> = Vec::new();
    let shaped = shaped(fonts, runs, factor);
    for (i, (r, (spec, glyphs))) in runs.iter().zip(shaped).enumerate() {
        let width = Lu::from_f32_ceil(FontDb::width_of(&glyphs, 0..usize::MAX));
        let m = fonts.metrics(&spec);
        let css = item.to_f32();
        item += width;
        if i == 0 || r.x.is_some() || r.y.is_some() {
            chunks.push(i);
        }
        if let Some(x) = r.x {
            shift.0 = x * factor - css;
        }
        if let Some(y) = r.y {
            shift.1 = y * factor;
        }
        shift.0 += r.dx * factor;
        shift.1 += r.dy * factor;
        let height = m.ascent.to_f32() + m.descent.to_f32();
        let raise: f32 = r
            .shifts
            .iter()
            .map(|s| match s {
                Shift::None => 0.,
                Shift::Sub => -height / 2.,
                Shift::Super => height / 2.,
                Shift::Len(l) => l.resolve(r.font.size) * factor,
            })
            .sum();
        let over = Lu::from_f32_round(ascent_over(&m, r.baseline)).to_f32();
        out.push(Placed {
            glyphs,
            factor,
            left: css + shift.0,
            top: shift.1 - raise - over,
            width: width.to_f32(),
            ascent: m.ascent.to_f32(),
            descent: m.descent.to_f32(),
            weight: r.font.weight,
            rotate: r.rotate,
        });
    }
    if let Some(length) = length {
        spread(&mut out, length * factor);
    }
    chunks.push(runs.len());
    for c in chunks.windows(2) {
        let (r, chunk) = (&runs[c[0]], &mut out[c[0]..c[1]]);
        let start = chunk[0].left;
        let (a, b) = chunk.iter().fold((f32::MAX, f32::MIN), |(a, b), p| {
            (a.min(p.left), b.max(p.left + p.width))
        });
        let by = match (r.anchor, r.rtl) {
            (Anchor::Middle, _) => start - (a + b) / 2.,
            (Anchor::End, false) | (Anchor::Start, true) => start - b,
            (Anchor::Start, false) | (Anchor::End, true) => start - a,
        };
        for p in chunk {
            // the fragment's rect truncates to LayoutUnits
            // (PhysicalRect::FastAndLossyFromRectF)
            p.left = Lu::from_f32(p.left + by).to_f32();
            p.top = Lu::from_f32(p.top).to_f32();
        }
    }
    out
}

/// `textLength` with `lengthAdjust: spacing`: the difference to the natural length, shared
/// out after every character (a run each) but the last.
fn spread(placed: &mut [Placed], length: f32) {
    let (Some(first), Some(last)) = (placed.first(), placed.last()) else {
        return;
    };
    let natural = last.left + last.width - first.left;
    let each = (length - natural) / (placed.len().max(2) - 1) as f32;
    for (i, p) in placed.iter_mut().enumerate() {
        p.left += each * i as f32;
    }
}

/// A character of a `<text>` that takes a position, and the style it has.
struct Char {
    ch: char,
    style: usize,
    x: Option<f32>,
    y: Option<f32>,
    dx: Option<f32>,
    dy: Option<f32>,
    rotate: Option<f32>,
}

/// A `<text>`'s characters as they are collected.
struct Chars {
    list: Vec<Char>,
    /// each element's style with the baseline shifts it has
    styles: Vec<(Style, Vec<Shift>)>,
    prev_space: bool,
    prev_char: char,
}

impl<'a> Rec<'a> {
    /// The characters of `el` with its position lists; an inner element's lists win.
    fn collect_text(&self, el: ElementRef<'a>, s: &Style, shifts: Vec<Shift>, out: &mut Chars) {
        let start = out.list.len();
        let style = out.styles.len();
        // the HTML parser files xml:space under the XML namespace as `space`
        let preserve = matches!(
            s.text.white_space.as_str(),
            "pre" | "pre-wrap" | "break-spaces"
        ) || std::iter::once(el)
            .chain(el.ancestors().filter_map(ElementRef::wrap))
            .find_map(|e| {
                e.value()
                    .attrs()
                    .find(|(k, _)| matches!(*k, "space" | "xml:space"))
                    .map(|(_, v)| v == "preserve")
            })
            .unwrap_or(false);
        out.styles.push((s.clone(), shifts.clone()));
        for c in el.children() {
            if let Some(t) = c.value().as_text() {
                let text = crate::layout2::inline::transform(&s.text, t, &mut out.prev_char);
                for ch in text.chars() {
                    let ch = if matches!(ch, '\n' | '\r' | '\t') {
                        ' '
                    } else {
                        ch
                    };
                    if ch == ' ' && out.prev_space && !preserve {
                        continue;
                    }
                    out.prev_space = ch == ' ' && !preserve;
                    out.list.push(Char {
                        ch,
                        style,
                        x: None,
                        y: None,
                        dx: None,
                        dy: None,
                        rotate: None,
                    });
                }
            } else if let Some(e) = ElementRef::wrap(c)
                && matches!(e.value().name(), "tspan" | "a")
            {
                let (anim, _) = self.animations(&e);
                let st = self.style(&e, s, &anim);
                if st.display_none {
                    continue;
                }
                let mut inner = shifts.clone();
                if st.shift != Shift::None {
                    inner.push(st.shift);
                }
                self.collect_text(e, &st, inner, out);
            }
        }
        let (vw, vh) = self.viewport.get();
        let list = |name: &str, basis: f32| -> Vec<f32> {
            el.value()
                .attr(name)
                .unwrap_or("")
                .split(|c: char| c == ',' || c.is_whitespace())
                .filter(|t| !t.is_empty())
                .map_while(|t| font_length(t, s.font_size()))
                .map(|l: Len| l.resolve(basis))
                .collect()
        };
        let (xs, ys) = (list("x", vw), list("y", vh));
        let (dxs, dys) = (list("dx", vw), list("dy", vh));
        let turns = list("rotate", 0.);
        for (i, c) in out.list[start..].iter_mut().enumerate() {
            c.x = c.x.or(xs.get(i).copied());
            c.y = c.y.or(ys.get(i).copied());
            c.dx = c.dx.or(dxs.get(i).copied());
            c.dy = c.dy.or(dys.get(i).copied());
            // the last angle goes on for the rest of the element
            c.rotate = c.rotate.or(turns.get(i).or(turns.last()).copied());
        }
    }

    /// A `<text>`'s runs, each with its element's style; `apart` puts every character in a
    /// run of its own.
    fn text_runs(&self, el: ElementRef<'a>, s: &Style, apart: bool) -> Vec<(Run, Style)> {
        let mut chars = Chars {
            list: Vec::new(),
            styles: Vec::new(),
            prev_space: true,
            prev_char: ' ',
        };
        self.collect_text(el, s, Vec::new(), &mut chars);
        // the space white space collapses to at the end hangs off the line
        if chars.prev_space {
            chars.list.pop();
        }
        let mut out: Vec<(Run, Style)> = Vec::new();
        let mut last: Option<(usize, f32)> = None;
        for c in chars.list {
            let turn = c.rotate.unwrap_or(0.);
            let moved = [c.x, c.y, c.dx, c.dy].iter().any(Option::is_some);
            let joins = last == Some((c.style, 0.)) && turn == 0. && !moved && !apart;
            last = Some((c.style, turn));
            if joins && let Some((run, _)) = out.last_mut() {
                run.text.push(c.ch);
                continue;
            }
            let (st, shifts) = &chars.styles[c.style];
            let first = out.is_empty();
            out.push((
                Run {
                    text: c.ch.to_string(),
                    font: crate::layout2::font_spec(&st.text),
                    anchor: st.anchor,
                    baseline: st.baseline,
                    rtl: st.text.rtl,
                    // the text starts at 0, 0
                    x: c.x.or(first.then_some(0.)),
                    y: c.y.or(first.then_some(0.)),
                    dx: c.dx.unwrap_or(0.),
                    dy: c.dy.unwrap_or(0.),
                    rotate: turn,
                    shifts: shifts.clone(),
                },
                st.clone(),
            ));
        }
        out
    }

    /// Paints a `<text>` under `ctm`; its object bounding box and visual rect, in its own
    /// space.
    pub(super) fn text(
        &self,
        el: ElementRef<'a>,
        s: &Style,
        ctm: &Aff,
        out: &mut Vec<DrawOp>,
    ) -> Option<(RF, RF)> {
        let mut host = self.host?.borrow_mut();
        // SVGLayoutSupport::CalculateScreenFontSizeScalingFactor: from the transform to the
        // root's layer, without an image's source-to-destination concat
        let l = &ctm.0;
        let factor =
            (((l[0] * l[0] + l[1] * l[1]) + (l[2] * l[2] + l[3] * l[3])) / 2.).sqrt() as f32;
        let length = (el.value().attr("lengthAdjust") != Some("spacingAndGlyphs"))
            .then(|| el.value().attr("textLength").and_then(length))
            .flatten()
            .map(|l| l.resolve(self.viewport.get().0));
        let runs = self.text_runs(el, s, length.is_some());
        let (runs, styles): (Vec<Run>, Vec<Style>) = runs.into_iter().unzip();
        let placed = place(host.fonts(), &runs, length, factor);
        let mut mats = self.prefix.clone();
        mats.push(self.above.mul(ctm).to_matrix());
        let boxed = |p: &Placed| match p.turn() {
            Some(t) => p.rect().mapped(&t),
            None => p.rect(),
        };
        let bbox = placed.iter().map(boxed).reduce(RF::union)?;
        let mut visual = bbox;
        for (p, st) in placed.iter().zip(&styles) {
            if !st.visible {
                continue;
            }
            let mats = match p.turn() {
                Some(t) => [mats.clone(), vec![t.to_matrix()]].concat(),
                None => mats.clone(),
            };
            let stroke = self.stroke_style(st, 1.);
            let ink = p.factor.recip() * (p.ascent + p.descent) / 2.
                + stroke.as_ref().map_or(0., |s| s.0.width * s.0.miter_limit);
            visual = RF::union(visual, boxed(p).outset(ink));
            self.text_lines(p, st, bbox, &mats, true, out);
            let fill = |host: &mut dyn Host, out: &mut Vec<DrawOp>| {
                let server = if st.silhouette {
                    Server::Color([0., 0., 0., 1.])
                } else {
                    let Some(server) = self.resolve_paint(&st.fill, st.color) else {
                        return;
                    };
                    server
                };
                if let Some((color, shader)) = self.paint_for(&server, st.fill_opacity, bbox, &mats)
                {
                    let ink = Ink {
                        color,
                        shader,
                        stroke: None,
                    };
                    out.extend(host.glyphs(p, &mats, ink));
                }
            };
            let line = |host: &mut dyn Host, out: &mut Vec<DrawOp>| {
                if stroke.is_some()
                    && !st.silhouette
                    && let Some(server) = self.resolve_paint(&st.stroke, st.color)
                    && let Some((color, shader)) =
                        self.paint_for(&server, st.stroke_opacity, bbox, &mats)
                {
                    let ink = Ink {
                        color,
                        shader,
                        stroke: stroke.clone(),
                    };
                    out.extend(host.glyphs(p, &mats, ink));
                }
            };
            if st.stroke_first {
                line(&mut **host, out);
                fill(&mut **host, out);
            } else {
                fill(&mut **host, out);
                line(&mut **host, out);
            }
            self.text_lines(p, st, bbox, &mats, false, out);
        }
        Some((bbox, visual))
    }

    /// A decoration line under `mats`.
    fn line_op(
        &self,
        r: RF,
        mats: &[Matrix],
        color: crate::paint2::Color,
        shader: Option<Arc<crate::paint2::Shader>>,
    ) -> DrawOp {
        let mut m = Matrix::translate(0., 0.);
        for p in mats {
            m = crate::paint2::shape::m44_concat(&m, p);
        }
        let ltrb = |r: RF| Rect {
            left: r.x,
            top: r.y,
            right: r.right(),
            bottom: r.bottom(),
        };
        let v = m.0.map(f64::from);
        let device = r.mapped(&Aff([v[0], v[3], v[1], v[4], v[2], v[5]]));
        DrawOp::Shape(Box::new(ShapeOp {
            mats: mats.to_vec(),
            geom: Geom::Rect(ltrb(r)),
            color,
            shader,
            stroke: None,
            bounds: ltrb(device.outset(2.)),
        }))
    }

    /// The run's decoration lines in the text's own fill: the ones under the glyphs, or
    /// the line-through over them.
    fn text_lines(
        &self,
        p: &Placed,
        st: &Style,
        bbox: RF,
        mats: &[Matrix],
        under: bool,
        out: &mut Vec<DrawOp>,
    ) {
        use crate::style::{DECO_LINE_THROUGH, DECO_OVERLINE, DECO_UNDERLINE};
        let lines = st.text.deco_line;
        if lines == 0 {
            return;
        }
        let Some(server) = self.resolve_paint(&st.fill, st.color) else {
            return;
        };
        let size = st.font_size() * p.factor;
        let thickness = st
            .text
            .deco_thickness
            .px(size)
            .unwrap_or(size / 10.)
            .max(1.);
        let baseline = p.top + p.ascent;
        let gap = (thickness / 2.).ceil().max(1.);
        let tops = [
            (DECO_UNDERLINE, true, baseline + gap),
            (DECO_OVERLINE, true, p.top - thickness.floor()),
            (
                DECO_LINE_THROUGH,
                false,
                p.top + 2. * p.ascent / 3. - thickness / 2.,
            ),
        ];
        for (line, below, top) in tops {
            if lines & line == 0 || below != under {
                continue;
            }
            let Some((color, shader)) = self.paint_for(&server, st.fill_opacity, bbox, mats) else {
                continue;
            };
            let k = 1. / p.factor;
            let line = RF {
                x: p.left * k,
                y: top * k,
                w: p.width * k,
                h: thickness * k,
            };
            out.push(self.line_op(line, mats, color, shader));
        }
    }
}
