//! The `filter` property: its functions, and the image filter Blink makes of them
//! (FilterOperations, cc's RenderSurfaceFilters::BuildImageFilter).

use std::sync::Arc;

use crate::paint2::Color;
use crate::paint2::effects::{Graph, Input, Node, Prim};
use crate::paint2::filter::Kind;
use crate::paint2::matrix::Matrix;
use crate::raster::Rect;
use crate::value::{self, Len};

#[derive(Clone, Debug)]
pub(crate) enum Function {
    /// `url(#id)`
    Url(String),
    Blur(f32),
    DropShadow {
        dx: f32,
        dy: f32,
        sigma: f32,
        color: Color,
    },
    Matrix([f32; 20]),
}

/// `a(…) b(…)` as names and arguments; None when a parenthesis is missing.
fn calls(v: &str) -> Option<Vec<(String, &str)>> {
    let mut out = Vec::new();
    let mut rest = v.trim();
    while !rest.is_empty() {
        let open = rest.find('(')?;
        let mut depth = 0;
        let mut quote = None;
        let close = rest.char_indices().skip(open).find_map(|(i, c)| {
            match (quote, c) {
                (Some(q), c) if q == c => quote = None,
                (None, '"' | '\'') => quote = Some(c),
                (None, '(') => depth += 1,
                (None, ')') => depth -= 1,
                _ => {}
            }
            (depth == 0 && c == ')').then_some(i)
        })?;
        let name = rest[..open].trim().to_ascii_lowercase();
        out.push((name, rest[open + 1..close].trim()));
        rest = rest[close + 1..].trim_start();
    }
    Some(out)
}

/// The functions of a `filter` value, `current` being the element's color. None for `none`
/// and for a list Blink drops because one isn't valid.
pub(crate) fn parse(v: &str, font_size: f32, current: Color) -> Option<Vec<Function>> {
    if v.trim().eq_ignore_ascii_case("none") {
        return None;
    }
    let mut out = Vec::new();
    for (name, args) in calls(v)? {
        // a number or a percentage, 1 when left out
        let amount = || {
            match (args, args.strip_suffix('%')) {
                ("", _) => Some(1.),
                (_, Some(p)) => value::parse_number(p).map(|v| v / 100.),
                (a, None) => value::parse_number(a),
            }
            .filter(|v| *v >= 0.)
        };
        out.push(match name.as_str() {
            "url" => {
                let id = args.trim_matches(|c| c == '"' || c == '\'');
                Function::Url(id.strip_prefix('#')?.to_string())
            }
            "blur" => Function::Blur(match args {
                "" => 0.,
                a => match value::parse_len(a, font_size)? {
                    Len::Px(v) if v >= 0. => v,
                    _ => return None,
                },
            }),
            "drop-shadow" => {
                let (mut lens, mut color) = (Vec::new(), current);
                for t in value::tokens(args) {
                    if let Some(l) = value::parse_len(&t, font_size) {
                        lens.push(match l {
                            Len::Px(v) => v,
                            _ => return None,
                        });
                    } else if !t.eq_ignore_ascii_case("currentcolor") {
                        color = crate::render2::color(value::parse_color(&t)?);
                    }
                }
                let (dx, dy, sigma) = match lens[..] {
                    [x, y] => (x, y, 0.),
                    [x, y, s] if s >= 0. => (x, y, s),
                    _ => return None,
                };
                Function::DropShadow {
                    // FilterEffectBuilder: gfx::ToFlooredVector2d
                    dx: dx.floor(),
                    dy: dy.floor(),
                    // drop-shadow's blur is a standard deviation, unlike box-shadow's radius
                    sigma,
                    color,
                }
            }
            "brightness" => Function::Matrix(Kind::brightness(amount()?)),
            "contrast" => Function::Matrix(Kind::contrast(amount()?)),
            "saturate" => Function::Matrix(Kind::saturate(amount()?)),
            "grayscale" => Function::Matrix(Kind::grayscale(amount()?)),
            "sepia" => Function::Matrix(Kind::sepia(amount()?)),
            "invert" => Function::Matrix(Kind::invert(amount()?.min(1.))),
            "opacity" => Function::Matrix(Kind::opacity(amount()?.min(1.))),
            "hue-rotate" => Function::Matrix(Kind::hue_rotate(match args {
                "" => 0.,
                a => crate::transform2::angle(a)? as f32,
            })),
            _ => return None,
        });
    }
    (!out.is_empty()).then_some(out)
}

