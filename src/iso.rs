//! Solids drawn in one isometric projection, for the pictures in the
//! sidebar's popovers. Everything lies on the ground plane or above it:
//! a slab that is on rises, and one that is off leaves its outline.
//! GPUI can't slant text or an icon, so both are drawn from their outlines.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::LazyLock;

use gpui::prelude::*;
use gpui::{
    AnimationExt as _, AnyElement, App, Bounds, Context, Entity, EventEmitter, Hsla,
    MouseMoveEvent, PathBuilder, Pixels, Point, Window, canvas, div, point, px,
};

use skrifa::instance::{LocationRef, Size};
use skrifa::outline::DrawSettings;
use skrifa::{FontRef, MetadataProvider as _};

use crate::sidebar::Opt;
use crate::theme;
use crate::ui::motion;

/// How a step along x and along y on the ground moves on screen.
const AX: (f32, f32) = (0.93, -0.27);
const AY: (f32, f32) = (0.5, 0.6);

type P = (f32, f32);

/// Places the ground plane on screen.
#[derive(Clone, Copy)]
struct Camera {
    scale: f32,
    x: f32,
    y: f32,
}

impl Camera {
    /// A ground of `w` by `h` in the middle of `view`, `up` pixels lower to
    /// leave room for what rises.
    fn new((w, h): P, view: P, scale: f32, up: f32) -> Self {
        Camera {
            scale,
            x: (view.0 - (AX.0 * w + AY.0 * h) * scale) / 2.,
            y: (view.1 - (AY.1 * h - AX.1 * w) * scale) / 2. - AX.1 * w * scale + up,
        }
    }

    /// The largest scale, up to `most`, at which the ground fits in `room`.
    fn scale_in((w, h): P, room: P, most: f32) -> f32 {
        (room.0 / (AX.0 * w + AY.0 * h))
            .min(room.1 / (AY.1 * h - AX.1 * w))
            .min(most)
    }

    fn at(&self, x: f32, y: f32, z: f32) -> P {
        (
            self.x + (AX.0 * x + AY.0 * y) * self.scale,
            self.y + (AX.1 * x + AY.1 * y - z) * self.scale,
        )
    }
}

/// A rectangle on the ground with round corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub r: f32,
}

pub const fn rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Rect {
    Rect { x, y, w, h, r }
}

impl Rect {
    fn outline(&self) -> Vec<P> {
        let r = self.r.min(self.w / 2.).min(self.h / 2.);
        let (x1, y1) = (self.x + self.w, self.y + self.h);
        [
            (x1 - r, self.y + r, -90.),
            (x1 - r, y1 - r, 0.),
            (self.x + r, y1 - r, 90.),
            (self.x + r, self.y + r, 180.),
        ]
        .into_iter()
        .flat_map(|(cx, cy, from)| {
            (0..=8).map(move |i| {
                let a = (from + i as f32 * 11.25_f32).to_radians();
                (cx + r * a.cos(), cy + r * a.sin())
            })
        })
        .collect()
    }
}

