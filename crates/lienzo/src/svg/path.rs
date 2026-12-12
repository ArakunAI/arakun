//! SVG geometry as Blink builds it: path data through SVGPathStringSource and SVGPathBuilder
//! into an SkPathBuilder (quads stay quads, arcs become conics in SkPathBuilder::arcTo),
//! numbers through Blink's float GenericParseNumber (not correctly rounded: the decimals are
//! accumulated digit by digit in float), point lists, and the shapes' own paths.

use crate::paint2::matrix::Matrix;
use crate::raster::{FillRule, Path, Point};

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\n' | b'\r' | b'\x0c')
}

/// A cursor over SVG micro-syntax.
pub struct Cursor<'a> {
    pub s: &'a [u8],
    pub i: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(s: &'a str) -> Cursor<'a> {
        Cursor {
            s: s.as_bytes(),
            i: 0,
        }
    }
    pub fn done(&self) -> bool {
        self.i >= self.s.len()
    }
    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }
    /// SkipOptionalSVGSpaces
    pub fn skip_spaces(&mut self) {
        while self.peek().is_some_and(is_space) {
            self.i += 1;
        }
    }
    /// SkipOptionalSVGSpacesOrDelimiter(',')
    pub fn skip_spaces_or_comma(&mut self) {
        self.skip_spaces();
        if self.peek() == Some(b',') {
            self.i += 1;
            self.skip_spaces();
        }
    }

    /// ParseNumber (kAllowLeadingAndTrailingWhitespace): GenericParseNumber<float>.
    pub fn number(&mut self) -> Option<f32> {
        self.skip_spaces();
        let s = self.s;
        let mut i = self.i;
        let mut sign = 1f32;
        match s.get(i) {
            Some(b'+') => i += 1,
            Some(b'-') => {
                i += 1;
                sign = -1.
            }
            _ => {}
        }
        if !s.get(i).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
            return None;
        }
        let start = i;
        while s.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        // the integer part, built right to left
        let mut integer = 0f32;
        let mut mult = 1f32;
        for k in (start..i).rev() {
            integer += mult * (s[k] - b'0') as f32;
            mult *= 10.;
        }
        if !integer.is_finite() {
            return None;
        }
        let mut decimal = 0f32;
        if s.get(i) == Some(&b'.') {
            i += 1;
            if !s.get(i).is_some_and(u8::is_ascii_digit) {
                return None;
            }
            let mut frac = 1f32;
            while let Some(d) = s.get(i).filter(|c| c.is_ascii_digit()) {
                frac *= 0.1f32;
                decimal += (d - b'0') as f32 * frac;
                i += 1;
            }
        }
        let mut number = integer + decimal;
        number *= sign;
        if s.len() > i + 1 && (s[i] == b'e' || s[i] == b'E') && s[i + 1] != b'x' && s[i + 1] != b'm'
        {
            i += 1;
            let mut neg = false;
            match s.get(i) {
                Some(b'+') => i += 1,
                Some(b'-') => {
                    i += 1;
                    neg = true
                }
                _ => {}
            }
            if !s.get(i).is_some_and(u8::is_ascii_digit) {
                return None;
            }
            let mut exponent = 0f32;
            while let Some(d) = s.get(i).filter(|c| c.is_ascii_digit()) {
                exponent *= 10.;
                exponent += (d - b'0') as f32;
                i += 1;
            }
            if neg {
                exponent = -exponent;
            }
            if exponent > 38. {
                return None;
            }
            if exponent != 0. {
                number *= 10f64.powf(exponent as f64) as f32;
            }
        }
        if !number.is_finite() {
            return None;
        }
        self.i = i;
        self.skip_spaces_or_comma();
        Some(number)
    }

    /// ParseArcFlag: a single '0' or '1', then optional spaces or a comma.
    fn flag(&mut self) -> Option<bool> {
        let f = match self.peek()? {
            b'0' => false,
            b'1' => true,
            _ => return None,
        };
        self.i += 1;
        self.skip_spaces_or_comma();
        Some(f)
    }
}