/// Whether lienzo draws `filter: v`.
pub(crate) fn draws(v: &str) -> bool {
    parse(v, 16., Color::rgb(0, 0, 0)).is_some()
}

/// How far a `filter` value can move pixels, roughly and on the safe side.
pub(crate) fn reach(v: &str, font_size: f32) -> f32 {
    let functions = parse(v, font_size, Color::rgb(0, 0, 0)).unwrap_or_default();
    functions
        .iter()
        .map(|f| match f {
            // a `<filter>` may draw anywhere in its region
            Function::Url(_) => 4096.,
            Function::Blur(s) => 3. * s,
            Function::DropShadow { dx, dy, sigma, .. } => dx.abs() + dy.abs() + 3. * sigma,
            Function::Matrix(_) => 0.,
        })
        .sum()
}

/// The filter `functions` make for a box at `origin` in CSS px; `url` finds the primitives
/// of a `<filter>`, which measure from the box.
pub(crate) fn kind(
    functions: &[Function],
    origin: (f32, f32),
    url: &mut dyn FnMut(&str) -> Option<Vec<Node>>,
) -> Option<Kind> {
    match functions {
        [
            Function::DropShadow {
                dx,
                dy,
                sigma,
                color,
            },
        ] => {
            return Some(Kind::DropShadow {
                dx: *dx,
                dy: *dy,
                sigma: *sigma,
                color: *color,
                only: false,
            });
        }
        [Function::Blur(sigma)] => {
            // no crop
            let far = 1e7;
            return Some(Kind::Blur {
                sigma: *sigma,
                crop: Rect {
                    left: -far,
                    top: -far,
                    right: far,
                    bottom: far,
                },
            });
        }
        _ => {}
    }
    let matrices: Option<Vec<[f32; 20]>> = functions
        .iter()
        .map(|f| match f {
            Function::Matrix(m) => Some(*m),
            _ => None,
        })
        .collect();
    if let Some(m) = matrices {
        return Some(Kind::ColorMatrix(m));
    }
    Some(Kind::Graph(Arc::new(Graph {
        nodes: nodes(functions, url)?,
        space: Matrix::translate(origin.0, origin.1),
    })))
}

