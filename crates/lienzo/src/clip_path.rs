//! CSS `clip-path` on HTML boxes: basic shapes and reference boxes as paths (BasicShapes,
//! ClipPathClipper).

use crate::paint2::rrect::{self, Dir, FloatRoundedRect, Radii};
use crate::raster::{FillRule, Path, Rect};
use crate::value::{Len, parse_len, parse_position_len, split_top, tokens};

/// A parsed `clip-path`.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipPath {
    /// `url(#id)`: a `<clipPath>`
    Reference(String),
    /// A shape over a box, or the box itself with its rounded corners.
    Shape(Option<Shape>, Area),
}

/// The box a shape measures from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Margin,
    Border,
    Padding,
    Content,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// top, right, bottom and left, and the corners from the top left
    Inset([Len; 4], [(Len, Len); 4]),
    Circle(Radius, (Len, Len)),
    Ellipse(Radius, Radius, (Len, Len)),
    Polygon(FillRule, Vec<(Len, Len)>),
    /// path data in px
    Path(FillRule, String),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Radius {
    Len(Len),
    ClosestSide,
    FarthestSide,
}

impl ClipPath {
    /// None for what isn't valid; `none` is the caller's.
    pub fn parse(v: &str, fs: f32) -> Option<ClipPath> {
        let (mut shape, mut area) = (None, None);
        for t in tokens(v) {
            if let Some(a) = Area::parse(&t) {
                if area.replace(a).is_some() {
                    return None;
                }
                continue;
            }
            let (name, args) = t.split_once('(')?;
            let args = args.strip_suffix(')')?.trim();
            if name == "url" {
                let id = args.trim_matches(['"', '\'']).strip_prefix('#')?;
                return Some(ClipPath::Reference(id.into()));
            }
            if shape.replace(Shape::parse(name, args, fs)?).is_some() {
                return None;
            }
        }
        (shape.is_some() || area.is_some())
            .then(|| ClipPath::Shape(shape, area.unwrap_or(Area::Border)))
    }
}

impl Area {
    /// `fill-box`, `stroke-box` and `view-box` are SVG's names for boxes of HTML's.
    fn parse(t: &str) -> Option<Area> {
        Some(match t {
            "margin-box" => Area::Margin,
            "border-box" | "stroke-box" | "view-box" => Area::Border,
            "padding-box" => Area::Padding,
            "content-box" | "fill-box" => Area::Content,
            _ => return None,
        })
    }
}

/// One to four values as the four sides or corners they stand for.
fn four<T: Copy>(v: &[T]) -> Option<[T; 4]> {
    Some(match *v {
        [a] => [a; 4],
        [a, b] => [a, b, a, b],
        [a, b, c] => [a, b, c, b],
        [a, b, c, d] => [a, b, c, d],
        _ => return None,
    })
}

fn len(t: &str, fs: f32) -> Option<Len> {
    parse_len(t, fs).filter(|l| !matches!(l, Len::Auto | Len::Size(_)))
}

/// Percentages and px of a length.
fn parts(l: Len) -> (f32, f32) {
    match l {
        Len::Px(v) => (0., v),
        Len::Pct(p) => (p, 0.),
        Len::Calc(p, v) => (p, v),
        Len::Auto | Len::Size(_) => (0., 0.),
    }
}

/// 100% less `ls`: where an edge measured from the near side is from the far one.
fn from_far(ls: &[Len]) -> Len {
    let (mut p, mut v) = (100., 0.);
    for (lp, lv) in ls.iter().map(|l| parts(*l)) {
        p -= lp;
        v -= lv;
    }
    Len::Calc(p, v)
}