/// The convex outline around `points`.
fn hull(mut points: Vec<P>) -> Vec<P> {
    points.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let turn = |o: P, a: P, b: P| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let half = |points: &mut dyn Iterator<Item = P>| {
        let mut out: Vec<P> = Vec::new();
        for p in points {
            while out.len() > 1 && turn(out[out.len() - 2], out[out.len() - 1], p) <= 0. {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
        out
    };
    let mut out = half(&mut points.iter().copied());
    out.extend(half(&mut points.iter().rev().copied()));
    out
}

fn inside(shape: &[P], p: P) -> bool {
    let mut within = false;
    let mut j = shape.len().wrapping_sub(1);
    for i in 0..shape.len() {
        let (a, b) = (shape[i], shape[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < (b.0 - a.0) * (p.1 - a.1) / (b.1 - a.1) + a.0 {
            within = !within;
        }
        j = i;
    }
    within
}

/// One step of an outline, in the units of what it draws.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Move(P),
    Line(P),
    Quad(P, P),
    Cubic(P, P, P),
    Close,
}

/// The outline of an icon in its 24 unit square, by its name in `assets/icons`.
fn icon_steps(name: &str) -> Rc<Vec<Step>> {
    thread_local! {
        static SEEN: RefCell<HashMap<String, Rc<Vec<Step>>>> = RefCell::default();
    }
    SEEN.with_borrow_mut(|seen| {
        if let Some(steps) = seen.get(name) {
            return steps.clone();
        }
        let file = crate::assets::Assets::get(&format!("icons/{name}.svg"));
        let text = file
            .map(|f| String::from_utf8_lossy(&f.data).into_owned())
            .unwrap_or_default();
        let steps: Vec<Step> = text
            .split(" d=\"")
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
            .flat_map(path_steps)
            .collect();
        let steps = Rc::new(steps);
        seen.insert(name.to_string(), steps.clone());
        steps
    })
}

/// Reads an SVG path: the commands the icons use. An arc, which three of
/// them have, becomes a line.
fn path_steps(d: &str) -> Vec<Step> {
    let mut out = Vec::new();
    let mut rest = d;
    let (mut at, mut start, mut cmd) = ((0., 0.), (0., 0.), ' ');
    fn number(rest: &mut &str) -> Option<f32> {
        let s = rest.trim_start_matches([' ', ',', '\n']);
        let mut end = 0;
        let mut dot = false;
        for (i, c) in s.char_indices() {
            let ok = c.is_ascii_digit() || (c == '-' && i == 0) || (c == '.' && !dot);
            if !ok {
                break;
            }
            dot |= c == '.';
            end = i + 1;
        }
        let n = s[..end].parse().ok()?;
        *rest = &s[end..];
        Some(n)
    }
    loop {
        rest = rest.trim_start_matches([' ', ',', '\n']);
        let Some(c) = rest.chars().next() else {
            return out;
        };
        if c.is_ascii_alphabetic() {
            cmd = c;
            rest = &rest[1..];
            if cmd.eq_ignore_ascii_case(&'z') {
                out.push(Step::Close);
                at = start;
                continue;
            }
        }
        let takes = match cmd.to_ascii_lowercase() {
            'm' | 'l' => 2,
            'h' | 'v' => 1,
            'c' => 6,
            's' => 4,
            'a' => 7,
            _ => return out,
        };
        let mut n = [0.; 7];
        for slot in n.iter_mut().take(takes) {
            let Some(v) = number(&mut rest) else {
                return out;
            };
            *slot = v;
        }
        let from = if cmd.is_ascii_lowercase() {
            at
        } else {
            (0., 0.)
        };
        let p = |i: usize| (from.0 + n[i], from.1 + n[i + 1]);
        match cmd.to_ascii_lowercase() {
            'm' => {
                at = p(0);
                start = at;
                out.push(Step::Move(at));
                // More pairs after a move are lines.
                cmd = if cmd == 'm' { 'l' } else { 'L' };
            }
            'l' => {
                at = p(0);
                out.push(Step::Line(at));
            }
            'h' => {
                at.0 = from.0 + n[0];
                out.push(Step::Line(at));
            }
            'v' => {
                at.1 = from.1 + n[0];
                out.push(Step::Line(at));
            }
            'c' => {
                at = p(4);
                out.push(Step::Cubic(p(0), p(2), at));
            }
            's' => {
                let c = at;
                at = p(2);
                out.push(Step::Cubic(c, p(0), at));
            }
            _ => {
                at = p(5);
                out.push(Step::Line(at));
            }
        }
    }
}

static GEIST: LazyLock<Option<Vec<u8>>> = LazyLock::new(|| {
    crate::assets::Assets::get("fonts/Geist-Medium.ttf").map(|f| f.data.into_owned())
});

/// A line of text as outlines, for a font size of 1, and how wide it is.
/// Letters Geist does not have are left out.
struct Line {
    steps: Vec<Step>,
    width: f32,
}

fn text_line(text: &str) -> Rc<Line> {
    thread_local! {
        static SEEN: RefCell<HashMap<String, Rc<Line>>> = RefCell::default();
    }
    struct Pen<'a> {
        out: &'a mut Vec<Step>,
        x: f32,
        em: f32,
    }
    impl Pen<'_> {
        fn p(&self, x: f32, y: f32) -> P {
            (self.x + x / self.em, -y / self.em)
        }
    }
    impl skrifa::outline::OutlinePen for Pen<'_> {
        fn move_to(&mut self, x: f32, y: f32) {
            self.out.push(Step::Move(self.p(x, y)));
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.out.push(Step::Line(self.p(x, y)));
        }
        fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
            self.out.push(Step::Quad(self.p(x1, y1), self.p(x, y)));
        }
        fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
            self.out
                .push(Step::Cubic(self.p(x1, y1), self.p(x2, y2), self.p(x, y)));
        }
        fn close(&mut self) {
            self.out.push(Step::Close);
        }
    }
    SEEN.with_borrow_mut(|seen| {
        if let Some(line) = seen.get(text) {
            return line.clone();
        }
        let mut line = Line {
            steps: Vec::new(),
            width: 0.,
        };
        let font = GEIST.as_deref().and_then(|data| FontRef::new(data).ok());
        if let Some(font) = font {
            let (size, place) = (Size::unscaled(), LocationRef::default());
            let em = f32::from(font.metrics(size, place).units_per_em);
            let widths = font.glyph_metrics(size, place);
            let (letters, outlines) = (font.charmap(), font.outline_glyphs());
            for glyph in text.chars().filter_map(|c| letters.map(c)) {
                let mut pen = Pen {
                    out: &mut line.steps,
                    x: line.width,
                    em,
                };
                if let Some(outline) = outlines.get(glyph) {
                    let _ = outline.draw(DrawSettings::unhinted(size, place), &mut pen);
                }
                line.width += widths.advance_width(glyph).unwrap_or(0.) / em;
            }
        }
        let line = Rc::new(line);
        // Names come and go; the few on screen are cheap to read again.
        if seen.len() > 200 {
            seen.clear();
        }
        seen.insert(text.to_string(), line.clone());
        line
    })
}

