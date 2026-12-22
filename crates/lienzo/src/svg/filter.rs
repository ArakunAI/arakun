//! `<filter>`: its primitives as a graph (SVGFilterBuilder::BuildGraph), each with the
//! lengths, the colors and the subregion its element gives it.

use std::sync::Arc;

use super::*;
use crate::paint2::blend::BlendMode;
use crate::paint2::effects::{Graph, Input, Node, Prim, Turbulence};
use crate::paint2::filter::{FilterOp, Kind};

fn number(el: &ElementRef, k: &str, default: f32) -> f32 {
    el.value()
        .attr(k)
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

/// One number for both axes, or one for each.
fn pair(el: &ElementRef, k: &str, default: f32) -> (f32, f32) {
    match el.value().attr(k).map(path::numbers).unwrap_or_default()[..] {
        [v] => (v, v),
        [x, y, ..] => (x, y),
        _ => (default, default),
    }
}

/// feColorMatrix as a 4×5 matrix (FEColorMatrix::CreateColorFilter).
fn color_matrix(el: &ElementRef) -> [f32; 20] {
    let v = el
        .value()
        .attr("values")
        .map(path::numbers)
        .unwrap_or_default();
    let mut identity = [0.; 20];
    (identity[0], identity[6], identity[12], identity[18]) = (1., 1., 1., 1.);
    match (el.value().attr("type").unwrap_or("matrix"), v[..].first()) {
        ("saturate", Some(s)) => {
            let s = *s;
            let row = |r: f32, g: f32, b: f32| [r, g, b, 0., 0.];
            let mut m = [0.; 20];
            m[..5].copy_from_slice(&row(
                0.213 + 0.787 * s,
                0.715 - 0.715 * s,
                0.072 - 0.072 * s,
            ));
            m[5..10].copy_from_slice(&row(
                0.213 - 0.213 * s,
                0.715 + 0.285 * s,
                0.072 - 0.072 * s,
            ));
            m[10..15].copy_from_slice(&row(
                0.213 - 0.213 * s,
                0.715 - 0.715 * s,
                0.072 + 0.928 * s,
            ));
            m[18] = 1.;
            m
        }
        ("hueRotate", Some(d)) => Kind::hue_rotate(*d),
        ("luminanceToAlpha", _) => {
            let mut m = [0.; 20];
            m[15..18].copy_from_slice(&[0.2125, 0.7154, 0.0721]);
            m
        }
        ("matrix", _) => v.try_into().unwrap_or(identity),
        _ => identity,
    }
}

/// One feFunc* element's table (FEComponentTransfer::GetValues).
fn transfer(f: &ElementRef) -> [u8; 256] {
    let v = f
        .value()
        .attr("tableValues")
        .map(path::numbers)
        .unwrap_or_default();
    let n = v.len();
    let get = |k: &str, d: f32| number(f, k, d) as f64;
    let kind = f.value().attr("type").unwrap_or("identity");
    std::array::from_fn(|i| {
        let c = i as f64 / 255.;
        let out = match kind {
            "table" if n > 0 => {
                let k = (c * (n - 1) as f64) as usize;
                let (a, b) = (v[k] as f64, v[(k + 1).min(n - 1)] as f64);
                255. * (a + (c * (n - 1) as f64 - k as f64) * (b - a))
            }
            "discrete" if n > 0 => 255. * v[(((i * n) as f64 / 255.) as usize).min(n - 1)] as f64,
            "linear" => get("slope", 1.) * i as f64 + 255. * get("intercept", 0.),
            "gamma" => {
                255. * (get("amplitude", 1.) * c.powf(get("exponent", 1.)) + get("offset", 0.))
            }
            _ => i as f64,
        };
        out.clamp(0., 255.) as u8
    })
}

fn operator(v: &str) -> BlendMode {
    match v {
        "in" => BlendMode::In,
        "out" => BlendMode::Out,
        "atop" => BlendMode::Atop,
        "xor" => BlendMode::Xor,
        "lighter" => BlendMode::Plus,
        _ => BlendMode::Over,
    }
}

/// The primitives of the `<filter>` with id `id` in the document of `from`, for a box of
/// the page of size `(w, h)`, from its corner.
pub(crate) fn filter_nodes<'a>(
    from: ElementRef<'a>,
    id: &str,
    sheet: &'a Stylesheet,
    ids: &'a Ids,
    (w, h): (f32, f32),
    time_ms: f64,
) -> Option<Vec<Node>> {
    let filter = ids
        .find(from, id)
        .filter(|e| e.value().name() == "filter")?;
    let rec = Rec::outside(filter, sheet, ids, time_ms);
    let (x, y) = (0., 0.);
    rec.primitives(filter, RF { x, y, w, h })
}