/// A list of numbers (viewBox, stroke-dasharray as an attribute, keySplines…).
pub fn numbers(s: &str) -> Vec<f32> {
    let mut c = Cursor::new(s);
    let mut out = Vec::new();
    c.skip_spaces();
    while !c.done() {
        match c.number() {
            Some(v) => out.push(v),
            None => break,
        }
    }
    out
}

/// SVGPointList::Parse: pairs of numbers; a dangling coordinate ends the list.
pub fn points(s: &str) -> Vec<Point> {
    let mut c = Cursor::new(s);
    let mut out = Vec::new();
    c.skip_spaces();
    while !c.done() {
        let Some(x) = c.number() else { break };
        let Some(y) = c.number() else { break };
        out.push(Point::new(x, y));
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Seg {
    Close,
    MoveAbs,
    MoveRel,
    LineAbs,
    LineRel,
    CubicAbs,
    CubicRel,
    QuadAbs,
    QuadRel,
    ArcAbs,
    ArcRel,
    HAbs,
    HRel,
    VAbs,
    VRel,
    SmoothCubicAbs,
    SmoothCubicRel,
    SmoothQuadAbs,
    SmoothQuadRel,
}

fn seg_of(c: u8) -> Option<Seg> {
    use Seg::*;
    Some(match c {
        b'Z' | b'z' => Close,
        b'M' => MoveAbs,
        b'm' => MoveRel,
        b'L' => LineAbs,
        b'l' => LineRel,
        b'C' => CubicAbs,
        b'c' => CubicRel,
        b'Q' => QuadAbs,
        b'q' => QuadRel,
        b'A' => ArcAbs,
        b'a' => ArcRel,
        b'H' => HAbs,
        b'h' => HRel,
        b'V' => VAbs,
        b'v' => VRel,
        b'S' => SmoothCubicAbs,
        b's' => SmoothCubicRel,
        b'T' => SmoothQuadAbs,
        b't' => SmoothQuadRel,
        _ => return None,
    })
}

type P = Point;

fn add(a: P, b: P) -> P {
    P::new(a.x + b.x, a.y + b.y)
}

/// SkMatrix::setRotate(degrees): SkDegreesToRadians in float, sin/cos snapped to zero.
fn rotate(deg: f32) -> Matrix {
    let rad = deg * (std::f32::consts::PI / 180.);
    let snap = |v: f32| if v.abs() <= 1. / 65536. { 0. } else { v };
    let (s, c) = (snap(rad.sin()), snap(rad.cos()));
    Matrix([c, -s, 0., s, c, 0., 0., 0., 1.])
}

/// SkMatrix::mapPoints for an affine matrix: (x·sx + y·kx) + tx, no FMA.
pub fn map(m: &Matrix, p: P) -> P {
    let v = &m.0;
    P::new(
        p.x * v[0] + p.y * v[1] + v[2],
        p.x * v[3] + p.y * v[4] + v[5],
    )
}

/// SkPathBuilder::arcTo(rad, angle, arcSize, sweep, endPt): the SVG arc as conics.
pub fn arc_to(path: &mut Path, rad: P, angle: f32, large: bool, sweep: bool, end: P) {
    path.ensure_move();
    let start = *path.pts.last().unwrap();
    if rad.x == 0. || rad.y == 0. || start == end {
        path.line_to(end.x, end.y);
        return;
    }
    let (mut rx, mut ry) = (rad.x.abs(), rad.y.abs());
    let mid = P::new((start.x - end.x) * 0.5, (start.y - end.y) * 0.5);
    let tm = map(&rotate(-angle), mid);
    let (srx, sry) = (rx * rx, ry * ry);
    let (sx, sy) = (tm.x * tm.x, tm.y * tm.y);
    let mut radii_scale = sx / srx + sy / sry;
    if radii_scale > 1. {
        radii_scale = radii_scale.sqrt();
        rx *= radii_scale;
        ry *= radii_scale;
    }
    let scale = Matrix::scale_translate(1. / rx, 1. / ry, 0., 0.);
    // setScale + preRotate (preConcat skips an identity rotation)
    let pt = Matrix::concat(&scale, &rotate(-angle));
    let mut u0 = map(&pt, start);
    let mut u1 = map(&pt, end);
    let delta = P::new(u1.x - u0.x, u1.y - u0.y);
    let d = delta.x * delta.x + delta.y * delta.y;
    let sfs = (1. / d - 0.25f32).max(0.);
    let mut sf = sfs.sqrt();
    // kCCW != kLarge flips (Skia's sweep is kCW when the SVG flag is 1)
    if (!sweep) != large {
        sf = -sf;
    }
    let delta = P::new(delta.x * sf, delta.y * sf);
    let mut center = add(u0, u1);
    center = P::new(center.x * 0.5, center.y * 0.5);
    center = P::new(center.x - delta.y, center.y + delta.x);
    u0 = P::new(u0.x - center.x, u0.y - center.y);
    u1 = P::new(u1.x - center.x, u1.y - center.y);
    let theta1 = u0.y.atan2(u0.x);
    let theta2 = u1.y.atan2(u1.x);
    let pi = std::f32::consts::PI;
    let mut theta_arc = theta2 - theta1;
    if theta_arc < 0. && sweep {
        theta_arc += pi * 2.;
    } else if theta_arc > 0. && !sweep {
        theta_arc -= pi * 2.;
    }
    if theta_arc.abs() < pi / (1000. * 1000.) {
        path.line_to(end.x, end.y);
        return;
    }
    let rot = rotate(angle);
    let pt = rot.pre_scale(rx, ry);
    let segments = (theta_arc / (2. * pi / 3.)).abs().ceil() as i32;
    let theta_width = theta_arc / segments as f32;
    let t = (0.5 * theta_width).tan();
    if !t.is_finite() {
        return;
    }
    let mut start_theta = theta1;
    let w = (0.5 + theta_width.cos() * 0.5).sqrt();
    let is_int = |v: f32| v == v.floor();
    let expect_integers = (pi / 2. - theta_width.abs()).abs() <= 1. / 4096.
        && is_int(rx)
        && is_int(ry)
        && is_int(end.x)
        && is_int(end.y);
    let snap = |v: f32| if v.abs() <= 1. / 65536. { 0. } else { v };
    for _ in 0..segments {
        let end_theta = start_theta + theta_width;
        let (sin_e, cos_e) = (snap(end_theta.sin()), snap(end_theta.cos()));
        let p1 = add(P::new(cos_e, sin_e), center);
        let p0 = P::new(p1.x + t * sin_e, p1.y - t * cos_e);
        let mut m0 = map(&pt, p0);
        let mut m1 = map(&pt, p1);
        if expect_integers {
            // SkScalarRoundToScalar: floor(x + 0.5)
            for m in [&mut m0, &mut m1] {
                m.x = (m.x + 0.5).floor();
                m.y = (m.y + 0.5).floor();
            }
        }
        path.conic_to(m0.x, m0.y, m1.x, m1.y, w);
        start_theta = end_theta;
    }
    // the final point is the input point, whatever the rounding above did
    *path.pts.last_mut().unwrap() = end;
}

/// PathSegmentData: a parsed segment as SVGPathByteStream keeps it (relative operands stay
/// relative; H/V keep their one coordinate in the target point; an arc's radii are
/// `p1`, its angle `p2.x`).
#[derive(Clone, Copy, Debug)]
pub struct SegData {
    cmd: Seg,
    p1: P,
    p2: P,
    target: P,
    large: bool,
    sweep: bool,
}

/// SVGPathStringSource: the segments of path data. Parsing stops at the first error; the
/// segments before it are kept.
pub fn segments(d: &str) -> Vec<SegData> {
    let mut out = Vec::new();
    let mut c = Cursor::new(d);
    c.skip_spaces();
    let mut prev: Option<Seg> = None;
    while !c.done() {
        let look = c.s[c.i];
        let cmd = match (seg_of(look), prev) {
            (Some(s), None) => {
                if !matches!(s, Seg::MoveAbs | Seg::MoveRel) {
                    break;
                }
                c.i += 1;
                s
            }
            (Some(s), Some(_)) => {
                c.i += 1;
                s
            }
            (None, None) => break,
            (None, Some(p)) => {
                // an implicit command: numbers continue the previous one (moveto → lineto)
                let number_start = look.is_ascii_digit() || matches!(look, b'+' | b'-' | b'.');
                if !number_start || p == Seg::Close {
                    break;
                }
                match p {
                    Seg::MoveAbs => Seg::LineAbs,
                    Seg::MoveRel => Seg::LineRel,
                    p => p,
                }
            }
        };
        prev = Some(cmd);
        use Seg::*;
        let pt = |c: &mut Cursor| -> Option<P> { Some(P::new(c.number()?, c.number()?)) };
        let mut sd = SegData {
            cmd,
            p1: P::default(),
            p2: P::default(),
            target: P::default(),
            large: false,
            sweep: false,
        };
        // parse the operands; an error drops the segment and ends the path
        let ok = (|| -> Option<()> {
            match cmd {
                Close => c.skip_spaces(),
                MoveAbs | MoveRel | LineAbs | LineRel | SmoothQuadAbs | SmoothQuadRel => {
                    sd.target = pt(&mut c)?
                }
                HAbs | HRel => sd.target.x = c.number()?,
                VAbs | VRel => sd.target.y = c.number()?,
                CubicAbs | CubicRel => {
                    (sd.p1, sd.p2, sd.target) = (pt(&mut c)?, pt(&mut c)?, pt(&mut c)?)
                }
                SmoothCubicAbs | SmoothCubicRel => (sd.p2, sd.target) = (pt(&mut c)?, pt(&mut c)?),
                QuadAbs | QuadRel => (sd.p1, sd.target) = (pt(&mut c)?, pt(&mut c)?),
                ArcAbs | ArcRel => {
                    sd.p1 = pt(&mut c)?;
                    sd.p2 = P::new(c.number()?, 0.);
                    (sd.large, sd.sweep) = (c.flag()?, c.flag()?);
                    sd.target = pt(&mut c)?;
                }
            }
            Some(())
        })();
        if ok.is_none() {
            break;
        }
        out.push(sd);
    }
    out
}

/// BuildPathFromString: SVGPathStringSource into SVGPathBuilder.
pub fn parse_d(d: &str) -> Path {
    build(&segments(d))
}

/// SVGPathBuilder: segments into an SkPathBuilder (relative points made absolute, smooth
/// curves reflected, H/V completed from the current point).
pub fn build(segs: &[SegData]) -> Path {
    let mut path = Path::new(FillRule::Winding);
    let (mut cur, mut sub, mut last_ctrl) = (P::default(), P::default(), P::default());
    let mut last_cmd: Option<Seg> = None;
    for sd in segs {
        let cmd = sd.cmd;
        use Seg::*;
        let rel = |p: P| if is_relative(cmd) { add(cur, p) } else { p };
        match cmd {
            Close => {
                path.close();
                cur = sub;
            }
            MoveAbs | MoveRel => {
                let p = rel(sd.target);
                path.move_to(p.x, p.y);
                sub = p;
                cur = p;
            }
            LineAbs | LineRel => {
                let p = rel(sd.target);
                path.line_to(p.x, p.y);
                cur = p;
            }
            HAbs | HRel => {
                let x = sd.target.x;
                let p = if cmd == HRel {
                    add(cur, P::new(x, 0.))
                } else {
                    P::new(x, cur.y)
                };
                path.line_to(p.x, p.y);
                cur = p;
            }
            VAbs | VRel => {
                let y = sd.target.y;
                let p = if cmd == VRel {
                    add(cur, P::new(0., y))
                } else {
                    P::new(cur.x, y)
                };
                path.line_to(p.x, p.y);
                cur = p;
            }
            CubicAbs | CubicRel => {
                let (p1, p2, p) = (rel(sd.p1), rel(sd.p2), rel(sd.target));
                path.cubic_to(p1.x, p1.y, p2.x, p2.y, p.x, p.y);
                last_ctrl = p2;
                cur = p;
            }
            SmoothCubicAbs | SmoothCubicRel => {
                let (p2, p) = (rel(sd.p2), rel(sd.target));
                let compatible = matches!(
                    last_cmd,
                    Some(CubicAbs | CubicRel | SmoothCubicAbs | SmoothCubicRel)
                );
                let p1 = if compatible {
                    add(cur, P::new(cur.x - last_ctrl.x, cur.y - last_ctrl.y))
                } else {
                    cur
                };
                path.cubic_to(p1.x, p1.y, p2.x, p2.y, p.x, p.y);
                last_ctrl = p2;
                cur = p;
            }
            QuadAbs | QuadRel => {
                let (p1, p) = (rel(sd.p1), rel(sd.target));
                path.quad_to(p1.x, p1.y, p.x, p.y);
                last_ctrl = p1;
                cur = p;
            }
            SmoothQuadAbs | SmoothQuadRel => {
                let p = rel(sd.target);
                let compatible = matches!(
                    last_cmd,
                    Some(QuadAbs | QuadRel | SmoothQuadAbs | SmoothQuadRel)
                );
                let p1 = if compatible {
                    add(cur, P::new(cur.x - last_ctrl.x, cur.y - last_ctrl.y))
                } else {
                    cur
                };
                path.quad_to(p1.x, p1.y, p.x, p.y);
                last_ctrl = p1;
                cur = p;
            }
            ArcAbs | ArcRel => {
                let p = rel(sd.target);
                arc_to(&mut path, sd.p1, sd.p2.x, sd.large, sd.sweep, p);
                cur = p;
            }
        }
        last_cmd = Some(cmd);
    }
    path
}

fn is_relative(s: Seg) -> bool {
    use Seg::*;
    matches!(
        s,
        MoveRel
            | LineRel
            | CubicRel
            | QuadRel
            | ArcRel
            | HRel
            | VRel
            | SmoothCubicRel
            | SmoothQuadRel
    )
}

fn to_absolute(s: Seg) -> Seg {
    use Seg::*;
    match s {
        MoveRel => MoveAbs,
        LineRel => LineAbs,
        CubicRel => CubicAbs,
        QuadRel => QuadAbs,
        ArcRel => ArcAbs,
        HRel => HAbs,
        VRel => VAbs,
        SmoothCubicRel => SmoothCubicAbs,
        SmoothQuadRel => SmoothQuadAbs,
        s => s,
    }
}

/// blink::Blend(float, float, double progress)
fn blend(from: f32, to: f32, progress: f64) -> f32 {
    (from as f64 + (to - from) as f64 * progress) as f32
}

fn blend_pt(from: P, to: P, progress: f64) -> P {
    P::new(blend(from.x, to.x, progress), blend(from.y, to.y, progress))
}

/// SVGPathBlender::BlendAnimatedPath (no additive types): segment by segment, a relative
/// and an absolute form of the same command blending through the current points. `None`
/// when the paths don't match up.
pub fn blend_paths(from: &[SegData], to: &[SegData], progress: f32) -> Option<Vec<SegData>> {
    if from.len() != to.len() {
        return None;
    }
    let first_half = progress < 0.5;
    let progress = progress as f64;
    let (mut from_sub, mut from_cur, mut to_sub, mut to_cur) =
        (P::default(), P::default(), P::default(), P::default());
    let mut out = Vec::with_capacity(from.len());
    for (f, t) in from.iter().zip(to) {
        let equal = f.cmd == t.cmd;
        let from_abs = !is_relative(f.cmd);
        if !equal && to_absolute(f.cmd) != to_absolute(t.cmd) {
            return None;
        }
        let point = |fp: P, tp: P| -> P {
            if equal {
                return blend_pt(fp, tp, progress);
            }
            let moved = if from_abs {
                add(tp, to_cur)
            } else {
                P::new(tp.x - to_cur.x, tp.y - to_cur.y)
            };
            let a = blend_pt(fp, moved, progress);
            if first_half {
                return a;
            }
            let c = blend_pt(from_cur, to_cur, progress);
            if from_abs {
                P::new(a.x - c.x, a.y - c.y)
            } else {
                add(a, c)
            }
        };
        let dim = |fv: f32, tv: f32, fc: f32, tc: f32| -> f32 {
            if equal {
                return blend(fv, tv, progress);
            }
            let a = blend(fv, if from_abs { tv + tc } else { tv - tc }, progress);
            if first_half {
                return a;
            }
            let c = blend(fc, tc, progress);
            if from_abs { a - c } else { a + c }
        };
        let mut b = SegData {
            cmd: if first_half { f.cmd } else { t.cmd },
            ..*f
        };
        use Seg::*;
        match to_absolute(t.cmd) {
            CubicAbs => {
                (b.p1, b.p2, b.target) = (
                    point(f.p1, t.p1),
                    point(f.p2, t.p2),
                    point(f.target, t.target),
                )
            }
            SmoothCubicAbs => (b.p2, b.target) = (point(f.p2, t.p2), point(f.target, t.target)),
            MoveAbs | LineAbs | SmoothQuadAbs => b.target = point(f.target, t.target),
            HAbs => b.target.x = dim(f.target.x, t.target.x, from_cur.x, to_cur.x),
            VAbs => b.target.y = dim(f.target.y, t.target.y, from_cur.y, to_cur.y),
            Close => {}
            QuadAbs => (b.target, b.p1) = (point(f.target, t.target), point(f.p1, t.p1)),
            ArcAbs => {
                b.target = point(f.target, t.target);
                b.p1 = blend_pt(f.p1, t.p1, progress);
                b.p2 = blend_pt(f.p2, t.p2, progress);
                (b.large, b.sweep) = if first_half {
                    (f.large, f.sweep)
                } else {
                    (t.large, t.sweep)
                };
            }
            _ => unreachable!(),
        }
        update_current(&mut from_sub, &mut from_cur, f);
        update_current(&mut to_sub, &mut to_cur, t);
        out.push(b);
    }
    Some(out)
}

/// UpdateCurrentPoint in svg_path_blender.cc.
fn update_current(sub: &mut P, cur: &mut P, s: &SegData) {
    use Seg::*;
    match s.cmd {
        MoveRel => {
            *cur = add(*cur, s.target);
            *sub = *cur;
        }
        MoveAbs => {
            *cur = s.target;
            *sub = *cur;
        }
        LineRel | CubicRel | QuadRel | ArcRel | HRel | VRel | SmoothCubicRel | SmoothQuadRel => {
            *cur = add(*cur, s.target)
        }
        HAbs => cur.x = s.target.x,
        VAbs => cur.y = s.target.y,
        Close => *cur = *sub,
        _ => *cur = s.target,
    }
}

/// SVGPathStringBuilder: the segments back to path data, numbers as
/// StringBuilder::AppendNumber writes them (6 significant digits).
pub fn serialize(segs: &[SegData]) -> String {
    use Seg::*;
    let mut out = String::new();
    for s in segs {
        let c = match s.cmd {
            Close => 'Z',
            MoveAbs => 'M',
            MoveRel => 'm',
            LineAbs => 'L',
            LineRel => 'l',
            CubicAbs => 'C',
            CubicRel => 'c',
            QuadAbs => 'Q',
            QuadRel => 'q',
            ArcAbs => 'A',
            ArcRel => 'a',
            HAbs => 'H',
            HRel => 'h',
            VAbs => 'V',
            VRel => 'v',
            SmoothCubicAbs => 'S',
            SmoothCubicRel => 's',
            SmoothQuadAbs => 'T',
            SmoothQuadRel => 't',
        };
        out.push(c);
        let mut num = |v: f32| {
            out.push(' ');
            out.push_str(&number_string(v as f64));
        };
        match s.cmd {
            MoveAbs | MoveRel | LineAbs | LineRel | SmoothQuadAbs | SmoothQuadRel => {
                num(s.target.x);
                num(s.target.y);
            }
            HAbs | HRel => num(s.target.x),
            VAbs | VRel => num(s.target.y),
            Close => {}
            CubicAbs | CubicRel => {
                for p in [s.p1, s.p2, s.target] {
                    num(p.x);
                    num(p.y);
                }
            }
            SmoothCubicAbs | SmoothCubicRel => {
                for p in [s.p2, s.target] {
                    num(p.x);
                    num(p.y);
                }
            }
            QuadAbs | QuadRel => {
                for p in [s.p1, s.target] {
                    num(p.x);
                    num(p.y);
                }
            }
            ArcAbs | ArcRel => {
                num(s.p1.x);
                num(s.p1.y);
                num(s.p2.x);
                num(s.large as u8 as f32);
                num(s.sweep as u8 as f32);
                num(s.target.x);
                num(s.target.y);
            }
        }
        out.push(' ');
    }
    out.pop();
    out
}

/// WTF's DoubleToStringConverter::ToStringWithFixedPrecision(v, 6): six significant
/// digits, trailing zeros dropped (what String::Number and AppendNumber write).
pub fn number_string(v: f64) -> String {
    if v == 0. || !v.is_finite() {
        return "0".into();
    }
    let e = format!("{:.5e}", v);
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap();
    let neg = mant.starts_with('-');
    let digits: String = mant.chars().filter(|c| c.is_ascii_digit()).collect();
    let s = if !(-6..21).contains(&exp) {
        let m = format!("{}.{}", &digits[..1], &digits[1..]);
        let m = m.trim_end_matches('0').trim_end_matches('.');
        format!("{m}e{}{}", if exp < 0 { "-" } else { "+" }, exp.abs())
    } else if exp < 0 {
        let s = format!("0.{}{}", "0".repeat((-exp - 1) as usize), digits);
        s.trim_end_matches('0').to_string()
    } else if (exp as usize) < digits.len() - 1 {
        let (a, b) = digits.split_at(exp as usize + 1);
        let s = format!("{a}.{b}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        format!("{}{}", digits, "0".repeat(exp as usize + 1 - digits.len()))
    };
    if neg { format!("-{s}") } else { s }
}

/// SkPath::transform for an affine matrix: every point mapped, conic weights kept, and the
/// convexity carried over as SkPathPriv::TransformConvexity does once the source's is known
/// (cc resolves it when recording): a concave path stays concave, a convex one only under a
/// scale/translate when it is axis-aligned, otherwise it is recomputed from the new points.
pub fn transformed(p: &Path, m: &Matrix) -> Path {
    let mut out = p.clone();
    for q in &mut out.pts {
        *q = map(m, *q);
    }
    let identity = m.type_mask() == 0;
    if !identity {
        let convex = p.is_convex();
        let scale_translate = m.0[1] == 0. && m.0[3] == 0.;
        let axis_aligned = p
            .pts
            .windows(2)
            .all(|w| w[0].x == w[1].x || w[0].y == w[1].y);
        out.convexity = if !convex {
            Some(false)
        } else if scale_translate && axis_aligned {
            Some(true)
        } else {
            None
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raster::Verb;

    #[test]
    fn numbers_accumulate_in_float() {
        let mut c = Cursor::new("249.54,-.5e1 3");
        // 0.5·0.1f + 0.04·… summed in float, not the correctly rounded 249.54
        let v = c.number().unwrap();
        let expect = 249f32 + (5. * 0.1f32 + 4. * (0.1f32 * 0.1f32));
        assert_eq!(v.to_bits(), expect.to_bits());
        assert_eq!(c.number(), Some(-5.));
        assert_eq!(c.number(), Some(3.));
        assert!(c.done());
    }

    #[test]
    fn implicit_lineto_after_moveto_and_relative_commands() {
        let p = parse_d("m10 10 5 0 v5h-5z");
        assert_eq!(
            p.verbs,
            vec![Verb::Move, Verb::Line, Verb::Line, Verb::Line, Verb::Close]
        );
        assert_eq!(p.pts[1], Point::new(15., 10.));
        assert_eq!(p.pts[2], Point::new(15., 15.));
        assert_eq!(p.pts[3], Point::new(10., 15.));
    }

    #[test]
    fn errors_keep_the_segments_before() {
        let p = parse_d("M0 0L10 0L10");
        assert_eq!(p.verbs, vec![Verb::Move, Verb::Line]);
        assert!(parse_d("L1 1").is_empty());
    }

    #[test]
    fn arc_flags_without_separators() {
        // "a1 1 0 011 1": flags 0 and 1 packed against the endpoint
        let p = parse_d("M0 0a1 1 0 011 1");
        assert_eq!(*p.pts.last().unwrap(), Point::new(1., 1.));
        assert!(p.verbs.contains(&Verb::Conic) || p.verbs.contains(&Verb::Quad));
    }

    #[test]
    fn semicircle_arc_is_conics_ending_exactly() {
        // a half circle of radius 10 from (0,0) to (20,0): two quarter conics (≤120° each
        // would be 2 segments), weight √½, through the bottom (sweep 0 goes counter-clockwise
        // in y-down space)
        let p = parse_d("M0 0A10 10 0 0 0 20 0");
        assert_eq!(p.verbs, vec![Verb::Move, Verb::Conic, Verb::Conic]);
        for w in &p.weights {
            assert!((w - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        }
        assert_eq!(p.pts[2], Point::new(10., 10.));
        assert_eq!(*p.pts.last().unwrap(), Point::new(20., 0.));
    }

    #[test]
    fn small_arc_and_out_of_range_radii() {
        // radii too small are scaled up: a 90° arc between perpendicular points becomes a
        // half circle through the midpoint's normal
        let p = parse_d("M0 0A1 1 0 0 1 10 0");
        let b = p.bounds().unwrap();
        assert!((b.top + 5.).abs() < 1e-3, "{b:?}");
        // rx = 0: a straight line
        let l = parse_d("M0 0A0 5 0 0 1 10 0");
        assert_eq!(l.verbs, vec![Verb::Move, Verb::Line]);
    }

    #[test]
    fn smooth_curves_reflect_controls() {
        let p = parse_d("M0 0Q5 5 10 0T20 0");
        assert_eq!(p.verbs, vec![Verb::Move, Verb::Quad, Verb::Quad]);
        assert_eq!(p.pts[3], Point::new(15., -5.));
        let c = parse_d("M0 0C0 5 10 5 10 0S20 -5 20 0");
        assert_eq!(c.pts[4], Point::new(10., -5.));
    }

    #[test]
    fn point_lists() {
        assert_eq!(
            points("15,1.5 28,9 15"),
            vec![Point::new(15., 1.5), Point::new(28., 9.)]
        );
    }
}