/// `text` cut to `width` at `size`, with an ellipsis.
fn cut(text: &str, size: f32, width: f32) -> String {
    if text_line(text).width * size <= width {
        return text.to_string();
    }
    let mut short: String = text.to_string();
    while short.pop().is_some() {
        let with = format!("{}…", short.trim_end());
        if text_line(&with).width * size <= width {
            return with;
        }
    }
    String::new()
}

/// What lies on a slab, placed from its corner.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    /// `y` is the baseline.
    Text {
        x: f32,
        y: f32,
        size: f32,
        color: Hsla,
        text: String,
    },
    Icon {
        x: f32,
        y: f32,
        size: f32,
        color: Hsla,
        name: &'static str,
    },
    /// A project's icon, 8 by 8.
    Pixels {
        x: f32,
        y: f32,
        unit: f32,
        color: Hsla,
        bits: u64,
    },
    Bar {
        at: Rect,
        color: Hsla,
    },
}

impl Mark {
    /// Text that ends in an ellipsis past `width`.
    pub fn text(x: f32, y: f32, size: f32, color: Hsla, text: &str, width: f32) -> Self {
        Mark::Text {
            x,
            y,
            size,
            color,
            text: cut(text, size, width),
        }
    }
}

/// Paints in a camera's projection.
struct Ink<'a> {
    window: &'a mut Window,
    origin: Point<Pixels>,
    cam: Camera,
}

/// How a solid is colored.
#[derive(Clone, Copy)]
struct Faces {
    top: Hsla,
    side: Hsla,
    edge: Hsla,
    hatched: bool,
}