impl Shape {
    fn parse(name: &str, args: &str, fs: f32) -> Option<Shape> {
        let len = |t: &String| len(t, fs);
        match name {
            "inset" | "rect" | "xywh" => {
                let words = tokens(args);
                let cut = words.iter().position(|t| t == "round");
                let (sides, corners) = words.split_at(cut.unwrap_or(words.len()));
                let radii = match corners {
                    [] => [(Len::Px(0.), Len::Px(0.)); 4],
                    [_, rest @ ..] => {
                        let axes = split_top(&rest.join(" "), '/');
                        let axis = |i: usize| -> Option<[Len; 4]> {
                            let ls: Option<Vec<Len>> =
                                tokens(axes.get(i)?).iter().map(&len).collect();
                            four(&ls?)
                        };
                        let across = axis(0)?;
                        let down = if axes.len() == 1 { across } else { axis(1)? };
                        std::array::from_fn(|i| (across[i], down[i]))
                    }
                };
                let edges = if name == "inset" {
                    let ls: Option<Vec<Len>> = sides.iter().map(len).collect();
                    four(&ls?)?
                } else if name == "rect" {
                    // edges from the top and the left; auto is the box's own
                    let at = |i: usize| -> Option<Len> {
                        let far = i == 1 || i == 2;
                        match sides[i].as_str() {
                            "auto" => Some(Len::Px(0.)),
                            _ if far => Some(from_far(&[len(&sides[i])?])),
                            _ => len(&sides[i]),
                        }
                    };
                    (sides.len() == 4).then_some(())?;
                    [at(0)?, at(1)?, at(2)?, at(3)?]
                } else {
                    let ls: Option<Vec<Len>> = sides.iter().map(len).collect();
                    let [x, y, w, h] = ls?.try_into().ok()?;
                    [y, from_far(&[x, w]), from_far(&[y, h]), x]
                };
                Some(Shape::Inset(edges, radii))
            }
            "circle" | "ellipse" => {
                let words = tokens(args);
                let cut = words.iter().position(|t| t == "at");
                let (sizes, place) = words.split_at(cut.unwrap_or(words.len()));
                let at = match place {
                    [] => (Len::Pct(50.), Len::Pct(50.)),
                    [_, rest @ ..] => parse_position_len(&rest.join(" "), fs)?,
                };
                let radii: Option<Vec<Radius>> = sizes
                    .iter()
                    .map(|t| match t.as_str() {
                        "closest-side" => Some(Radius::ClosestSide),
                        "farthest-side" => Some(Radius::FarthestSide),
                        _ => len(t).map(Radius::Len),
                    })
                    .collect();
                match (name, radii?.as_slice()) {
                    ("circle", []) => Some(Shape::Circle(Radius::ClosestSide, at)),
                    ("circle", &[r]) => Some(Shape::Circle(r, at)),
                    ("ellipse", []) => {
                        Some(Shape::Ellipse(Radius::ClosestSide, Radius::ClosestSide, at))
                    }
                    ("ellipse", &[x, y]) => Some(Shape::Ellipse(x, y, at)),
                    _ => None,
                }
            }
            "polygon" => {
                let items = split_top(args, ',');
                let (rule, points) = with_rule(&items);
                let points: Option<Vec<_>> = points
                    .iter()
                    .map(|p| match tokens(p).as_slice() {
                        [x, y] => Some((len(x)?, len(y)?)),
                        _ => None,
                    })
                    .collect();
                points
                    .filter(|p| !p.is_empty())
                    .map(|p| Shape::Polygon(rule, p))
            }
            "path" => {
                let items = split_top(args, ',');
                let (rule, _) = with_rule(&items);
                let data = args.split_once(['"', '\'']).map(|a| a.1)?;
                let data = data.strip_suffix(['"', '\''])?;
                (!data.trim().is_empty()).then(|| Shape::Path(rule, data.into()))
            }
            _ => None,
        }
    }

    /// Whether the path is one rounded rect or oval.
    pub fn is_rounded(&self) -> bool {
        match self {
            Shape::Inset(_, radii) => radii.iter().any(|r| *r != (Len::Px(0.), Len::Px(0.))),
            Shape::Circle(..) | Shape::Ellipse(..) => true,
            Shape::Polygon(..) | Shape::Path(..) => false,
        }
    }

