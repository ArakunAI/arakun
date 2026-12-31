//! The raccoon at rest in colors of its own: a bot's picture. The Classic
//! face is the brand's drawing; Tech is its own (`raccoon-tech.svg`), with a
//! simpler one for the sizes a list shows.

use std::sync::OnceLock;

use gpui::{
    Bounds, Hsla, IntoElement, PathBuilder, PathStyle, Pixels, Rgba, StrokeOptions, Styled as _,
    Window, canvas, point, px,
};
use lyon_tessellation::{LineCap, LineJoin};
use serde::{Deserialize, Serialize};

use super::{Seg, VB_H, VB_W, VB_X, VB_Y, capsule, geo, parse_path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Face {
    #[default]
    Classic,
    Tech,
}

impl Face {
    pub const ALL: [Face; 2] = [Face::Classic, Face::Tech];
}

/// The ear insides, the mask and the nose, whatever the other colors.
pub const INK: u32 = 0x1b_16_13;
/// The other colors the Tech files are drawn in: each stands for its part.
const FUR: &str = "#f1efe8";
const EYES: &str = "#ffb14f";
/// Up to this width Tech is drawn with fewer, thicker parts.
const SMALL: f32 = 28.;
/// The box of the Tech files.
const TECH: [f32; 4] = [30., 20., 1674., 1274.];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Fur,
    Ink,
    Eyes,
    /// A thin line on the fur: ink, softened by it.
    Line,
    /// The dark edge around a light.
    Edge,
}

impl Part {
    fn of(color: &str) -> Part {
        match color {
            FUR => Part::Fur,
            EYES => Part::Eyes,
            "#1b1613" => Part::Ink,
            "#4e4a46" => Part::Line,
            _ => Part::Edge,
        }
    }

    fn color(self, fur: Hsla, eyes: Hsla) -> Hsla {
        let ink = gpui::rgb(INK);
        let blend = |over: Hsla, share: f32| -> Hsla {
            let over = Rgba::from(over);
            let mix = |a: f32, b: f32| a + (b - a) * share;
            Rgba {
                r: mix(ink.r, over.r),
                g: mix(ink.g, over.g),
                b: mix(ink.b, over.b),
                a: 1.,
            }
            .into()
        };
        match self {
            Part::Fur => fur,
            Part::Ink => ink.into(),
            Part::Eyes => eyes,
            Part::Line => blend(fur, 0.24),
            Part::Edge => blend(eyes, 0.5),
        }
    }
}

struct Layer {
    segs: Vec<Seg>,
    part: Part,
    /// A line this thick, not a filled shape.
    line: Option<f32>,
    alpha: f32,
}

fn layers(svg: &str) -> Vec<Layer> {
    let attr = |tag: &str, name: &str| -> Option<String> {
        let key = format!(" {name}=\"");
        let i = tag.find(&key)? + key.len();
        tag[i..].split('"').next().map(str::to_string)
    };
    svg.split("<path")
        .skip(1)
        .filter_map(|tag| {
            let tag = tag.split('>').next()?;
            let number = |name| attr(tag, name).and_then(|v| v.parse::<f32>().ok());
            let color = attr(tag, "stroke").or_else(|| attr(tag, "fill"))?;
            Some(Layer {
                segs: parse_path(&attr(tag, "d")?),
                part: Part::of(&color),
                line: number("stroke-width"),
                alpha: number("opacity").unwrap_or(1.),
            })
        })
        .collect()
}

fn tech(small: bool) -> &'static [Layer] {
    static WHOLE: OnceLock<Vec<Layer>> = OnceLock::new();
    static PLAIN: OnceLock<Vec<Layer>> = OnceLock::new();
    if small {
        PLAIN.get_or_init(|| layers(include_str!("../../../assets/brand/raccoon-tech-small.svg")))
    } else {
        WHOLE.get_or_init(|| layers(include_str!("../../../assets/brand/raccoon-tech.svg")))
    }
}

/// The raccoon with `face`, `width` px wide.
pub fn face(face: Face, fur: Hsla, eyes: Hsla, width: f32) -> impl IntoElement {
    let tall = match face {
        Face::Classic => VB_H / VB_W,
        Face::Tech => TECH[3] / TECH[2],
    };
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window: &mut Window, _: &mut gpui::App| match face {
            Face::Classic => paint_classic(bounds, fur, eyes, window),
            Face::Tech => paint_tech(bounds, fur, eyes, window),
        },
    )
    .w(px(width))
    .h(px(width * tall))
    .flex_none()
}

