//! CSS transforms as Blink builds them: TransformOperations::Apply on a gfx::Transform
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
    pub fn invert(&self) -> Option<Affine> {
        let m = self;
        let det = m.a * m.d - m.b * m.c;
        if det.abs() < 1e-12 {
            return None;
        }
        Some(Affine {
            a: m.d / det,
            b: -m.b / det,
            c: -m.c / det,
            d: m.a / det,
            e: (m.c * m.f - m.d * m.e) / det,
            f: (m.b * m.e - m.a * m.f) / det,
        })
    }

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

/// A 4×4 matrix, rows first, for column vectors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [[f64; 4]; 4]);

impl From<Affine> for Mat4 {
    fn from(m: Affine) -> Mat4 {
        Mat4([
            [m.a, m.c, 0., m.e],
            [m.b, m.d, 0., m.f],
            [0., 0., 1., 0.],
            [0., 0., 0., 1.],
        ])
    }
}

impl Mat4 {
    pub const I: Mat4 = Mat4([
        [1., 0., 0., 0.],
        [0., 1., 0., 0.],
        [0., 0., 1., 0.],
        [0., 0., 0., 1.],
    ]);

    /// self · m (m applies first).
    pub fn then(&self, m: &Mat4) -> Mat4 {
        let at = |r: usize, c: usize| (0..4).map(|k| self.0[r][k] * m.0[k][c]).sum();
        Mat4([0, 1, 2, 3].map(|r| [0, 1, 2, 3].map(|c| at(r, c))))
    }

    /// gfx::Transform::RotateAbout; None for an axis of no length.
    fn rotate(x: f64, y: f64, z: f64, degrees: f64) -> Option<Mat4> {
        let l = (x * x + y * y + z * z).sqrt();
        if l == 0. || !l.is_finite() {
            return None;
        }
        let (x, y, z) = (x / l, y / l, z / l);
        let (s, c) = sin_cos_degrees(degrees);
        let t = 1. - c;
        Some(Mat4([
            [t * x * x + c, t * x * y - s * z, t * x * z + s * y, 0.],
            [t * x * y + s * z, t * y * y + c, t * y * z - s * x, 0.],
            [t * x * z - s * y, t * y * z + s * x, t * z * z + c, 0.],
            [0., 0., 0., 1.],
        ]))
    }

    /// Transform::ApplyPerspectiveDepth, a depth under 1px counting as 1px.
    pub fn perspective(depth: f64) -> Mat4 {
        let mut m = Mat4::I;
        m.0[3][2] = -1. / depth.max(1.);
        m
    }

    pub fn translate(x: f64, y: f64) -> Mat4 {
        Affine::translate(x, y).into()
    }

    /// translate(x, y) · self · translate(−x, −y)
    pub fn about(&self, x: f64, y: f64) -> Mat4 {
        Mat4::translate(x, y)
            .then(self)
            .then(&Mat4::translate(-x, -y))
    }

    /// The matrix when it keeps the plane in itself, moving along z at most.
    pub fn in_plane(&self) -> Option<Affine> {
        let m = &self.0;
        let flat = m[0][2] == 0.
            && m[1][2] == 0.
            && m[2][0] == 0.
            && m[2][1] == 0.
            && m[3] == [0., 0., 0., 1.];
        flat.then_some(Affine {
            a: m[0][0],
            b: m[1][0],
            c: m[0][1],
            d: m[1][1],
            e: m[0][3],
            f: m[1][3],
        })
    }

    /// How it shows the z = 0 plane: the third row and column dropped.
    pub fn flat(&self) -> Proj {
        let m = &self.0;
        Proj([0, 1, 3].map(|r| [m[r][0], m[r][1], m[r][3]]))
    }

    /// The depth (x, y, 0) ends at.
    pub fn depth(&self, x: f64, y: f64) -> f64 {
        let row = |r: usize| self.0[r][0] * x + self.0[r][1] * y + self.0[r][3];
        row(2) / row(3)
    }

    /// gfx::Transform::IsBackFaceVisible.
    pub fn shows_back(&self) -> bool {
        let rest: Vec<usize> = vec![0, 1, 2, 3];
        self.minor(&rest, &rest) * self.flat().det() < 0.
    }

    fn minor(&self, rows: &[usize], cols: &[usize]) -> f64 {
        let Some((&r, rows)) = rows.split_first() else {
            return 1.;
        };
        let mut sum = 0.;
        for (i, &c) in cols.iter().enumerate() {
            let others: Vec<usize> = cols.iter().copied().filter(|&o| o != c).collect();
            let sign = if i % 2 == 0 { 1. } else { -1. };
            sum += sign * self.0[r][c] * self.minor(rows, &others);
        }
        sum
    }
}