/// `functions` one after the other as primitives; None when none of them does anything (a
/// `url()` that names no filter is left out).
pub(crate) fn nodes(
    functions: &[Function],
    url: &mut dyn FnMut(&str) -> Option<Vec<Node>>,
) -> Option<Vec<Node>> {
    let mut out: Vec<Node> = Vec::new();
    for f in functions {
        let last = match out.len() {
            0 => Input::Source,
            n => Input::Node(n - 1),
        };
        // what a `<filter>` made stays in its light until the end (BuildFilterOperations)
        let linear = out.last().is_some_and(|n| n.linear);
        let plain = |prim: Prim| Node {
            prim,
            inputs: vec![last],
            crop: None,
            linear,
        };
        match f {
            Function::Blur(s) => out.push(plain(Prim::Blur(*s, *s))),
            Function::Matrix(m) => out.push(plain(Prim::Matrix(*m))),
            Function::DropShadow {
                dx,
                dy,
                sigma,
                color,
            } => out.push(plain(Prim::DropShadow {
                dx: *dx,
                dy: *dy,
                sx: *sigma,
                sy: *sigma,
                color: *color,
            })),
            Function::Url(id) => {
                let Some(mut own) = url(id) else { continue };
                // the filter's source is what the functions before it made
                let mut alpha = last;
                if last != Input::Source
                    && own.iter().any(|n| n.inputs.contains(&Input::SourceAlpha))
                {
                    let mut m = [0.; 20];
                    m[18] = 1.;
                    alpha = Input::Node(out.len());
                    out.push(plain(Prim::Matrix(m)));
                } else if last == Input::Source {
                    alpha = Input::SourceAlpha;
                }
                let base = out.len();
                for i in own.iter_mut().flat_map(|n| &mut n.inputs) {
                    *i = match *i {
                        Input::Source => last,
                        Input::SourceAlpha => alpha,
                        Input::Node(j) => Input::Node(base + j),
                    };
                }
                out.append(&mut own);
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const INK: Color = Color::rgb(1, 2, 3);

    #[test]
    fn functions_need_no_space_between_them() {
        let f = parse("blur(2px)drop-shadow(1px 2px 3px)", 16., INK).unwrap();
        assert!(matches!(
            f[..],
            [
                Function::Blur(2.),
                Function::DropShadow {
                    dx: 1.,
                    dy: 2.,
                    sigma: 3.,
                    color: INK
                }
            ]
        ));
        assert!(parse("none", 16., INK).is_none());
        assert!(parse("blur(2px", 16., INK).is_none());
        assert!(parse("blur(-2px)", 16., INK).is_none());
        assert!(parse("sparkle(2)", 16., INK).is_none());
    }

    #[test]
    fn a_shadow_color_may_have_parentheses() {
        let f = parse("drop-shadow(0 .5em 0 rgb(0 0 255 / 50%))", 16., INK).unwrap();
        let [Function::DropShadow { dy, color, .. }] = f[..] else {
            panic!("{f:?}")
        };
        assert_eq!((dy, color.b, color.a), (8., 255, 0.5));
    }

    #[test]
    fn filters_reach_past_the_box() {
        assert_eq!(reach("blur(4px)", 16.), 12.);
        assert_eq!(
            reach("drop-shadow(2px -3px 4px #000) blur(1px)", 16.),
            2. + 3. + 12. + 3.
        );
        assert_eq!(reach("grayscale(1)", 16.), 0.);
        // em against the element's font size, and absolute units
        assert_eq!(reach("blur(1em)", 10.), 30.);
        assert_eq!(reach("blur(3pt)", 16.), 12.);
        assert_eq!(reach("drop-shadow(0 0.5em 0 #000)", 20.), 10.);
    }

    #[test]
    fn color_functions_are_one_filter_and_a_mix_is_a_graph() {
        let of = |v: &str| kind(&parse(v, 16., INK).unwrap(), (0., 0.), &mut |_| None);
        let Some(Kind::ColorMatrix(m)) = of("grayscale(1) contrast(50%)") else {
            panic!("two matrices")
        };
        assert_eq!(m.len(), 2);
        let Some(Kind::Graph(g)) = of("saturate(1.4) blur(3px)") else {
            panic!("a graph")
        };
        assert_eq!(g.nodes[0].inputs, [Input::Source]);
        assert_eq!(g.nodes[1].inputs, [Input::Node(0)]);
        // a url() that names no filter does nothing
        assert!(of("url(#gone)").is_none());
    }

    #[test]
    fn a_referenced_filter_reads_what_came_before_it() {
        let own = || {
            Some(vec![
                Node {
                    prim: Prim::Offset(1., 1.),
                    inputs: vec![Input::SourceAlpha],
                    crop: None,
                    linear: true,
                },
                Node {
                    prim: Prim::Merge,
                    inputs: vec![Input::Node(0), Input::Source],
                    crop: None,
                    linear: true,
                },
            ])
        };
        let f = parse("blur(1px) url(#a)", 16., INK).unwrap();
        let n = nodes(&f, &mut |_| own()).unwrap();
        // the blur, its alpha, then the filter's two
        assert_eq!(n[1].inputs, [Input::Node(0)]);
        assert_eq!(n[2].inputs, [Input::Node(1)]);
        assert_eq!(n[3].inputs, [Input::Node(2), Input::Node(0)]);
        let f = parse("url(#a)", 16., INK).unwrap();
        let n = nodes(&f, &mut |_| own()).unwrap();
        assert_eq!(n[0].inputs, [Input::SourceAlpha]);
    }
}