    /// The shape over a `w`×`h` box, from the box's corner.
    pub fn path(&self, w: f32, h: f32) -> Path {
        let mut path = Path::new(FillRule::Winding);
        let px = |l: Len, basis: f32| l.resolve(basis).unwrap_or(0.);
        match self {
            Shape::Inset([t, r, b, l], radii) => {
                let (left, top) = (px(*l, w), px(*t, h));
                let rect = Rect {
                    left,
                    top,
                    right: left + (w - left - px(*r, w)).max(0.),
                    bottom: top + (h - top - px(*b, h)).max(0.),
                };
                let radii = Radii {
                    c: radii.map(|(x, y)| (px(x, w).max(0.), px(y, h).max(0.))),
                };
                let mut rr = FloatRoundedRect::new(rect, radii);
                rr.constrain_radii();
                rrect::add_rrect_raw(&mut path, &rr.to_sk(), Dir::Cw, 0);
            }
            Shape::Circle(r, at) => {
                let (cx, cy) = (px(at.0, w), px(at.1, h));
                let sides = [cx.abs(), (w - cx).abs(), cy.abs(), (h - cy).abs()];
                let r = match r {
                    Radius::Len(l) => px(*l, w.hypot(h) / 2f32.sqrt()),
                    Radius::ClosestSide => sides.into_iter().fold(f32::MAX, f32::min),
                    Radius::FarthestSide => sides.into_iter().fold(0., f32::max),
                };
                add_ellipse(&mut path, (cx, cy), (r, r));
            }
            Shape::Ellipse(rx, ry, at) => {
                let radius = |r: &Radius, c: f32, size: f32| {
                    let (near, far) = (c.abs(), (size - c).abs());
                    match r {
                        Radius::Len(l) => px(*l, size),
                        Radius::ClosestSide => near.min(far),
                        Radius::FarthestSide => near.max(far),
                    }
                };
                let (cx, cy) = (px(at.0, w), px(at.1, h));
                let r = (radius(rx, cx, w), radius(ry, cy, h));
                add_ellipse(&mut path, (cx, cy), r);
            }
            Shape::Polygon(rule, points) => {
                path.fill = *rule;
                for (i, (x, y)) in points.iter().enumerate() {
                    let (x, y) = (px(*x, w), px(*y, h));
                    if i == 0 {
                        path.move_to(x, y);
                    } else {
                        path.line_to(x, y);
                    }
                }
                path.close();
            }
            Shape::Path(rule, d) => {
                path = crate::svg::path::parse_d(d);
                path.fill = *rule;
            }
        }
        path
    }
}

/// The fill rule a list may start with, and what follows it.
fn with_rule(items: &[String]) -> (FillRule, &[String]) {
    match items.split_first() {
        Some((r, rest)) if r.trim() == "evenodd" => (FillRule::EvenOdd, rest),
        Some((r, rest)) if r.trim() == "nonzero" => (FillRule::Winding, rest),
        _ => (FillRule::Winding, items),
    }
}