/// A projective map of the plane, rows first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Proj(pub [[f64; 3]; 3]);

impl Proj {
    /// From an SkMatrix.
    pub fn from_sk(m: &[f32; 9]) -> Proj {
        Proj([0, 3, 6].map(|r| [m[r] as f64, m[r + 1] as f64, m[r + 2] as f64]))
    }

    /// The matrix as an Affine; None with perspective.
    pub fn affine(&self) -> Option<Affine> {
        let m = &self.0;
        let w = m[2][2];
        (m[2][0] == 0. && m[2][1] == 0. && w != 0.).then(|| Affine {
            a: m[0][0] / w,
            b: m[1][0] / w,
            c: m[0][1] / w,
            d: m[1][1] / w,
            e: m[0][2] / w,
            f: m[1][2] / w,
        })
    }

    /// self · m (m applies first).
    pub fn then(&self, m: &Proj) -> Proj {
        let at = |r: usize, c: usize| (0..3).map(|k| self.0[r][k] * m.0[k][c]).sum();
        Proj([0, 1, 2].map(|r| [0, 1, 2].map(|c| at(r, c))))
    }

    fn det(&self) -> f64 {
        let m = &self.0;
        m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0])
    }

    pub fn invert(&self) -> Option<Proj> {
        let d = self.det();
        if d == 0. || !d.is_finite() {
            return None;
        }
        let m = &self.0;
        let co = |r: usize, c: usize| {
            let (a, b) = ((r + 1) % 3, (r + 2) % 3);
            let (e, f) = ((c + 1) % 3, (c + 2) % 3);
            m[a][e] * m[b][f] - m[a][f] * m[b][e]
        };
        Some(Proj([0, 1, 2].map(|r| [0, 1, 2].map(|c| co(c, r) / d))))
    }

    /// The point (x, y) lands on; None behind the eye.
    pub fn map(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let row = |r: usize| self.0[r][0] * x + self.0[r][1] * y + self.0[r][2];
        let w = row(2);
        (w > 1e-9).then(|| (row(0) / w, row(1) / w))
    }

    /// The box (left, top, right, bottom) around a mapped one; None when some of it is
    /// behind the eye.
    pub fn map_box(&self, [l, t, r, b]: [f32; 4]) -> Option<[f32; 4]> {
        let mut out = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for (x, y) in [(l, t), (r, t), (l, b), (r, b)] {
            let (x, y) = self.map(x as f64, y as f64)?;
            let (x, y) = (x as f32, y as f32);
            out = [out[0].min(x), out[1].min(y), out[2].max(x), out[3].max(y)];
        }
        Some(out)
    }

    /// The affine map closest to it around (x, y).
    pub fn near(&self, x: f64, y: f64) -> Option<Affine> {
        let (px, py) = self.map(x, y)?;
        let m = &self.0;
        let w = m[2][0] * x + m[2][1] * y + m[2][2];
        let d = |r: usize, c: usize, p: f64| (m[r][c] - p * m[2][c]) / w;
        let (a, b, c, d) = (d(0, 0, px), d(1, 0, py), d(0, 1, px), d(1, 1, py));
        Some(Affine {
            a,
            b,
            c,
            d,
            e: px - a * x - c * y,
            f: py - b * x - d * y,
        })
    }
}

/// The `transform` list as one matrix, without the origin, for a `w`×`h` reference box.
/// None when a function isn't understood (Blink drops the declaration) or the list leaves
/// the plane (`parse_3d`).
pub fn parse(v: &str, w: f32, h: f32, font_size: f32) -> Option<Affine> {
    parse_3d(v, w, h, font_size)?.in_plane()
}

/// The `translate`, `rotate` or `scale` property as a transform function: Some(None) for
/// `none`, None when it isn't understood.
pub fn individual(k: &str, v: &str) -> Option<Option<String>> {
    if v == "none" {
        return Some(None);
    }
    let t = value::tokens(v);
    let t: Vec<&str> = t.iter().map(|t| t.as_str()).collect();
    let f = match (k, &t[..]) {
        ("translate", [x]) => format!("translate({x})"),
        ("translate", [x, y]) => format!("translate({x}, {y})"),
        ("translate", [x, y, z]) => format!("translate3d({x}, {y}, {z})"),
        ("rotate", [a]) => format!("rotate({a})"),
        ("rotate", [axis @ ("x" | "y" | "z"), a] | [a, axis @ ("x" | "y" | "z")]) => match *axis {
            "x" => format!("rotateX({a})"),
            "y" => format!("rotateY({a})"),
            _ => format!("rotate3d(0, 0, 1, {a})"),
        },
        ("rotate", [x, y, z, a]) => format!("rotate3d({x}, {y}, {z}, {a})"),
        ("scale", [x]) => format!("scale({x})"),
        ("scale", [x, y]) => format!("scale({x}, {y})"),
        ("scale", [x, y, z]) => format!("scale3d({x}, {y}, {z})"),
        _ => return None,
    };
    parse_3d(&f, 1., 1., 16.).map(|_| Some(f))
}