impl Ink<'_> {
    fn on(&self, p: P) -> Point<Pixels> {
        point(self.origin.x + px(p.0), self.origin.y + px(p.1))
    }

    fn fill(&mut self, shape: &[P], color: Hsla) {
        let mut b = PathBuilder::fill();
        let points: Vec<_> = shape.iter().map(|p| self.on(*p)).collect();
        b.add_polygon(&points, true);
        if let Ok(path) = b.build() {
            self.window.paint_path(path, color);
        }
    }

    fn stroke(&mut self, shape: &[P], closed: bool, color: Hsla, dash: Option<f32>) {
        let mut b = PathBuilder::stroke(px(1.));
        if let Some(d) = dash {
            b = b.dash_array(&[px(d), px(d)]);
        }
        let points: Vec<_> = shape.iter().map(|p| self.on(*p)).collect();
        b.add_polygon(&points, closed);
        if let Ok(path) = b.build() {
            self.window.paint_path(path, color);
        }
    }

    fn ground(&self, at: Rect, z: f32) -> Vec<P> {
        at.outline()
            .into_iter()
            .map(|(x, y)| self.cam.at(x, y, z))
            .collect()
    }

    /// Lines at 45° across a convex shape.
    fn hatch(&mut self, shape: &[P], color: Hsla) {
        const STEP: f32 = 6.;
        let sums = shape.iter().map(|p| p.0 + p.1);
        let (lo, hi) = sums.fold((f32::MAX, f32::MIN), |(a, b), s| (a.min(s), b.max(s)));
        let mut b = PathBuilder::stroke(px(1.));
        let mut sum = (lo / STEP).ceil() * STEP;
        while sum < hi {
            let mut ends: Vec<P> = Vec::new();
            for (i, a) in shape.iter().enumerate() {
                let c = shape[(i + 1) % shape.len()];
                let (sa, sc) = (a.0 + a.1 - sum, c.0 + c.1 - sum);
                if (sa < 0.) != (sc < 0.) {
                    let t = sa / (sa - sc);
                    ends.push((a.0 + (c.0 - a.0) * t, a.1 + (c.1 - a.1) * t));
                }
            }
            if let [from, to] = ends[..] {
                b.move_to(self.on(from));
                b.line_to(self.on(to));
            }
            sum += STEP;
        }
        if let Ok(path) = b.build() {
            self.window.paint_path(path, color);
        }
    }

    /// A slab `tall` high whose foot is `z` over the ground. Its side is the
    /// outline of its top and its foot together, so the corners close.
    fn solid(&mut self, at: Rect, z: f32, tall: f32, f: Faces, alpha: f32) {
        let top = self.ground(at, z + tall);
        if tall > 0.2 {
            let side = hull(top.iter().copied().chain(self.ground(at, z)).collect());
            self.fill(&side, f.side.opacity(alpha));
            if f.hatched {
                self.hatch(&side, f.edge.opacity(alpha));
            }
            self.stroke(&side, true, f.edge.opacity(alpha), None);
        }
        self.fill(&top, f.top.opacity(alpha));
        self.stroke(&top, true, f.edge.opacity(alpha), None);
    }

    /// The two lines that tie a lifted slab to its place.
    fn legs(&mut self, at: Rect, from: f32, to: f32, color: Hsla) {
        let shape = at.outline();
        let x = |p: &P| self.cam.at(p.0, p.1, 0.).0;
        let lo = shape.iter().min_by(|a, b| x(a).total_cmp(&x(b)));
        let hi = shape.iter().max_by(|a, b| x(a).total_cmp(&x(b)));
        let ends: Vec<P> = lo.into_iter().chain(hi).copied().collect();
        for (px_, py) in ends {
            let line = [self.cam.at(px_, py, from), self.cam.at(px_, py, to)];
            self.stroke(&line, false, color, None);
        }
    }

    /// `steps` in units of `size` from (`x`, `y`), slanted onto height `z`.
    fn steps(&mut self, steps: &[Step], (x, y): P, size: f32, z: f32, line: Option<f32>, c: Hsla) {
        let cam = self.cam;
        let o = self.origin;
        let on = |p: P| {
            let (sx, sy) = cam.at(x + p.0 * size, y + p.1 * size, z);
            point(o.x + px(sx), o.y + px(sy))
        };
        let mut b = match line {
            Some(w) => PathBuilder::stroke(px(w)),
            None => PathBuilder::fill(),
        };
        for step in steps {
            match *step {
                Step::Move(p) => b.move_to(on(p)),
                Step::Line(p) => b.line_to(on(p)),
                Step::Quad(k, p) => b.curve_to(on(p), on(k)),
                Step::Cubic(j, k, p) => b.cubic_bezier_to(on(p), on(j), on(k)),
                Step::Close => b.close(),
            }
        }
        if let Ok(path) = b.build() {
            self.window.paint_path(path, c);
        }
    }

    fn mark(&mut self, mark: &Mark, (x0, y0): P, z: f32, alpha: f32) {
        match mark {
            Mark::Text {
                x,
                y,
                size,
                color,
                text,
            } => {
                let line = text_line(text);
                let at = (x0 + x, y0 + y);
                self.steps(&line.steps, at, *size, z, None, color.opacity(alpha));
            }
            Mark::Icon {
                x,
                y,
                size,
                color,
                name,
            } => {
                let steps = icon_steps(name);
                let line = Some(1.75 * size / 24. * self.cam.scale);
                let at = (x0 + x, y0 + y);
                self.steps(&steps, at, size / 24., z, line, color.opacity(alpha));
            }
            Mark::Pixels {
                x,
                y,
                unit,
                color,
                bits,
            } => {
                for row in 0..8 {
                    let line = (bits >> (row * 8)) & 0xff;
                    let mut from = 0;
                    while from < 8 {
                        if line & (1 << from) == 0 {
                            from += 1;
                            continue;
                        }
                        let mut run = 1;
                        while from + run < 8 && line & (1 << (from + run)) != 0 {
                            run += 1;
                        }
                        // A hair over its row, or the gaps between rows show.
                        let at = rect(
                            x0 + x + from as f32 * unit,
                            y0 + y + row as f32 * unit,
                            run as f32 * unit,
                            unit + 0.15,
                            0.,
                        );
                        let corners = [
                            (at.x, at.y),
                            (at.x + at.w, at.y),
                            (at.x + at.w, at.y + at.h),
                            (at.x, at.y + at.h),
                        ]
                        .map(|(x, y)| self.cam.at(x, y, z));
                        self.fill(&corners, color.opacity(alpha));
                        from += run;
                    }
                }
            }
            Mark::Bar { at, color } => {
                let shape = self.ground(
                    Rect {
                        x: x0 + at.x,
                        y: y0 + at.y,
                        ..*at
                    },
                    z,
                );
                self.fill(&shape, color.opacity(alpha));
            }
        }
    }
}