fn add_ellipse(path: &mut Path, (cx, cy): (f32, f32), (rx, ry): (f32, f32)) {
    let rect = Rect {
        left: cx - rx,
        top: cy - ry,
        right: cx + rx,
        bottom: cy + ry,
    };
    rrect::add_oval(path, &rect, Dir::Cw, 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(v: &str) -> Shape {
        match ClipPath::parse(v, 16.) {
            Some(ClipPath::Shape(Some(s), _)) => s,
            other => panic!("{v}: {other:?}"),
        }
    }

    /// The left, top, right and bottom of the shape over a `w`×`h` box.
    fn bounds(v: &str, w: f32, h: f32) -> [f32; 4] {
        let r = shape(v).path(w, h).bounds().unwrap();
        [r.left, r.top, r.right, r.bottom].map(|v| (v * 100.).round() / 100.)
    }

    #[test]
    fn inset_rect_and_xywh_give_the_same_box_from_different_edges() {
        // 100×80: 10 from the top, 20 from the right, 30 from the bottom, 40 from the left
        for v in [
            "inset(10px 20px 30px 40px)",
            "rect(10px 80px 50px 40px)",
            "xywh(40px 10px 40px 40px)",
        ] {
            assert_eq!(bounds(v, 100., 80.), [40., 10., 80., 50.], "{v}");
        }
        assert_eq!(
            bounds("rect(auto auto auto 10px)", 100., 80.),
            [10., 0., 100., 80.]
        );
        assert_eq!(bounds("inset(10%)", 100., 80.), [10., 8., 90., 72.]);
    }

    #[test]
    fn round_makes_an_inset_rounded() {
        for (v, want) in [
            ("inset(1px)", false),
            ("inset(1px round 0)", false),
            ("inset(1px round 4px)", true),
            ("xywh(0 0 9px 9px round 2px / 3px)", true),
            ("rect(0 9px 9px 0 round 50%)", true),
            ("circle()", true),
            ("ellipse()", true),
            ("polygon(0 0, 9px 0, 0 9px)", false),
            ("path('M0 0H9V9z')", false),
        ] {
            assert_eq!(shape(v).is_rounded(), want, "{v}");
        }
        let px = |v: f32| Len::Px(v);
        match shape("inset(0 round 1px 2px / 3px)") {
            Shape::Inset(_, r) => assert_eq!(
                r,
                [
                    (px(1.), px(3.)),
                    (px(2.), px(3.)),
                    (px(1.), px(3.)),
                    (px(2.), px(3.))
                ]
            ),
            s => panic!("{s:?}"),
        }
    }

    #[test]
    fn a_circles_percentage_radius_is_of_the_diagonal_over_root_two() {
        // 300×400: the diagonal is 500, and 500 / √2 = 353.553
        assert_eq!(
            bounds("circle(20% at 0 0)", 300., 400.),
            [-70.71, -70.71, 70.71, 70.71]
        );
    }

    #[test]
    fn closest_and_farthest_side_measure_from_the_center() {
        // the center is 20 from the left, 80 from the right, 10 from the top, 30 from the bottom
        let at = "at 20px 10px";
        let of = |v: &str| bounds(&format!("{v} {at})"), 100., 40.);
        assert_eq!(of("circle(closest-side"), [10., 0., 30., 20.]);
        assert_eq!(of("circle(farthest-side"), [-60., -70., 100., 90.]);
        assert_eq!(
            of("ellipse(closest-side farthest-side"),
            [0., -20., 40., 40.]
        );
        // no size is the closest side
        assert_eq!(of("circle("), [10., 0., 30., 20.]);
    }

    #[test]
    fn polygons_and_paths_take_a_fill_rule() {
        let rule = |v: &str| shape(v).path(10., 10.).fill;
        assert_eq!(rule("polygon(0 0, 100% 0, 0 100%)"), FillRule::Winding);
        assert_eq!(
            rule("polygon(evenodd, 0 0, 100% 0, 0 100%)"),
            FillRule::EvenOdd
        );
        assert_eq!(rule("path(evenodd, 'M0 0H9V9z')"), FillRule::EvenOdd);
        assert_eq!(rule("path(\"M0 0H9V9z\")"), FillRule::Winding);
        assert_eq!(
            bounds("polygon(10% 0, 100% 50%, 0 100%)", 100., 40.),
            [0., 0., 100., 40.]
        );
        assert_eq!(bounds("path('M1 2H9V7z')", 100., 40.), [1., 2., 9., 7.]);
    }

    #[test]
    fn a_reference_or_a_geometry_box_alone_is_a_clip_path() {
        assert_eq!(
            ClipPath::parse("url(\"#c\")", 16.),
            Some(ClipPath::Reference("c".into()))
        );
        for (v, area) in [
            ("margin-box", Area::Margin),
            ("padding-box", Area::Padding),
            ("content-box", Area::Content),
            ("view-box", Area::Border),
        ] {
            assert_eq!(ClipPath::parse(v, 16.), Some(ClipPath::Shape(None, area)));
        }
        assert!(matches!(
            ClipPath::parse("content-box circle()", 16.),
            Some(ClipPath::Shape(Some(_), Area::Content))
        ));
        for v in [
            "",
            "url(c.svg)",
            "circle() circle()",
            "border-box padding-box",
            "inset()",
            "rect(1px 2px 3px)",
            "xywh(1px 2px 3px)",
            "circle(1px 2px)",
            "ellipse(1px)",
            "polygon()",
            "path('')",
        ] {
            assert_eq!(ClipPath::parse(v, 16.), None, "{v}");
        }
    }
}
