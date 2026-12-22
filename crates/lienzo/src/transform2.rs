//! CSS 2D transforms as Blink builds them: TransformOperations::Apply on a gfx::Transform
//! (doubles, each function post-multiplied), transform-origin resolved against the
//! reference box (the border box), and the cc transform node's
//! translate(origin) · M · translate(−origin), handed to Skia as a float SkMatrix.

use crate::value::{self, Len};

/// A 2D affine matrix in gfx::Transform's double precision: x' = a·x + c·y + e,
/// y' = b·x + d·y + f.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
}

impl Affine {
    pub const I: Affine = Affine {
        a: 1.,
        b: 0.,
        c: 0.,
        d: 1.,
        e: 0.,
        f: 0.,
    };

    pub fn translate(x: f64, y: f64) -> Affine {
        Affine {
            e: x,
            f: y,
            ..Affine::I
        }
    }

    /// self · m (m applies first), as gfx::Transform::PreConcat.
    pub fn then(&self, m: &Affine) -> Affine {
        Affine {
            a: self.a * m.a + self.c * m.b,
            b: self.b * m.a + self.d * m.b,
            c: self.a * m.c + self.c * m.d,
            d: self.b * m.c + self.d * m.d,
            e: self.a * m.e + self.c * m.f + self.e,
            f: self.b * m.e + self.d * m.f + self.f,
        }
    }

    pub fn is_translate(&self) -> bool {
        self.a == 1. && self.b == 0. && self.c == 0. && self.d == 1.
    }

    pub fn map(&self, x: f64, y: f64) -> (f64, f64) {
        (
            self.a * x + self.c * y + self.e,
            self.b * x + self.d * y + self.f,
        )
    }

    /// The SkMatrix (row-major floats) cc's ConcatOp carries.
    pub fn to_sk(&self) -> [f32; 9] {
        [
            self.a as f32,
            self.c as f32,
            self.e as f32,
            self.b as f32,
            self.d as f32,
            self.f as f32,
            0.,
            0.,
            1.,
        ]
    }
}

/// gfx::SinCosDegrees: exact values at multiples of 90°.
fn sin_cos_degrees(deg: f64) -> (f64, f64) {
    let n = deg / 90.;
    if n == n.trunc() {
        return match (n as i64).rem_euclid(4) {
            0 => (0., 1.),
            1 => (1., 0.),
            2 => (0., -1.),
            _ => (-1., 0.),
        };
    }
    let r = deg.to_radians();
    (r.sin(), r.cos())
}

/// An angle in degrees (deg, rad, grad, turn; a bare 0).
pub(crate) fn angle(s: &str) -> Option<f64> {
    let s = s.trim();
    if s.contains('(') {
        return match value::parse_len(&degrees_as_px(s), 0.)? {
            Len::Px(d) => Some(d as f64),
            _ => None,
        };
    }
    let num = |t: &str| t.trim().parse::<f64>().ok();
    if let Some(v) = s.strip_suffix("deg") {
        return num(v);
    }
    if let Some(v) = s.strip_suffix("grad") {
        return num(v).map(|g| g * 0.9);
    }
    if let Some(v) = s.strip_suffix("rad") {
        return num(v).map(f64::to_degrees);
    }
    if let Some(v) = s.strip_suffix("turn") {
        return num(v).map(|t| t * 360.);
    }
    num(s).filter(|v| *v == 0.)
}