/// A part of a piece: what an option shows, or the part that always shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Slab {
    pub opt: Option<Opt>,
    pub on: bool,
    pub at: Rect,
    pub marks: Vec<Mark>,
    /// The others lie on it.
    pub tray: bool,
}

/// A piece of the sidebar, taken apart.
#[derive(Clone, Debug, PartialEq)]
pub struct Parts {
    pub size: (f32, f32),
    pub slabs: Vec<Slab>,
}

/// The window with its sidebar, as the Look popover draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub style: crate::sidebar::Style,
    pub width: f32,
    /// The projects' icons on the first rows.
    pub icons: Vec<(u64, Hsla)>,
    /// Drawn as Ctrl+B leaves it.
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Picture {
    Parts(Parts),
    Frame(Frame),
}

/// The values a frame moves between.
const FRAME: usize = 11;

impl Frame {
    /// Where the rail and the page sit: x, width, y, height over the ground,
    /// thickness, corner and opacity of the rail; x and width of the page;
    /// the step between rows; how much of a row's name shows.
    fn pose(&self) -> [f32; FRAME] {
        use crate::sidebar::{Collapse, Side, Variant};
        let s = &self.style;
        let icons = self.hidden && s.collapse == Collapse::Icons;
        let gone = self.hidden && s.collapse == Collapse::Hide;
        let left = s.side == Side::Left;
        let flush = s.variant == Variant::Flush;
        let w = if icons { 26. } else { self.width * 0.3 };
        let gap = if flush { 0. } else { 7. };
        [
            if left { gap } else { WINDOW.0 - w - gap },
            w,
            gap,
            if s.variant == Variant::Floating {
                20.
            } else {
                0.
            },
            if flush { 3. } else { 7. },
            if flush { 8. } else { 9. },
            if gone { 0. } else { 1. },
            if !left || gone { 8. } else { w + gap + 8. },
            if gone {
                WINDOW.0 - 16.
            } else {
                WINDOW.0 - w - gap - 16.
            },
            s.row_h() * 0.4,
            if icons { 0. } else { 1. },
        ]
    }
}

const WINDOW: P = (240., 148.);

impl Picture {
    fn pose(&self, hot: Option<Opt>) -> Vec<f32> {
        match self {
            // The ground, then for each slab: how much of it there is, how
            // far it is lifted, and how amber it is.
            Picture::Parts(p) => std::iter::once(1.)
                .chain(p.slabs.iter().flat_map(|s| {
                    let lit = s.opt.is_some() && s.opt == hot;
                    [
                        f32::from(s.on),
                        if lit && s.on { 5. } else { 0. },
                        f32::from(lit),
                    ]
                }))
                .collect(),
            Picture::Frame(f) => f.pose().to_vec(),
        }
    }

    /// Where it starts from as the popover opens.
    fn start(&self) -> Vec<f32> {
        match self {
            Picture::Parts(p) => std::iter::once(0.)
                .chain(p.slabs.iter().flat_map(|s| {
                    // What is on comes down onto the ground.
                    [0., if s.on { 26. } else { 0. }, 0.]
                }))
                .collect(),
            Picture::Frame(f) => {
                let mut pose = f.pose();
                pose[3] += 34.;
                pose[6] = 0.;
                pose.to_vec()
            }
        }
    }

    fn paint(&self, pose: &[f32], b: Bounds<Pixels>, window: &mut Window) {
        let view = (b.size.width.as_f32(), b.size.height.as_f32());
        match self {
            Picture::Parts(p) => paint_parts(p, pose, b.origin, view, window),
            Picture::Frame(f) => paint_frame(f, pose, b.origin, view, false, window),
        }
    }
}

fn parts_camera(p: &Parts, view: P) -> Camera {
    let scale = Camera::scale_in(p.size, (view.0 - 28., view.1 - 56.), 1.42);
    Camera::new(p.size, view, scale, 5.)
}

/// How thick the slabs of a piece are: thinner when it has many rows.
fn thickness(p: &Parts, s: &Slab) -> f32 {
    match (s.tray, p.size.1 > 100.) {
        (true, _) => 4.,
        (false, true) => 5.5,
        (false, false) => 8.,
    }
}

fn base_faces() -> Faces {
    Faces {
        top: theme::surface(0.06),
        side: theme::surface(0.02),
        edge: theme::text_faint(),
        hatched: true,
    }
}