/// Where a drawing's points land, and how much it is scaled.
struct Place {
    at: [f32; 2],
    k: f32,
}

impl Place {
    fn new(bounds: Bounds<Pixels>, x: f32, y: f32, w: f32) -> Place {
        let k = bounds.size.width.as_f32() / w;
        Place {
            at: [
                bounds.origin.x.as_f32() - x * k,
                bounds.origin.y.as_f32() - y * k,
            ],
            k,
        }
    }

    fn point(&self, x: f32, y: f32) -> gpui::Point<Pixels> {
        point(px(self.at[0] + x * self.k), px(self.at[1] + y * self.k))
    }

    fn paint(&self, mut b: PathBuilder, segs: &[Seg], color: Hsla, window: &mut Window) {
        for seg in segs {
            match *seg {
                Seg::M(p) => b.move_to(self.point(p[0], p[1])),
                Seg::L(p) => b.line_to(self.point(p[0], p[1])),
                Seg::C(c) => b.cubic_bezier_to(
                    self.point(c[4], c[5]),
                    self.point(c[0], c[1]),
                    self.point(c[2], c[3]),
                ),
                Seg::Z => b.close(),
            }
        }
        if let Ok(path) = b.build() {
            window.paint_path(path, color);
        }
    }
}

fn paint_tech(bounds: Bounds<Pixels>, fur: Hsla, eyes: Hsla, window: &mut Window) {
    let place = Place::new(bounds, TECH[0], TECH[1], TECH[2]);
    for l in tech(bounds.size.width.as_f32() <= SMALL) {
        let builder = match l.line {
            None => PathBuilder::fill(),
            Some(width) => PathBuilder::fill().with_style(PathStyle::Stroke(StrokeOptions {
                line_width: width * place.k,
                line_join: LineJoin::Round,
                line_cap: LineCap::Round,
                ..Default::default()
            })),
        };
        let color = l.part.color(fur, eyes).opacity(l.alpha);
        place.paint(builder, &l.segs, color, window);
    }
}

fn paint_classic(bounds: Bounds<Pixels>, fur: Hsla, eyes: Hsla, window: &mut Window) {
    let geo = geo();
    let place = Place::new(bounds, VB_X, VB_Y, VB_W);
    // As the moving one does: the holes alone in ink, then the head with
    // those holes cut, so no seam shows between them.
    let mut body = geo.head.segs.clone();
    let outline = body.len();
    body.extend(geo.ear_in.iter().flat_map(|s| s.segs.iter().copied()));
    body.extend(geo.mask.iter().copied());
    body.extend(geo.nose.iter().copied());
    let ink = gpui::rgb(INK).into();
    place.paint(PathBuilder::fill(), &body[outline..], ink, window);
    place.paint(PathBuilder::fill(), &body, fur, window);
    for c in geo.eye_at {
        let pill: Vec<_> = capsule(geo.eye_size[0], geo.eye_size[1])
            .into_iter()
            .map(|q| place.point(c[0] + q[0], c[1] + q[1]))
            .collect();
        let mut b = PathBuilder::fill();
        b.add_polygon(&pill, true);
        if let Ok(path) = b.build() {
            window.paint_path(path, eyes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tech_files_say_what_each_part_is() {
        for small in [false, true] {
            let all = tech(small);
            assert_eq!(all[0].part, Part::Fur, "the head is under the rest");
            let count = |p: Part| all.iter().filter(|l| l.part == p).count();
            assert!(count(Part::Ink) >= 5, "ears, plate, mask and nose");
            assert!(count(Part::Eyes) >= 9, "ears, plate, eyes and cheeks");
            let [x, y, w, h] = TECH;
            for q in all.iter().flat_map(|l| &l.segs).flat_map(Seg::points) {
                assert!((x.min(y)..=x + w.max(h)).contains(q), "{q} is outside");
            }
        }
        let thin = |p: Part| tech(false).iter().filter(|l| l.part == p).count();
        assert_eq!((thin(Part::Line), thin(Part::Edge)), (6, 2));
    }
}