/// `s` with every angle in it as that many degrees in px, so that lengths' calc() works
/// it out.
pub(crate) fn degrees_as_px(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(start) = rest.find(|c: char| c.is_ascii_digit() || c == '.') {
        let tail = &rest[start..];
        let end = tail
            .find(|c: char| !c.is_ascii_alphanumeric() && c != '.')
            .unwrap_or(tail.len());
        let number = &tail[..end];
        out.push_str(&rest[..start]);
        // a number without a unit is a factor
        let has_unit = number.ends_with(|c: char| c.is_ascii_alphabetic());
        match angle(number).filter(|_| has_unit) {
            Some(d) => out.push_str(&format!("{d}px")),
            None => out.push_str(number),
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// FloatValueForLength: a percentage of `basis` in float.
fn length(s: &str, basis: f32, font_size: f32) -> Option<f64> {
    match value::parse_len(s, font_size)? {
        Len::Px(v) => Some(v as f64),
        Len::Pct(p) => Some((p * basis / 100.) as f64),
        Len::Calc(p, px) => Some((p * basis / 100. + px) as f64),
        Len::Auto | Len::Size(_) => None,
    }
}

/// The `transform` list as one matrix, without the origin, for a `w`×`h` reference box.
/// None when a function isn't understood (Blink drops the declaration).
pub fn parse(v: &str, w: f32, h: f32, font_size: f32) -> Option<Affine> {
    let mut m = Affine::I;
    let mut rest = v.trim();
    while !rest.is_empty() {
        let open = rest.find('(')?;
        // the parenthesis that closes this function (its arguments may nest calc(), min()…)
        let mut depth = 0;
        let mut close = None;
        for (i, ch) in rest[open..].char_indices() {
            match ch {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(open + i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let close = close?;
        let name = rest[..open].trim();
        let owned = crate::value::split_top(&rest[open + 1..close], ',');
        let args: Vec<&str> = owned.iter().map(|a| a.trim()).collect();
        rest = rest[close + 1..].trim_start();
        let num = |i: usize| args.get(i).and_then(|a| value::number(a));
        let op = match name {
            // without perspective, moving or scaling along z changes nothing
            "translateZ" => length(args[0], 0., font_size).map(|_| Affine::I)?,
            "scaleZ" => num(0).map(|_| Affine::I)?,
            "translate" | "translate3d" => Affine::translate(
                length(args[0], w, font_size)?,
                args.get(1).map_or(Some(0.), |a| length(a, h, font_size))?,
            ),
            "translateX" => Affine::translate(length(args[0], w, font_size)?, 0.),
            "translateY" => Affine::translate(0., length(args[0], h, font_size)?),
            "scale" | "scale3d" => {
                let sx = num(0)?;
                Affine {
                    a: sx,
                    d: num(1).unwrap_or(sx),
                    ..Affine::I
                }
            }
            "scaleX" => Affine {
                a: num(0)?,
                ..Affine::I
            },
            "scaleY" => Affine {
                d: num(0)?,
                ..Affine::I
            },
            "rotate" | "rotateZ" => {
                let (s, c) = sin_cos_degrees(angle(args[0])?);
                Affine {
                    a: c,
                    b: s,
                    c: -s,
                    d: c,
                    ..Affine::I
                }
            }
            "skew" => {
                let ax = angle(args[0])?;
                let ay = args.get(1).map_or(Some(0.), |a| angle(a))?;
                Affine {
                    c: ax.to_radians().tan(),
                    b: ay.to_radians().tan(),
                    ..Affine::I
                }
            }
            "skewX" => Affine {
                c: angle(args[0])?.to_radians().tan(),
                ..Affine::I
            },
            "skewY" => Affine {
                b: angle(args[0])?.to_radians().tan(),
                ..Affine::I
            },
            "matrix" => Affine {
                a: num(0)?,
                b: num(1)?,
                c: num(2)?,
                d: num(3)?,
                e: num(4)?,
                f: num(5)?,
            },
            _ => return None,
        };
        m = m.then(&op);
    }
    Some(m)
}

/// transform-origin against a `w`×`h` box (default 50% 50%).
pub fn origin(v: Option<&str>, w: f32, h: f32, font_size: f32) -> (f64, f64) {
    let toks: Vec<String> = v.map(value::tokens).unwrap_or_default();
    let (mut x, mut y) = ((w * 0.5) as f64, (h * 0.5) as f64);
    let kw = |t: &str, horizontal: bool| -> Option<f64> {
        Some(match t {
            "left" if horizontal => 0.,
            "right" if horizontal => w as f64,
            "top" if !horizontal => 0.,
            "bottom" if !horizontal => h as f64,
            "center" => {
                if horizontal {
                    (w * 0.5) as f64
                } else {
                    (h * 0.5) as f64
                }
            }
            _ => return None,
        })
    };
    match toks.as_slice() {
        [] => {}
        [a] => {
            if let Some(v) = kw(a, false).filter(|_| a == "top" || a == "bottom") {
                y = v;
            } else if let Some(v) = kw(a, true).or_else(|| length(a, w, font_size)) {
                x = v;
            }
        }
        [a, b, ..] => {
            // a vertical keyword first swaps the pair
            let (a, b) = if a == "top" || a == "bottom" || b == "left" || b == "right" {
                (b, a)
            } else {
                (a, b)
            };
            x = kw(a, true).or_else(|| length(a, w, font_size)).unwrap_or(x);
            y = kw(b, false)
                .or_else(|| length(b, h, font_size))
                .unwrap_or(y);
        }
    }
    (x, y)
}

/// The cc transform node's matrix: translate(origin) · M · translate(−origin).
pub fn about_origin(m: &Affine, ox: f64, oy: f64) -> Affine {
    Affine::translate(ox, oy)
        .then(m)
        .then(&Affine::translate(-ox, -oy))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translate_percentages_of_the_border_box() {
        let m = parse("translate(-50%, -50%)", 101., 26., 16.).unwrap();
        assert_eq!((m.e, m.f), (-50.5, -13.));
        assert!(m.is_translate());
        let m = parse("translateY(-50%) translateX(2em)", 10., 33., 10.).unwrap();
        assert_eq!((m.e, m.f), (20., -16.5));
    }

    #[test]
    fn functions_that_only_move_along_z_change_nothing_flat() {
        let m = |v: &str| parse(v, 100., 50., 16.);
        assert_eq!(m("translateZ(0)"), Some(Affine::I));
        assert_eq!(m("translate3d(10px, 20%, 5px)"), m("translate(10px, 20%)"));
        assert_eq!(m("scale3d(2, 3, 4) scaleZ(9)"), m("scale(2, 3)"));
        assert_eq!(m("scale(calc(1 / 4))"), m("scale(.25)"));
        assert_eq!(m("rotateX(10deg)"), None);
    }

    #[test]
    fn functions_compose_left_to_right() {
        // rotate(90deg) translateX(10px): the translation happens in the rotated frame
        let m = parse("rotate(90deg) translateX(10px)", 0., 0., 16.).unwrap();
        assert_eq!(m.map(0., 0.), (0., 10.));
        let m = parse("scale(2) translate(3px,4px)", 0., 0., 16.).unwrap();
        assert_eq!(m.map(1., 1.), (8., 10.));
    }

    #[test]
    fn rotation_about_the_center() {
        let m = parse("rotate(180deg)", 20., 10., 16.).unwrap();
        let (ox, oy) = origin(None, 20., 10., 16.);
        let t = about_origin(&m, ox, oy);
        assert_eq!(t.map(0., 0.), (20., 10.));
        assert_eq!(origin(Some("left top"), 20., 10., 16.), (0., 0.));
        assert_eq!(origin(Some("bottom 25%"), 20., 10., 16.), (5., 10.));
    }

    #[test]
    fn unknown_functions_drop_the_declaration() {
        assert!(parse("perspective(100px)", 1., 1., 16.).is_none());
        assert_eq!(angle("0.25turn"), Some(90.));
    }
}