/// Whether a transform has a 3D function, even one that moves nothing
/// (TransformOperations::Has3DOperation).
pub fn names_3d(v: &str) -> bool {
    [
        "translateZ(",
        "translate3d(",
        "scaleZ(",
        "scale3d(",
        "rotateX(",
        "rotateY(",
        "rotate3d(",
        "matrix3d(",
        "perspective(",
    ]
    .iter()
    .any(|f| v.contains(f))
}

/// `parse` with the third dimension. None when a function isn't understood.
pub fn parse_3d(v: &str, w: f32, h: f32, font_size: f32) -> Option<Mat4> {
    let mut m = Mat4::I;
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
        let num = |i: usize| {
            let a = args.get(i)?;
            match a.strip_suffix('%') {
                Some(p) => value::number(p).map(|n| n / 100.),
                None => value::number(a),
            }
        };
        let z = |v: f64, row: usize| {
            let mut m = Mat4::I;
            m.0[2][row] = v;
            m
        };
        let solid = match name {
            "translateZ" => Some(z(length(args[0], 0., font_size)?, 3)),
            "translate3d" => Some(z(length(args.get(2)?, 0., font_size)?, 3)),
            "scaleZ" => Some(z(num(0)?, 2)),
            "scale3d" => Some(z(num(2)?, 2)),
            "rotateX" => Some(Mat4::rotate(1., 0., 0., angle(args[0])?)?),
            "rotateY" => Some(Mat4::rotate(0., 1., 0., angle(args[0])?)?),
            "rotate3d" => {
                let turn = angle(args.get(3)?)?;
                Some(Mat4::rotate(num(0)?, num(1)?, num(2)?, turn).unwrap_or(Mat4::I))
            }
            "perspective" if args[0] == "none" => Some(Mat4::I),
            "perspective" => Some(Mat4::perspective(length(args[0], 0., font_size)?)),
            "matrix3d" => {
                let mut m = Mat4::I;
                for (i, a) in args.iter().enumerate().take(16) {
                    m.0[i % 4][i / 4] = value::number(a)?;
                }
                (args.len() == 16).then_some(m)?.into()
            }
            _ => None,
        };
        let op = match name {
            "translateZ" | "scaleZ" | "rotateX" | "rotateY" | "rotate3d" | "perspective"
            | "matrix3d" => Affine::I,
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
        m = m.then(&Mat4::from(op));
        if let Some(op) = solid {
            m = m.then(&op);
        }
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
        assert_eq!(m("perspective(100px) translateZ(50px)"), None);
        assert_eq!(m("spin(10deg)"), None);
    }

    #[test]
    fn perspective_shrinks_what_is_farther() {
        let m = |v: &str| parse_3d(v, 100., 50., 16.).unwrap();
        // twice as near doubles it
        let near = m("perspective(100px) translateZ(50px)").flat();
        assert_eq!(near.map(10., 20.), Some((20., 40.)));
        let turned = m("perspective(100px) rotateY(60deg)");
        let (x, _) = turned.flat().map(10., 0.).unwrap();
        assert!((x - 5. / (1. + 10. * 0.75f64.sqrt() / 100.)).abs() < 1e-9);
        let back = turned.flat().invert().unwrap().map(x, 0.).unwrap();
        assert!((back.0 - 10.).abs() < 1e-9);
        // a plane past the eye shows nothing
        assert_eq!(
            m("perspective(100px) translateZ(150px)").flat().map(0., 0.),
            None
        );
    }

    #[test]
    fn a_half_turn_shows_the_back_and_a_mirror_does_not() {
        let back = |v: &str| parse_3d(v, 100., 50., 16.).unwrap().shows_back();
        assert!(back("rotateY(180deg)") && back("perspective(900px) rotateX(120deg)"));
        assert!(!back("scaleX(-1)") && !back("rotateY(60deg)") && !back("rotate(180deg)"));
        assert!(!back("rotateY(180deg) rotateY(180deg)"));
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