fn paint_parts(p: &Parts, pose: &[f32], origin: Point<Pixels>, view: P, window: &mut Window) {
    let cam = parts_camera(p, view);
    let mut ink = Ink {
        window,
        origin,
        cam,
    };
    let base = pose.first().copied().unwrap_or(1.);
    let (w, h) = p.size;
    ink.solid(rect(0., 0., w, h, 12.), -9., 9., base_faces(), base);
    // A tray lifts what lies on it.
    let under = p
        .slabs
        .iter()
        .position(|s| s.tray)
        .and_then(|i| pose.get(1 + i * 3))
        .map_or(0., |on| on * 4.);
    for (i, s) in p.slabs.iter().enumerate() {
        let Some([on, lift, lit]) = pose.get(1 + i * 3..4 + i * 3) else {
            return;
        };
        let (on, lift, lit) = (*on, *lift, *lit);
        let foot = if s.tray { 0. } else { under };
        let edge = motion::mix(theme::text_subtle(), theme::accent(), lit);
        if on < 0.999 {
            let shape = ink.ground(s.at, foot + 0.1);
            let color = motion::mix(theme::text_faint(), theme::accent(), lit);
            ink.stroke(&shape, true, color.opacity((1. - on) * base), Some(3.5));
        }
        let tall = thickness(p, s) * on;
        if lift > 0.6 && on > 0.05 {
            let shape = ink.ground(s.at, foot + 0.1);
            let seen = (lift / 7.).min(1.) * 0.8;
            ink.stroke(&shape, true, edge.opacity(seen), Some(2.5));
            ink.legs(s.at, foot, foot + lift, edge.opacity(seen));
        }
        if on > 0.01 {
            let faces = Faces {
                top: theme::surface(if s.tray { 0.1 } else { 0.16 }),
                side: theme::surface(0.05),
                edge,
                hatched: false,
            };
            ink.solid(s.at, foot + lift, tall, faces, (on * 2.5).min(1.));
        }
        let seen = (0.35 + 0.65 * on) * base;
        for m in &s.marks {
            ink.mark(m, (s.at.x, s.at.y), foot + lift + tall, seen);
        }
    }
}

fn paint_frame(
    f: &Frame,
    pose: &[f32],
    origin: Point<Pixels>,
    view: P,
    small: bool,
    window: &mut Window,
) {
    let &[x, w, y, z, tall, r, seen, page_x, page_w, step, names] = pose else {
        return;
    };
    let cam = if small {
        Camera::new(WINDOW, view, 0.215, 2.)
    } else {
        Camera::new(WINDOW, view, 0.9, 8.)
    };
    let mut ink = Ink {
        window,
        origin,
        cam,
    };
    // Small, everything is thicker: at its real height a card reads as flat.
    let grow = |v: f32, by: f32| if small { v * by } else { v };
    let deep = if small { 22. } else { 9. };
    let base = Faces {
        hatched: !small,
        side: theme::surface(if small { 0.2 } else { 0.02 }),
        ..base_faces()
    };
    ink.solid(rect(0., 0., WINDOW.0, WINDOW.1, 12.), -deep, deep, base, 1.);
    let page = Faces {
        top: theme::surface(0.1),
        side: theme::surface(0.05),
        edge: theme::text_faint().opacity(0.6),
        hatched: false,
    };
    let up = if small { 0. } else { 3. };
    ink.solid(
        rect(page_x, 8., page_w, WINDOW.1 - 16., 8.),
        0.,
        up,
        page,
        1.,
    );
    if !small {
        let room = (page_w - 44.).max(0.);
        let faint = theme::text_faint();
        for (dy, part) in [(60., 0.7), (70., 0.45)] {
            let at = rect(22., dy, room * part, 3., 1.5);
            ink.mark(&Mark::Bar { at, color: faint }, (page_x, 8.), up, 1.);
        }
        let field = ink.ground(rect(page_x + 22., 102., room, 22., 7.), up);
        ink.stroke(&field, true, faint, None);
    }
    let at = rect(x, y, w, WINDOW.1 - y * 2., r);
    let (z, tall) = (grow(z, 1.5), grow(tall, 1.8));
    if seen < 0.99 || z > 1. {
        let shape = ink.ground(at, 0.2);
        let much = (1. - seen).max((z / 20.).min(1.));
        let dash = if small { 2. } else { 3.5 };
        ink.stroke(&shape, true, theme::text_subtle().opacity(much), Some(dash));
    }
    if z > 1. && !small && seen > 0.01 {
        ink.legs(at, 0., z, theme::text_subtle().opacity(seen));
    }
    if seen <= 0.01 {
        return;
    }
    let ground = theme::surface(0.18);
    let faces = Faces {
        top: match f.style.tint {
            Some(t) => motion::mix(ground, t.color(), 0.3),
            None => ground,
        },
        side: theme::surface(0.05),
        edge: theme::text_muted(),
        hatched: false,
    };
    ink.solid(at, z, tall, faces, seen);
    let top = z + tall;
    if small {
        let (pad, line) = if w < 30. {
            (8., w - 16.)
        } else {
            (14., w - 28.)
        };
        let mut row = 22.;
        while row < at.h - 16. {
            let at = rect(pad, row, line.max(9.), 9., 4.);
            let color = theme::text_subtle();
            ink.mark(&Mark::Bar { at, color }, (x, y), top, seen);
            row += 30.;
        }
        return;
    }
    const NAMES: [f32; 7] = [0.62, 0.5, 0.72, 0.44, 0.58, 0.66, 0.4];
    let mut row = 12.;
    let mut i = 0;
    while row < at.h - 11. {
        let own = f.icons.get(i);
        match own {
            Some((bits, color)) => {
                let icon = Mark::Pixels {
                    x: 9.,
                    y: row - 4.5,
                    unit: 1.12,
                    color: *color,
                    bits: *bits,
                };
                ink.mark(&icon, (x, y), top, seen);
            }
            None => {
                let at = rect(10., row - 3., 6.5, 6.5, 2.);
                let color = theme::text_faint();
                ink.mark(&Mark::Bar { at, color }, (x, y), top, seen);
            }
        }
        let long = ((w - 32.) * NAMES[i % NAMES.len()]).max(0.) * names;
        if long > 1. {
            let at = rect(23., row - 1.7, long, 3.4, 1.7);
            let color = if own.is_some() {
                theme::text()
            } else {
                theme::text_subtle()
            };
            ink.mark(&Mark::Bar { at, color }, (x, y), top, seen * names);
        }
        row += step.max(6.);
        i += 1;
    }
}