impl<'a> Rec<'a> {
    /// The element's `filter` around `ops`; its bounding box is `object`. None when it
    /// does nothing.
    pub(super) fn filter_op(
        &self,
        s: &Style,
        object: Option<RF>,
        ctm: &Aff,
        ops: &[DrawOp],
    ) -> Option<DrawOp> {
        let color = css::to_paint(s.color);
        let functions = crate::filters::parse(s.filter.as_deref()?, s.font_size(), color)?;
        let nodes = crate::filters::nodes(&functions, &mut |id| {
            let filter = self.find_id(id).filter(|e| e.value().name() == "filter")?;
            self.primitives(filter, object?)
        })?;
        let space = self
            .mats(ctm)
            .iter()
            .fold(Matrix::translate(0., 0.), |m, p| {
                crate::paint2::shape::m44_concat(&m, p)
            });
        let graph = Graph { nodes, space };
        Some(DrawOp::Filter(Box::new(FilterOp::new(
            Kind::Graph(Arc::new(graph)),
            ops_bounds(ops),
            ops.to_vec(),
        ))))
    }

    /// The filter's primitives on an element whose reference box is `object`; None without
    /// any.
    fn primitives(&self, filter: ElementRef<'a>, object: RF) -> Option<Vec<Node>> {
        let host = self.resource_style(&filter)?;
        let viewport = self.viewport.get();
        let region = clip::region(&filter, "filterUnits", object, viewport);
        let boxed = filter.value().attr("primitiveUnits") == Some("objectBoundingBox");
        // what a primitive's lengths are of
        let unit = if boxed {
            (object.w, object.h)
        } else {
            (1., 1.)
        };
        let mut nodes: Vec<Node> = Vec::new();
        let mut subregions: Vec<RF> = Vec::new();
        let mut names: HashMap<&str, usize> = HashMap::new();
        for el in filter.children().filter_map(ElementRef::wrap) {
            let name = el.value().name();
            if !name.starts_with("fe") {
                continue;
            }
            let s = self.style(&el, &host, &self.animations(&el).0);
            let last = match nodes.len() {
                0 => Input::Source,
                n => Input::Node(n - 1),
            };
            let named = |e: &ElementRef, k: &str| match e.value().attr(k).map(str::trim) {
                Some("SourceGraphic") => Input::Source,
                Some("SourceAlpha") => Input::SourceAlpha,
                Some(r) => names.get(r).map_or(last, |i| Input::Node(*i)),
                None => last,
            };
            let inputs = match name {
                "feMerge" => el
                    .children()
                    .filter_map(ElementRef::wrap)
                    .filter(|c| c.value().name() == "feMergeNode")
                    .map(|c| named(&c, "in"))
                    .collect(),
                "feFlood" | "feTurbulence" => Vec::new(),
                "feBlend" | "feComposite" | "feDisplacementMap" => {
                    vec![named(&el, "in"), named(&el, "in2")]
                }
                _ => vec![named(&el, "in")],
            };
            // DefaultFilterPrimitiveSubregion: the whole region, or what its inputs cover
            // when all of them are primitives
            let own: Option<Vec<RF>> = inputs
                .iter()
                .map(|i| match i {
                    Input::Node(j) => Some(subregions[*j]),
                    _ => None,
                })
                .collect();
            let mut sub = own
                .and_then(|r| r.into_iter().reduce(RF::union))
                .unwrap_or(region);
            let side = |k: &str, base: f32, size: f32, basis: f32| {
                let l = length(el.value().attr(k)?)?;
                Some(match l {
                    Len::Pct(p) if boxed => base + p / 100. * size,
                    l if boxed => base + l.resolve(1.) * size,
                    l => l.resolve(basis),
                })
            };
            sub.x = side("x", object.x, object.w, viewport.0).unwrap_or(sub.x);
            sub.y = side("y", object.y, object.h, viewport.1).unwrap_or(sub.y);
            sub.w = side("width", 0., object.w, viewport.0).unwrap_or(sub.w);
            sub.h = side("height", 0., object.h, viewport.1).unwrap_or(sub.h);
            subregions.push(sub);
            if let Some(r) = el.value().attr("result") {
                names.insert(r.trim(), nodes.len());
            }
            let flood = |c: &Paint| {
                let c = match c {
                    Paint::Color(c) => *c,
                    Paint::Current => s.color,
                    _ => [0., 0., 0., 1.],
                };
                let mut color = css::to_paint(c);
                color.a = c[3] * s.flood_opacity;
                color
            };
            let prim = match name {
                "feGaussianBlur" => {
                    let (x, y) = pair(&el, "stdDeviation", 0.);
                    Prim::Blur(x.max(0.) * unit.0, y.max(0.) * unit.1)
                }
                "feDropShadow" => {
                    let (x, y) = pair(&el, "stdDeviation", 2.);
                    Prim::DropShadow {
                        dx: number(&el, "dx", 2.) * unit.0,
                        dy: number(&el, "dy", 2.) * unit.1,
                        sx: x.max(0.) * unit.0,
                        sy: y.max(0.) * unit.1,
                        color: flood(&s.flood_color),
                    }
                }
                "feOffset" => Prim::Offset(
                    number(&el, "dx", 0.) * unit.0,
                    number(&el, "dy", 0.) * unit.1,
                ),
                "feFlood" => Prim::Flood(flood(&s.flood_color)),
                "feMerge" => Prim::Merge,
                "feBlend" => {
                    let mode = el.value().attr("mode").unwrap_or("normal");
                    Prim::Blend(BlendMode::parse(mode).unwrap_or(BlendMode::Over))
                }
                "feComposite" => match el.value().attr("operator").unwrap_or("over") {
                    "arithmetic" => {
                        Prim::Arithmetic(["k1", "k2", "k3", "k4"].map(|k| number(&el, k, 0.)))
                    }
                    v => Prim::Blend(operator(v)),
                },
                "feColorMatrix" => Prim::Matrix(color_matrix(&el)),
                "feComponentTransfer" => {
                    let mut t = Box::new([std::array::from_fn(|i| i as u8); 4]);
                    for f in el.children().filter_map(ElementRef::wrap) {
                        let i = match f.value().name() {
                            "feFuncR" => 0,
                            "feFuncG" => 1,
                            "feFuncB" => 2,
                            "feFuncA" => 3,
                            _ => continue,
                        };
                        t[i] = transfer(&f);
                    }
                    Prim::Transfer(t)
                }
                "feTurbulence" => {
                    let frequency = pair(&el, "baseFrequency", 0.);
                    if frequency.0 < 0. || frequency.1 < 0. {
                        Prim::Merge
                    } else {
                        Prim::Turbulence(Turbulence {
                            fractal: el.value().attr("type") == Some("fractalNoise"),
                            frequency,
                            // FETurbulence caps them at what 8 bits can show
                            octaves: number(&el, "numOctaves", 1.).clamp(0., 9.) as u32,
                            seed: number(&el, "seed", 0.),
                            stitch: (el.value().attr("stitchTiles") == Some("stitch"))
                                .then(|| (sub.w.trunc(), sub.h.trunc())),
                        })
                    }
                }
                "feMorphology" => {
                    let (x, y) = pair(&el, "radius", 0.);
                    let (rx, ry) = if x < 0. || y < 0. { (0., 0.) } else { (x, y) };
                    Prim::Morphology {
                        dilate: el.value().attr("operator") == Some("dilate"),
                        rx: rx * unit.0,
                        ry: ry * unit.1,
                    }
                }
                "feDisplacementMap" => {
                    let channel = |k: &str| match el.value().attr(k) {
                        Some("R") => 0,
                        Some("G") => 1,
                        Some("B") => 2,
                        _ => 3,
                    };
                    Prim::Displacement {
                        scale: number(&el, "scale", 0.),
                        x: channel("xChannelSelector"),
                        y: channel("yChannelSelector"),
                    }
                }
                // one the engine doesn't run passes its input on
                _ => Prim::Merge,
            };
            let crop = if sub.is_empty() {
                Some(region)
            } else {
                region.common(&sub)
            };
            let crop = crop.unwrap_or_default();
            nodes.push(Node {
                prim,
                inputs,
                crop: Some(Rect {
                    left: crop.x,
                    top: crop.y,
                    right: crop.right(),
                    bottom: crop.bottom(),
                }),
                linear: s.linear_filters,
            });
        }
        (!nodes.is_empty()).then_some(nodes)
    }
}