/// A small still of the window, for a choice.
pub fn still(frame: Frame) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |b, _, window, _| {
            let view = (b.size.width.as_f32(), b.size.height.as_f32());
            paint_frame(&frame, &frame.pose(), b.origin, view, true, window);
        },
    )
    .size_full()
}

/// The pointer came onto a part, left it, or picked it.
pub enum StageEvent {
    Over(Option<Opt>),
    Pick(Opt),
}

/// The picture of a popover, which moves from what it showed to what it
/// shows now. A view of its own, so a frame of it redraws only this.
pub struct Stage {
    /// What the picture is of: another one starts from the beginning.
    key: String,
    picture: Option<Picture>,
    hot: Option<Opt>,
    from: Vec<f32>,
    to: Vec<f32>,
    /// What was drawn last, where the next move starts.
    now: Rc<RefCell<Vec<f32>>>,
    /// One number per move, for its animation.
    run: usize,
    opening: bool,
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

impl EventEmitter<StageEvent> for Stage {}

impl Stage {
    pub fn new(cx: &mut App) -> Entity<Self> {
        cx.new(|_| Stage {
            key: String::new(),
            picture: None,
            hot: None,
            from: Vec::new(),
            to: Vec::new(),
            now: Rc::default(),
            run: 0,
            opening: false,
            bounds: Rc::default(),
        })
    }

    /// The popover closed: the next one opens from the beginning.
    pub fn clear(&mut self) {
        self.key.clear();
    }

    pub fn show(&mut self, key: &str, picture: Picture, hot: Option<Opt>) {
        let to = picture.pose(hot);
        self.hot = hot;
        if self.key != key {
            self.key = key.to_string();
            self.from = picture.start();
            self.opening = true;
            self.run += 1;
        } else if self.to != to {
            let now = self.now.borrow().clone();
            // Parts that came or went have no place to move from.
            self.from = if now.len() == to.len() {
                now
            } else {
                to.clone()
            };
            self.opening = false;
            self.run += 1;
        }
        self.to = to;
        self.picture = Some(picture);
    }

    /// The part under `at`, the one on top first.
    fn part_at(&self, at: Point<Pixels>) -> Option<Opt> {
        let Some(Picture::Parts(p)) = &self.picture else {
            return None;
        };
        let b = self.bounds.get();
        let cam = parts_camera(p, (b.size.width.as_f32(), b.size.height.as_f32()));
        let at = ((at.x - b.origin.x).as_f32(), (at.y - b.origin.y).as_f32());
        p.slabs
            .iter()
            .rev()
            .find(|s| {
                // As it lies, not as it is lifted: lifted, a part would leave
                // from under the pointer that lifts it.
                let shape: Vec<P> =
                    s.at.outline()
                        .into_iter()
                        .map(|(x, y)| cam.at(x, y, thickness(p, s)))
                        .collect();
                inside(&shape, at)
            })
            .and_then(|s| s.opt)
    }
}

impl Render for Stage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(picture) = self.picture.clone() else {
            return div().into_any_element();
        };
        let (from, to) = (self.from.clone(), self.to.clone());
        let (now, seen) = (self.now.clone(), self.bounds.clone());
        let opening = self.opening;
        let time = if opening { motion::SLOW } else { motion::BASE };
        let moving = div().size_full().with_animation(
            ("iso-stage", self.run),
            gpui::Animation::new(time),
            move |d, t| {
                let (picture, now, seen) = (picture.clone(), now.clone(), seen.clone());
                let pose = between(&from, &to, t, opening);
                d.child(
                    canvas(
                        move |b, _, _| seen.set(b),
                        move |b, _, window, _| {
                            picture.paint(&pose, b, window);
                            *now.borrow_mut() = pose;
                        },
                    )
                    .size_full(),
                )
            },
        );
        div()
            .id("iso-stage")
            .size_full()
            .when(self.hot.is_some(), |d| d.cursor_pointer())
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let over = this.part_at(ev.position);
                if over != this.hot {
                    cx.emit(StageEvent::Over(over));
                }
            }))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !over && this.hot.is_some() {
                    cx.emit(StageEvent::Over(None));
                }
            }))
            // a11y: a second way to the chips under the picture, which have their roles.
            // action: none, an option of the piece this pictures.
            .on_click(cx.listener(|this, ev: &gpui::ClickEvent, _, cx| {
                if let Some(opt) = this.part_at(ev.position()) {
                    cx.emit(StageEvent::Pick(opt));
                }
            }))
            .child(moving)
            .into_any_element()
    }
}

/// The pose `t` of the way from one to the other. Opening, each part starts
/// a little after the one before.
fn between(from: &[f32], to: &[f32], t: f32, opening: bool) -> Vec<f32> {
    let parts = to.len().saturating_sub(1).div_ceil(3).max(1) as f32;
    let late = 0.4 / parts;
    from.iter()
        .zip(to)
        .enumerate()
        .map(|(i, (a, b))| {
            let t = if opening && i > 0 {
                let part = ((i - 1) / 3) as f32;
                ((t - part * late) / 0.6).clamp(0., 1.)
            } else {
                t
            };
            a + (b - a) * motion::ease_out(t)
        })
        .collect()
}

/// A picture on its dark ground.
pub fn stage(stage: &Entity<Stage>) -> AnyElement {
    div()
        .relative()
        .w_full()
        .h(px(STAGE_H))
        .rounded(crate::ui::rad(crate::ui::RADIUS_LG))
        .border_1()
        .border_color(theme::border_subtle())
        .bg(theme::window_bg())
        .overflow_hidden()
        .child(stage.clone())
        .into_any_element()
}

const STAGE_H: f32 = 200.;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hull_drops_the_points_inside() {
        let shape = hull(vec![(0., 0.), (4., 0.), (2., 2.), (4., 4.), (0., 4.)]);
        assert_eq!(shape.len(), 4);
        assert!(inside(&shape, (1., 2.)));
        assert!(!inside(&shape, (5., 2.)));
    }

    #[test]
    fn a_path_is_read_with_its_short_forms() {
        assert_eq!(
            path_steps("M8 7H16.5V-2C1 2 3 4 5 6Z"),
            [
                Step::Move((8., 7.)),
                Step::Line((16.5, 7.)),
                Step::Line((16.5, -2.)),
                Step::Cubic((1., 2.), (3., 4.), (5., 6.)),
                Step::Close,
            ]
        );
        // Relative, with the numbers run together.
        assert_eq!(
            path_steps("m1 1l2-1.5.5"),
            [Step::Move((1., 1.)), Step::Line((3., -0.5))]
        );
    }

    #[test]
    fn long_text_ends_in_an_ellipsis() {
        assert_eq!(cut("api", 12., 200.), "api");
        let short = cut("a-very-long-project-name", 12., 60.);
        assert!(short.ends_with('…') && short.len() < 16, "{short}");
        assert!(text_line(&short).width * 12. <= 60.);
    }

    #[test]
    fn opening_ends_where_every_part_rests() {
        let to = [1., 1., 5., 0., 1., 0., 1.];
        assert_eq!(between(&[0.; 7], &to, 1., true), to);
        assert_eq!(between(&[0.; 7], &to, 0., true), [0.; 7]);
    }

    #[test]
    fn every_piece_icon_has_an_outline() {
        for name in ["folder01", "settings01", "activity01", "user", "git-branch"] {
            assert!(!icon_steps(name).is_empty(), "{name}");
        }
    }
}
