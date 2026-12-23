//! SMIL animations sampled at a document time `t`, as Blink's SVGSMILElement and
//! SVGAnimationElement compute it: offset-value `begin`/`end` lists resolved into intervals
//! (SMIL 3's interval pseudocode as ResolveInterval runs it, `restart`, `min`/`max`),
//! `dur`/`repeatCount`/`repeatDur`, `fill` freeze or remove, the progress state of the
//! active (or frozen) interval and the sandwich priority of interval begins. Event and
//! syncbase conditions never fire in a document without scripts or input.

use super::Aff;
use super::path;
use scraper::ElementRef;
use std::collections::HashMap;

/// The animated values of one element: CSS-property values as the strings SMIL hands to
/// the style (ValueAsString), and the transform list's animations in sandwich order
/// (`true`: additive, post-multiplied onto the result so far).
pub struct Animated {
    pub attrs: HashMap<String, String>,
    pub transforms: Vec<(Aff, bool)>,
}

/// SMILTime: microseconds, with Blink's sentinels ordered finite < indefinite < unresolved.
pub type SmilTime = i64;
const UNRESOLVED: SmilTime = i64::MAX;
const INDEFINITE: SmilTime = i64::MAX - 1;
const LATEST: SmilTime = i64::MAX - 2;
const EARLIEST: SmilTime = i64::MIN;

fn finite(t: SmilTime) -> bool {
    t < INDEFINITE
}

/// SMILTime::operator+ (and - with a negated right side): sentinels propagate, overflow
/// saturates to Latest.
fn add(a: SmilTime, b: SmilTime) -> SmilTime {
    if !finite(a) {
        return a;
    }
    if !finite(b) {
        return b;
    }
    let r = a.saturating_add(b);
    if finite(r) { r } else { LATEST }
}

fn sub(a: SmilTime, b: SmilTime) -> SmilTime {
    if !finite(a) {
        return a;
    }
    if !finite(b) {
        return b;
    }
    let r = a.saturating_sub(b);
    if finite(r) { r } else { LATEST }
}

/// base::Seconds(double): the microseconds truncated (saturated_cast), capped at Latest.
fn from_seconds(s: f64) -> SmilTime {
    let us = s * 1e6;
    let v = if us.is_nan() {
        0
    } else if us >= i64::MAX as f64 {
        i64::MAX
    } else if us <= i64::MIN as f64 {
        i64::MIN
    } else {
        us as i64
    };
    v.min(LATEST)
}

/// A document time in milliseconds as SMILTime.
pub fn from_ms(ms: f64) -> SmilTime {
    from_seconds(ms / 1e3)
}

/// SVGSMILElement::ParseOffsetValue
fn offset_value(v: &str) -> Option<SmilTime> {
    let v = v.trim();
    let num = |n: &str| n.trim().parse::<f64>().ok();
    let secs = if let Some(n) = v.strip_suffix('h') {
        num(n)? * 3600.
    } else if let Some(n) = v.strip_suffix("min") {
        num(n)? * 60.
    } else if let Some(n) = v.strip_suffix("ms") {
        num(n)? / 1000.
    } else if let Some(n) = v.strip_suffix('s') {
        num(n)?
    } else {
        num(v)?
    };
    Some(from_seconds(secs))
}

/// SVGSMILElement::ParseClockValue: None is unresolved; "indefinite" is INDEFINITE.
fn clock(v: &str) -> Option<SmilTime> {
    let v = v.trim();
    if v == "indefinite" {
        return Some(INDEFINITE);
    }
    let Some((first, rest)) = v.split_once(':') else {
        return offset_value(v);
    };
    // mm:ss.ff or hh:mm:ss.ff
    let (hours, minutes, seconds) = match rest.find(':') {
        Some(2) => (Some(first), &rest[..2], &rest[3..]),
        Some(_) => return None,
        None => (None, first, rest),
    };
    if minutes.len() != 2
        || seconds.len() < 2
        || seconds.as_bytes().get(2).is_some_and(|&c| c != b'.')
    {
        return None;
    }
    let h: u32 = match hours {
        Some(h) => h.parse().ok()?,
        None => 0,
    };
    let m: u32 = minutes.parse().ok()?;
    let s: f64 = seconds.parse().ok()?;
    if m >= 60 || s >= 60. || s < 0. || !seconds[..2].bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(from_seconds(((h * 60 + m) * 60) as f64 + s))
}

/// SMILRepeatCount: NaN unspecified, infinity indefinite.
fn repeat_count(v: Option<&str>) -> f64 {
    match v.map(str::trim) {
        None => f64::NAN,
        Some("indefinite") => f64::INFINITY,
        Some(n) => n
            .parse::<f64>()
            .ok()
            .filter(|r| *r > 0. && r.is_finite())
            .unwrap_or(f64::NAN),
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Restart {
    Always,
    WhenNotActive,
    Never,
}

/// The timing attributes of one animation element.
#[derive(Clone, Debug)]
pub struct Timing {
    begins: Vec<SmilTime>,
    ends: Vec<SmilTime>,
    has_end_attr: bool,
    has_end_events: bool,
    dur: SmilTime,
    repeat_dur: SmilTime,
    repeat_count: f64,
    min: SmilTime,
    max: SmilTime,
    freeze: bool,
    restart: Restart,
}

/// What an animation contributes at a time: the progress through its simple duration,
/// the repeat iteration, and the begin that orders it in the sandwich.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    pub percent: f32,
    pub repeat: u32,
    pub priority: SmilTime,
}

impl Timing {
    /// SVGSMILElement::ParseBeginOrEnd and the timing attribute getters.
    pub fn parse(e: &scraper::node::Element) -> Timing {
        let list = |v: Option<&str>, events: &mut bool, offsets: &mut bool| -> Vec<SmilTime> {
            let mut out = Vec::new();
            for item in v.unwrap_or("").split(';').filter(|i| !i.trim().is_empty()) {
                match clock(item) {
                    Some(t) => {
                        out.push(t);
                        *offsets = true;
                    }
                    // an event, syncbase, repeat or accessKey condition
                    None => *events = true,
                }
            }
            out.sort_unstable();
            out
        };
        let (mut no, mut no2, mut has_end_events, mut has_end_attr) = (false, false, false, false);
        let mut begins = list(e.attr("begin"), &mut no, &mut no2);
        if e.attr("begin").is_none() {
            begins.push(0);
        }
        let ends = list(e.attr("end"), &mut has_end_events, &mut has_end_attr);
        let positive = |v: Option<&str>| v.and_then(clock).filter(|&t| t > 0).unwrap_or(UNRESOLVED);
        let max = e
            .attr("max")
            .and_then(clock)
            .filter(|&t| t > 0)
            .unwrap_or(INDEFINITE);
        let min = e
            .attr("min")
            .and_then(clock)
            .filter(|&t| t >= 0)
            .unwrap_or(0);
        Timing {
            begins,
            ends,
            has_end_attr,
            has_end_events,
            dur: positive(e.attr("dur")),
            repeat_dur: positive(e.attr("repeatDur")),
            repeat_count: repeat_count(e.attr("repeatCount")),
            min,
            max,
            freeze: e.attr("fill").map(str::trim) == Some("freeze"),
            restart: match e.attr("restart").map(str::trim) {
                Some("whenNotActive") => Restart::WhenNotActive,
                Some("never") => Restart::Never,
                _ => Restart::Always,
            },
        }
    }

    /// SimpleDuration: an unresolved dur is indefinite.
    fn simple(&self) -> SmilTime {
        self.dur.min(INDEFINITE)
    }

    /// Whether it repeats with no end.
    fn loops(&self) -> bool {
        finite(self.simple()) && !finite(self.repeating())
    }

    /// SVGSMILElement::RepeatingDuration
    fn repeating(&self) -> SmilTime {
        let simple = self.simple();
        if !finite(simple)
            || simple == 0
            || (self.repeat_dur == UNRESOLVED && self.repeat_count.is_nan())
        {
            return simple;
        }
        let repeat_dur = self.repeat_dur.min(INDEFINITE);
        // SMILTime::Repeat: TimeDelta * double, truncated
        let by_count = if self.repeat_count.is_finite() {
            from_seconds(simple as f64 * self.repeat_count / 1e6)
        } else {
            INDEFINITE
        };
        if by_count != UNRESOLVED {
            repeat_dur.min(by_count)
        } else {
            repeat_dur
        }
    }

    /// SVGSMILElement::ResolveActiveEnd
    fn active_end(&self, begin: SmilTime) -> SmilTime {
        let mut end = INDEFINITE;
        if !self.ends.is_empty() {
            match self.ends.iter().find(|&&e| e > begin) {
                Some(&e) => end = e,
                None if !(self.has_end_events || !self.has_end_attr) => return UNRESOLVED,
                None => {}
            }
        }
        let preliminary = if end != UNRESOLVED
            && self.dur == UNRESOLVED
            && self.repeat_dur == UNRESOLVED
            && self.repeat_count.is_nan()
        {
            sub(end, begin)
        } else if !finite(end) {
            self.repeating()
        } else {
            self.repeating().min(sub(end, begin))
        };
        let (min, max) = if self.min > self.max {
            (0, INDEFINITE)
        } else {
            (self.min, self.max)
        };
        add(begin, max.min(min.max(preliminary)))
    }

    /// The intervals the element plays, in order, as the time container resolves them
    /// (ResolveInterval from the end of the previous one; restart="always" cuts an interval
    /// at the next begin), ending after the document begins.
    fn intervals(&self, until: SmilTime) -> Vec<(SmilTime, SmilTime)> {
        let mut out: Vec<(SmilTime, SmilTime)> = Vec::new();
        let mut begin_after = EARLIEST;
        let mut from = 0;
        while from < self.begins.len() {
            let Some(i) = (from..self.begins.len()).find(|&i| self.begins[i] >= begin_after) else {
                break;
            };
            let b = self.begins[i];
            if !finite(b) {
                break;
            }
            let mut end = self.active_end(b);
            if end == UNRESOLVED {
                break;
            }
            if self.restart == Restart::Always
                && let Some(&next) = self.begins[i + 1..].iter().find(|&&n| n > b)
                && next < end
            {
                end = next;
            }
            if end > 0 {
                out.push((b, end));
                if self.restart == Restart::Never || b > until {
                    break;
                }
            }
            from = i + 1;
            begin_after = end;
        }
        out
    }

    /// The progress state at `t` (SVGSMILElement::CalculateProgressState), or None when
    /// the animation doesn't contribute then (IsContributing).
    pub fn progress(&self, t: SmilTime) -> Option<Progress> {
        let intervals = self.intervals(t);
        let &(begin, end) = intervals.iter().rev().find(|i| i.0 <= t)?;
        let active = t < end;
        if !active && !self.freeze {
            return None;
        }
        let repeating = self.repeating();
        if active && !self.freeze && t > add(begin, repeating) {
            return None;
        }
        let simple = self.simple();
        let priority = begin;
        if simple == INDEFINITE {
            return Some(Progress {
                percent: 0.,
                repeat: 0,
                priority,
            });
        }
        let active_time = sub(t, begin);
        let (repeat, simple_time) = if t >= end || active_time > repeating {
            let last = if t >= end { sub(end, begin) } else { repeating };
            if !finite(last) {
                return Some(Progress {
                    percent: 0.,
                    repeat: 0,
                    priority,
                });
            }
            let (r, st) = (last / simple, last % simple);
            if st != 0 {
                (r, st - 1)
            } else {
                (r - 1, simple)
            }
        } else {
            (active_time / simple, active_time % simple)
        };
        Some(Progress {
            percent: (simple_time as f64 / simple as f64) as f32,
            repeat: repeat.clamp(0, u32::MAX as i64) as u32,
            priority,
        })
    }

    /// Whether the element changes after `t` (it has an interval still to play, or its
    /// progress moves in the current one).
    pub fn changes_after(&self, t: SmilTime) -> bool {
        self.intervals(t)
            .iter()
            .any(|&(b, e)| e > t && (b > t || self.simple() != INDEFINITE || e != INDEFINITE))
    }

    /// What the element does after `t`: whether it changes, and its period when it
    /// repeats forever from an interval already begun.
    pub fn activity(&self, t: SmilTime) -> Act {
        if !self.changes_after(t) {
            return Act::default();
        }
        let simple = self.simple();
        let forever =
            self.repeating() == INDEFINITE && self.ends.is_empty() && self.max == INDEFINITE;
        let begun = self.intervals(t).iter().any(|&(b, e)| b <= t && e > t);
        if forever && begun && finite(simple) && simple > 0 {
            Act {
                changes: true,
                aperiodic: false,
                period_ms: Some(simple as f64 / 1e3),
            }
        } else {
            Act {
                changes: true,
                aperiodic: true,
                period_ms: None,
            }
        }
    }
}

/// SVGAnimationElement::CalculateKeyTimesIndex
fn key_times_index(key_times: &[f32], percent: f32, discrete: bool) -> usize {
    let mut count = key_times.len();
    if count > 0 && !discrete {
        count -= 1;
    }
    let mut index = 1;
    while index < count {
        if key_times[index] > percent {
            break;
        }
        index += 1;
    }
    index - 1
}

/// gfx::CubicBezier::SolveWithEpsilon for x in [0, 1].
pub fn cubic_bezier(p1x: f64, p1y: f64, p2x: f64, p2y: f64, x: f64, epsilon: f64) -> f64 {
    let cx = 3.0 * p1x;
    let bx = 3.0 * (p2x - p1x) - cx;
    let ax = 1.0 - cx - bx;
    let cy = 3.0 * p1y;
    let by = 3.0 * (p2y - p1y) - cy;
    let ay = 1.0 - cy - by;
    let sample_x = |t: f64| ((ax * t + bx) * t + cx) * t;
    let sample_y = |t: f64| ((ay * t + by) * t + cy) * t;
    let deriv_x = |t: f64| (3.0 * ax * t + 2.0 * bx) * t + cx;
    const SAMPLES: usize = 11;
    const EPS: f64 = 1e-7;
    if x < 0. || x > 1. {
        // end-point gradients (unused for SMIL and keyframe progress in [0, 1])
        return x;
    }
    let delta_t = 1.0 / (SAMPLES - 1) as f64;
    let samples: Vec<f64> = (0..SAMPLES).map(|i| sample_x(i as f64 * delta_t)).collect();
    let (mut t0, mut t1, mut t2) = (0., 0., x);
    for i in 1..SAMPLES {
        if x <= samples[i] {
            t1 = delta_t * i as f64;
            t0 = t1 - delta_t;
            t2 = t0 + (t1 - t0) * (x - samples[i - 1]) / (samples[i] - samples[i - 1]);
            break;
        }
    }
    let newton_epsilon = EPS.min(epsilon);
    let mut x2 = 0.;
    let mut solved = None;
    for _ in 0..4 {
        x2 = sample_x(t2) - x;
        if x2.abs() < newton_epsilon {
            solved = Some(t2);
            break;
        }
        let d2 = deriv_x(t2);
        if d2.abs() < EPS {
            break;
        }
        t2 -= x2 / d2;
    }
    let t = match solved {
        Some(t) => t,
        None if x2.abs() < epsilon => t2,
        None => {
            // bisection
            loop {
                if t0 >= t1 {
                    break t2;
                }
                let x3 = sample_x(t2);
                if (x3 - x).abs() < epsilon {
                    break t2;
                }
                if x > x3 {
                    t0 = t2;
                } else {
                    t1 = t2;
                }
                t2 = (t1 + t0) * 0.5;
            }
        }
    };
    sample_y(t)
}

/// The values-animation keyframe and its effective percent
/// (CurrentValuesForValuesAnimation), or `None` when the values are unusable.
fn keyframe(
    e: &scraper::node::Element,
    n: usize,
    percent: f32,
    discrete: bool,
    dur_s: f64,
) -> Option<(usize, usize, f32)> {
    if percent == 1. || n == 1 {
        return Some((n - 1, n - 1, 1.));
    }
    let key_times: Vec<f32> = e
        .attr("keyTimes")
        .map(|k| {
            k.split(';')
                .filter(|s| !s.trim().is_empty())
                .filter_map(|s| s.trim().parse().ok())
                .collect()
        })
        .unwrap_or_default();
    let key_times = if key_times.len() == n {
        key_times
    } else {
        vec![]
    };
    let mut index = key_times_index(&key_times, percent, discrete);
    if discrete {
        if key_times.is_empty() {
            index = (percent * n as f32) as usize;
        }
        let i = index.min(n - 1);
        return Some((i, i, 0.));
    }
    let (from_p, to_p) = if !key_times.is_empty() {
        (key_times[index], key_times[index + 1])
    } else {
        index = (percent * (n - 1) as f32).floor() as usize;
        (
            index as f32 / (n - 1) as f32,
            (index + 1) as f32 / (n - 1) as f32,
        )
    };
    if index == n - 1 {
        index -= 1;
    }
    let mut eff = (percent - from_p) / (to_p - from_p);
    if e.attr("calcMode") == Some("spline") {
        let splines: Vec<f32> =
            path::numbers(&e.attr("keySplines").unwrap_or("").replace(';', " "));
        let s = splines.get(index * 4..index * 4 + 4)?;
        // SolveEpsilon(duration)
        let epsilon = 1. / (200. * dur_s);
        eff = cubic_bezier(
            s[0] as f64,
            s[1] as f64,
            s[2] as f64,
            s[3] as f64,
            eff as f64,
            epsilon,
        ) as f32;
    }
    Some((index, index + 1, eff))
}

/// A number with an optional unit suffix.
fn split_unit(v: &str) -> Option<(f32, &str)> {
    let v = v.trim();
    let end = v
        .find(|c: char| c.is_ascii_alphabetic() || c == '%')
        .unwrap_or(v.len());
    let mut c = path::Cursor::new(&v[..end]);
    let n = c.number()?;
    c.done().then_some((n, &v[end..]))
}

/// SVGAnimateElement::CalculateAnimationValue for one keyframe pair, as the string the
/// animated property serializes to.
fn animate_value(name: &str, from: &str, to: &str, p: f32, discrete: bool) -> String {
    let pick = || {
        if p < 0.5 && p != 1. {
            from.trim().to_string()
        } else {
            to.trim().to_string()
        }
    };
    if name == "d" {
        let (f, t) = (path::segments(from), path::segments(to));
        if discrete {
            return path::serialize(if p < 0.5 { &f } else { &t });
        }
        return match path::blend_paths(&f, &t, p) {
            Some(b) => path::serialize(&b),
            None => pick(),
        };
    }
    match (split_unit(from), split_unit(to)) {
        (Some((a, ua)), Some((b, ub))) if ua == ub => {
            let v = if discrete {
                if p < 0.5 { a } else { b }
            } else {
                (b - a) * p + a
            };
            format!("{}{}", path::number_string(v as f64), ub)
        }
        _ => pick(),
    }
}

/// SVGTransform parameters of an animateTransform value: (angle, cx, cy) for rotate and
/// skews, (x, y) for translate and scale.
fn transform_args(kind: &str, v: &str) -> Option<[f32; 3]> {
    let n = path::numbers(v);
    Some(match (kind, n.as_slice()) {
        ("translate", [x]) => [*x, 0., 0.],
        ("translate", [x, y]) => [*x, *y, 0.],
        ("scale", [s]) => [*s, *s, 0.],
        ("scale", [x, y]) => [*x, *y, 0.],
        ("rotate", [a]) => [*a, 0., 0.],
        ("rotate", [a, cx, cy]) => [*a, *cx, *cy],
        ("skewX" | "skewY", [a]) => [*a, 0., 0.],
        _ => return None,
    })
}

/// SVGTransformDistance(from, to).ScaledDistance(p).AddToSVGTransform(from), as a matrix.
fn blend_transform(kind: &str, f: [f32; 3], t: [f32; 3], p: f32) -> Aff {
    // translate/scale: the distance sits in a double AffineTransform scaled by p, then
    // clamped to float and added to the float parameters; angles and centers stay float
    let dbl = |a: f32, b: f32| a + ((b - a) as f64 * p as f64) as f32;
    let flt = |a: f32, b: f32| a + (b - a) * p;
    match kind {
        "translate" => Aff::translate(dbl(f[0], t[0]) as f64, dbl(f[1], t[1]) as f64),
        "scale" => Aff::scale(dbl(f[0], t[0]) as f64, dbl(f[1], t[1]) as f64),
        "rotate" => {
            let (a, cx, cy) = (
                flt(f[0], t[0]) as f64,
                flt(f[1], t[1]) as f64,
                flt(f[2], t[2]) as f64,
            );
            Aff::translate(cx, cy)
                .mul(&Aff::rotate(a))
                .mul(&Aff::translate(-cx, -cy))
        }
        "skewX" => Aff([
            1.,
            0.,
            (flt(f[0], t[0]) as f64).to_radians().tan(),
            1.,
            0.,
            0.,
        ]),
        _ => Aff([
            1.,
            (flt(f[0], t[0]) as f64).to_radians().tan(),
            0.,
            1.,
            0.,
            0.,
        ]),
    }
}

/// The element's SMIL animations (its animation children) at document time `t`.
pub fn sample(el: &ElementRef, t: SmilTime) -> Animated {
    let mut out = Animated {
        attrs: HashMap::new(),
        transforms: Vec::new(),
    };
    let mut anims: Vec<(SmilTime, usize, ElementRef, Progress, SmilTime)> = Vec::new();
    for (order, c) in el.children().filter_map(ElementRef::wrap).enumerate() {
        if !matches!(c.value().name(), "animate" | "animateTransform" | "set") {
            continue;
        }
        let timing = Timing::parse(c.value());
        // a settled page shows what loops forever as it is without the animation
        if t == LATEST && timing.loops() {
            continue;
        }
        let Some(p) = timing.progress(t) else {
            continue;
        };
        anims.push((p.priority, order, c, p, timing.dur));
    }
    // the sandwich: earlier interval begins first, then document order
    anims.sort_by_key(|a| (a.0, a.1));
    for (_, _, el, progress, dur) in anims {
        let e = el.value();
        let percent = progress.percent;
        let dur_s = if finite(dur) { dur as f64 / 1e6 } else { 100. };
        let values: Vec<String> = match (e.attr("values"), e.attr("from"), e.attr("to")) {
            (Some(v), _, _) => v
                .split(';')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
            (None, Some(f), Some(t)) => vec![f.to_string(), t.to_string()],
            _ => vec![],
        };
        match e.name() {
            "set" => {
                if let (Some(n), Some(v)) = (e.attr("attributeName"), e.attr("to")) {
                    out.attrs.insert(n.to_string(), v.trim().to_string());
                }
            }
            "animate" => {
                let Some(name) = e.attr("attributeName") else {
                    continue;
                };
                if values.is_empty() {
                    continue;
                }
                // types without addition (visibility, strings) animate discretely
                let numeric = name == "d" || values.iter().all(|v| split_unit(v).is_some());
                let discrete = e.attr("calcMode") == Some("discrete") || !numeric;
                let Some((i, j, p)) = keyframe(e, values.len(), percent, discrete, dur_s) else {
                    continue;
                };
                let p = if discrete && p != 1. { 0. } else { p };
                let v = if i == j {
                    animate_value(name, &values[i], &values[i], 0., true)
                } else {
                    animate_value(name, &values[i], &values[j], p, discrete)
                };
                out.attrs.insert(name.to_string(), v);
            }
            "animateTransform" => {
                let kind = e.attr("type").unwrap_or("translate");
                if values.is_empty() {
                    continue;
                }
                let discrete = e.attr("calcMode") == Some("discrete");
                let Some((i, j, p)) = keyframe(e, values.len(), percent, discrete, dur_s) else {
                    continue;
                };
                let (Some(f), Some(t)) = (
                    transform_args(kind, &values[i]),
                    transform_args(kind, &values[j]),
                ) else {
                    continue;
                };
                let p = if discrete {
                    if p < 0.5 { 0. } else { 1. }
                } else {
                    p
                };
                let additive = e.attr("additive") == Some("sum");
                out.transforms
                    .push((blend_transform(kind, f, t, p), additive));
            }
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyframes_without_an_end_blend_with_the_initial_value() {
        let frames = [(
            "in".to_string(),
            vec![(
                0.,
                vec![
                    ("opacity".to_string(), "0".to_string()),
                    ("transform".to_string(), "translateY(8px)".to_string()),
                ],
            )],
        )]
        .into_iter()
        .collect();
        let of = |extra: &[(&str, &str)], ms: f64| {
            let mut decls = vec![("animation".to_string(), "in 1s linear both".to_string())];
            decls.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
            css_sample(&decls, &frames, ms)
                .into_iter()
                .map(|(_, v)| v)
                .collect::<Vec<_>>()
        };
        assert_eq!(of(&[], 0.), ["0", "translateY(8px)"]);
        assert_eq!(of(&[], 250.), ["0.25", "translateY(6px)"]);
        assert_eq!(of(&[("opacity", "0.5")], 500.)[0], "0.25");
        assert_eq!(of(&[], f64::INFINITY), ["1", "none"]);
    }
    #[test]
    fn numbers_as_blink_writes_them() {
        assert_eq!(path::number_string(188.0234), "188.023");
        assert_eq!(path::number_string(-0.5), "-0.5");
        assert_eq!(path::number_string(1234567.), "1234570");
        assert_eq!(path::number_string(0.000123), "0.000123");
        assert_eq!(path::number_string(3.), "3");
    }

    fn timing(attrs: &str) -> Timing {
        let doc = scraper::Html::parse_fragment(&format!("<svg><animate {attrs}/></svg>"));
        let el = doc
            .select(&scraper::Selector::parse("animate").unwrap())
            .next()
            .unwrap();
        Timing::parse(el.value())
    }

    #[test]
    fn intervals_repeat_freeze_and_remove() {
        let ms = |v: f64| from_ms(v);
        let pct = |t: &Timing, at: f64| t.progress(ms(at)).map(|p| (p.percent, p.repeat));
        let a = timing(r#"dur="1s" repeatCount="2" fill="freeze""#);
        assert_eq!(pct(&a, 250.), Some((0.25, 0)));
        assert_eq!(pct(&a, 1250.), Some((0.25, 1)));
        // frozen at the end of the last repeat
        assert_eq!(pct(&a, 5000.), Some((1., 1)));
        let b = timing(r#"dur="1s" repeatCount="1.5""#);
        assert_eq!(pct(&b, 1499.), Some((0.499, 1)));
        assert_eq!(pct(&b, 1500.), None);
        let c = timing(r#"dur="1s" begin="2s""#);
        assert_eq!(pct(&c, 1999.), None);
        assert_eq!(pct(&c, 2500.), Some((0.5, 0)));
        // a negative begin is caught mid-flight; one that ended before 0 never plays
        assert_eq!(
            pct(&timing(r#"dur="2s" begin="-0.5s""#), 0.),
            Some((0.25, 0))
        );
        assert_eq!(
            pct(&timing(r#"dur="1s" begin="-5s" fill="freeze""#), 0.),
            None
        );
        // repeatDur cuts the repeats; begin lists restart
        assert_eq!(
            pct(&timing(r#"dur="1s" repeatDur="2.5s" fill="freeze""#), 9000.),
            Some(((499_999. / 1e6) as f32, 2))
        );
        assert_eq!(
            pct(&timing(r#"dur="1s" begin="0s;3s""#), 3250.),
            Some((0.25, 0))
        );
        assert_eq!(pct(&timing(r#"dur="1s" begin="0s;3s""#), 2000.), None);
        // end cuts the active interval
        assert_eq!(
            pct(
                &timing(r#"dur="1s" repeatCount="indefinite" end="2.5s""#),
                2600.
            ),
            None
        );
        assert_eq!(
            pct(&timing(r#"dur="1s" repeatCount="indefinite""#), 12345.),
            Some((0.345, 12))
        );
    }

    #[test]
    fn css_timing() {
        let a = |s: &str| shorthand(s);
        let p = |s: &str, t: f64| css_progress(&a(s), t);
        assert_eq!(p("x 2s linear", 0.5), Some(0.25));
        assert_eq!(p("x 2s linear", 2.5), None);
        assert_eq!(p("x 2s linear forwards", 2.5), Some(1.));
        assert_eq!(p("x 1s linear infinite alternate", 1.25), Some(0.75));
        assert_eq!(p("x 1s linear 1s", 0.5), None);
        assert_eq!(p("x 1s linear 1s backwards", 0.5), Some(0.));
        assert_eq!(p("x 1s linear -0.25s infinite", 0.), Some(0.25));
        assert_eq!(
            interpolate("none", "translateY(-6px)", 0.5),
            "translateY(-3px)"
        );
    }

    #[test]
    fn linear_spline_is_identity() {
        for x in [0.1, 0.37, 0.5, 0.9] {
            assert!((cubic_bezier(0., 0., 1., 1., x, 1e-7) - x).abs() < 1e-6);
        }
    }
}

// ---------------------------------------------------------------------------------------
// CSS animations (of SVG content and of HTML elements) at a document time

/// The animation longhands that matter for one sample.
#[derive(Clone, Debug)]
pub struct CssAnim {
    pub name: String,
    /// seconds
    pub duration: f64,
    pub delay: f64,
    easing: Easing,
    pub iterations: f64,
    direction: String,
    fill: String,
    paused: bool,
}

impl Default for CssAnim {
    fn default() -> Self {
        CssAnim {
            name: "none".into(),
            duration: 0.,
            delay: 0.,
            easing: Easing::Bezier(EASE),
            iterations: 1.,
            direction: "normal".into(),
            fill: "none".into(),
            paused: false,
        }
    }
}

const EASE: [f64; 4] = [0.25, 0.1, 0.25, 1.];

/// A timing function: cubic-bezier or steps(n, position).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Easing {
    Bezier([f64; 4]),
    /// steps and the jump position: start, end, none, both
    Steps(u32, u8),
}

impl Easing {
    fn eval(&self, x: f64) -> f64 {
        match *self {
            Easing::Bezier([x1, y1, x2, y2]) => {
                if (x1, y1, x2, y2) == (0., 0., 1., 1.) {
                    return x;
                }
                cubic_bezier(x1, y1, x2, y2, x.clamp(0., 1.), 1e-7)
            }
            Easing::Steps(n, pos) => {
                // StepsTimingFunction::Evaluate (before flag unset)
                let n = n as f64;
                let mut step = (x * n).floor();
                if pos == 0 || pos == 3 {
                    step += 1.;
                }
                if x >= 0. && step < 0. {
                    step = 0.;
                }
                let jumps = match pos {
                    3 => n + 1.,
                    2 => n - 1.,
                    _ => n,
                };
                if x <= 1. && step > jumps {
                    step = jumps;
                }
                step / jumps
            }
        }
    }
}

fn time(v: &str) -> Option<f64> {
    let v = v.trim();
    if let Some(n) = v.strip_suffix("ms") {
        return n.parse::<f64>().ok().map(|n| n / 1000.);
    }
    v.strip_suffix('s')?.parse().ok()
}

fn easing(v: &str) -> Option<Easing> {
    let v = v.trim();
    Some(Easing::Bezier(match v {
        "ease" => EASE,
        "linear" => [0., 0., 1., 1.],
        "ease-in" => [0.42, 0., 1., 1.],
        "ease-out" => [0., 0., 0.58, 1.],
        "ease-in-out" => [0.42, 0., 0.58, 1.],
        "step-start" => return Some(Easing::Steps(1, 0)),
        "step-end" => return Some(Easing::Steps(1, 1)),
        _ => {
            if let Some(args) = v.strip_prefix("steps(").and_then(|a| a.strip_suffix(')')) {
                let mut it = args.split(',').map(str::trim);
                let n: u32 = it.next()?.parse().ok()?;
                let pos = match it.next() {
                    None | Some("end" | "jump-end") => 1,
                    Some("start" | "jump-start") => 0,
                    Some("jump-none") => 2,
                    Some("jump-both") => 3,
                    _ => return None,
                };
                if n == 0 || (pos == 2 && n < 2) {
                    return None;
                }
                return Some(Easing::Steps(n, pos));
            }
            let args = v.strip_prefix("cubic-bezier(")?.strip_suffix(')')?;
            let n: Vec<f64> = args
                .split(',')
                .filter_map(|a| a.trim().parse().ok())
                .collect();
            [*n.first()?, *n.get(1)?, *n.get(2)?, *n.get(3)?]
        }
    }))
}

/// The `animation` shorthand's single-animation syntax: the first time is the duration,
/// the second the delay; keywords by kind; the remaining identifier is the name.
fn shorthand(v: &str) -> CssAnim {
    let mut a = CssAnim::default();
    let mut times = 0;
    for tok in crate::value::split_top(v, ' ') {
        let tok = tok.trim();
        if tok.is_empty() {
            continue;
        }
        if let Some(t) = time(tok) {
            if times == 0 {
                a.duration = t
            } else {
                a.delay = t
            }
            times += 1;
        } else if let Some(e) = easing(tok) {
            a.easing = e;
        } else if tok == "infinite" {
            a.iterations = f64::INFINITY;
        } else if let Ok(n) = tok.parse::<f64>() {
            a.iterations = n;
        } else if matches!(
            tok,
            "normal" | "reverse" | "alternate" | "alternate-reverse"
        ) && a.direction == "normal"
            && tok != "normal"
        {
            a.direction = tok.into();
        } else if matches!(tok, "forwards" | "backwards" | "both") {
            a.fill = tok.into();
        } else if tok == "paused" {
            a.paused = true;
        } else if !matches!(tok, "running" | "normal" | "none") {
            a.name = tok.into();
        }
    }
    a
}

/// The element's animations from its cascaded declarations (in cascade order): the
/// shorthand resets the list, each longhand sets its column (repeating its list).
pub fn css_animations(decls: &[(String, String)]) -> Vec<CssAnim> {
    let mut list: Vec<CssAnim> = Vec::new();
    for (k, v) in decls {
        let items = || crate::value::split_top(v, ',');
        let each = |list: &mut Vec<CssAnim>, f: &dyn Fn(&mut CssAnim, &str)| {
            let vals = items();
            if vals.is_empty() {
                return;
            }
            for (i, a) in list.iter_mut().enumerate() {
                f(a, vals[i % vals.len()].trim());
            }
        };
        match k.as_str() {
            "animation" => list = items().iter().map(|a| shorthand(a)).collect(),
            "animation-name" => {
                // the name list sets the number of animations
                let names = items();
                list.resize_with(names.len(), CssAnim::default);
                for (a, n) in list.iter_mut().zip(names) {
                    a.name = n.trim().to_string();
                }
            }
            "animation-delay" => each(&mut list, &|a, t| a.delay = time(t).unwrap_or(a.delay)),
            "animation-duration" => each(&mut list, &|a, t| {
                a.duration = time(t).unwrap_or(a.duration)
            }),
            "animation-timing-function" => {
                each(&mut list, &|a, t| a.easing = easing(t).unwrap_or(a.easing))
            }
            "animation-iteration-count" => each(&mut list, &|a, t| {
                a.iterations = if t == "infinite" {
                    f64::INFINITY
                } else {
                    t.parse()
                        .ok()
                        .filter(|n: &f64| *n >= 0.)
                        .unwrap_or(a.iterations)
                }
            }),
            "animation-direction" => each(&mut list, &|a, t| a.direction = t.to_string()),
            "animation-fill-mode" => each(&mut list, &|a, t| a.fill = t.to_string()),
            "animation-play-state" => each(&mut list, &|a, t| a.paused = t == "paused"),
            _ => {}
        }
    }
    list
}

/// Web Animations' timing model for one CSS animation at local time `t` (seconds):
/// the iteration progress after direction and the current iteration, or None outside the
/// active interval without a fill (CalculatePhase, CalculateActiveTime,
/// CalculateSimpleIterationProgress, CalculateCurrentIteration, CalculateDirectedProgress).
fn css_progress(a: &CssAnim, t: f64) -> Option<f64> {
    // a paused animation holds at its start
    let t = if a.paused { 0. } else { t };
    // a settled page shows what loops forever as it is without the animation
    if t.is_infinite() && a.iterations.is_infinite() {
        return None;
    }
    let ad = if a.duration == 0. || a.iterations == 0. {
        0.
    } else {
        a.duration * a.iterations
    };
    let end_time = (a.delay + ad).max(0.);
    let before_boundary = a.delay.min(end_time).max(0.);
    let after_boundary = (a.delay + ad).min(end_time).max(0.);
    #[derive(PartialEq)]
    enum Phase {
        Before,
        Active,
        After,
    }
    let phase = if t < before_boundary {
        Phase::Before
    } else if t >= after_boundary && !(ad.is_infinite()) {
        Phase::After
    } else {
        Phase::Active
    };
    let backwards = matches!(a.fill.as_str(), "backwards" | "both");
    let forwards = matches!(a.fill.as_str(), "forwards" | "both");
    let active_time = match phase {
        Phase::Before if backwards => (t - a.delay).max(0.),
        Phase::Before => return None,
        Phase::Active => t - a.delay,
        Phase::After if forwards => (t - a.delay).min(ad).max(0.),
        Phase::After => return None,
    };
    let overall = if a.duration == 0. {
        if phase == Phase::Before {
            0.
        } else {
            a.iterations
        }
    } else {
        active_time / a.duration
    };
    let mut simple = if overall.is_infinite() {
        0.
    } else {
        overall % 1.
    };
    if simple == 0.
        && phase != Phase::Before
        && active_time == ad
        && a.iterations != 0.
        && overall != 0.
    {
        simple = 1.;
    }
    let iteration = if phase == Phase::After && a.iterations.is_infinite() {
        f64::INFINITY
    } else if simple == 1. {
        overall.floor() - 1.
    } else {
        overall.floor()
    };
    let forward = match a.direction.as_str() {
        "reverse" => false,
        "alternate" => iteration % 2. == 0. || iteration.is_infinite(),
        "alternate-reverse" => !(iteration % 2. == 0. || iteration.is_infinite()),
        _ => true,
    };
    Some(if forward { simple } else { 1. - simple })
}

/// One transform function: name and arguments as (value, unit).
type Function = (String, Vec<(f64, String)>);

fn functions(v: &str) -> Option<Vec<Function>> {
    let mut out = Vec::new();
    let mut rest = v.trim();
    if rest == "none" {
        return Some(out);
    }
    while !rest.is_empty() {
        let open = rest.find('(')?;
        let close = rest[open..].find(')')? + open;
        let name = rest[..open].trim().to_string();
        let mut args = Vec::new();
        for a in rest[open + 1..close]
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|a| !a.is_empty())
        {
            let end = a
                .find(|c: char| c.is_ascii_alphabetic() || c == '%')
                .unwrap_or(a.len());
            args.push((a[..end].parse().ok()?, a[end..].to_string()));
        }
        out.push((name, args));
        rest = rest[close + 1..].trim_start();
    }
    Some(out)
}

/// A transform function as its primitive (TransformOperation's blend type): translateX(a)
/// is translate(a, 0), scaleY(b) is scale(1, b), rotateZ is rotate.
fn primitive(f: &Function) -> Function {
    let (name, args) = f;
    let zero = |u: &str| (0., u.to_string());
    let unit = |i: usize| args.get(i).map_or("px".to_string(), |a| a.1.clone());
    match name.as_str() {
        "translateX" => ("translate".into(), vec![args[0].clone(), zero(&unit(0))]),
        "translateY" => ("translate".into(), vec![zero(&unit(0)), args[0].clone()]),
        "translate" if args.len() == 1 => {
            ("translate".into(), vec![args[0].clone(), zero(&unit(0))])
        }
        "scaleX" => ("scale".into(), vec![args[0].clone(), (1., String::new())]),
        "scaleY" => ("scale".into(), vec![(1., String::new()), args[0].clone()]),
        "scale" if args.len() == 1 => ("scale".into(), vec![args[0].clone(), args[0].clone()]),
        "rotateZ" => ("rotate".into(), args.clone()),
        _ => f.clone(),
    }
}

/// The identity of a function's primitive (what `none` blends as).
fn identity(f: &Function) -> Function {
    let (name, args) = f;
    let v = |n: f64| args.iter().map(|a| (n, a.1.clone())).collect::<Vec<_>>();
    (
        name.clone(),
        if name.starts_with("scale") {
            v(1.)
        } else {
            v(0.)
        },
    )
}

/// CSS interpolation of one property between two keyframe values.
fn interpolate(from: &str, to: &str, p: f64) -> String {
    let discrete = || {
        if p < 0.5 {
            from.trim().to_string()
        } else {
            to.trim().to_string()
        }
    };
    if let (Some(f), Some(t)) = (functions(from), functions(to))
        && !(f.is_empty() && t.is_empty())
    {
        // `none` takes the other side's identity functions; a shared primitive blends
        let f: Vec<Function> = if f.is_empty() {
            t.iter().map(identity).collect()
        } else {
            f
        };
        let t: Vec<Function> = if t.is_empty() {
            f.iter().map(identity).collect()
        } else {
            t
        };
        let pairs: Vec<(Function, Function)> = f
            .iter()
            .zip(&t)
            .map(|(a, b)| {
                if a.0 == b.0 && a.1.len() == b.1.len() {
                    (a.clone(), b.clone())
                } else {
                    (primitive(a), primitive(b))
                }
            })
            .collect();
        if f.len() == t.len()
            && pairs.iter().all(|(a, b)| {
                a.0 == b.0
                    && a.1.len() == b.1.len()
                    && a.1
                        .iter()
                        .zip(&b.1)
                        .all(|(x, y)| x.1 == y.1 || x.0 == 0. || y.0 == 0.)
            })
        {
            // TransformOperation::Blend per primitive: lengths through the float Length blend,
            // angles and numbers in double
            let mut s = String::new();
            for ((name, fa), (_, ta)) in &pairs {
                let args: Vec<String> = fa
                    .iter()
                    .zip(ta)
                    .map(|((a, ua), (b, ub))| {
                        let unit = if ua.is_empty() || *a == 0. { ub } else { ua };
                        let v = if unit == "px"
                            || (unit.is_empty() && name.starts_with("translate"))
                        {
                            (*a as f32 as f64 + (*b as f32 - *a as f32) as f64 * p) as f32 as f64
                        } else {
                            a + (b - a) * p
                        };
                        format!("{v}{unit}")
                    })
                    .collect();
                s.push_str(&format!("{name}({}) ", args.join(", ")));
            }
            return s.trim_end().to_string();
        }
        // mismatched lists interpolate as matrices in Blink; not modelled
        return discrete();
    }
    if let (Some((a, ua)), Some((b, ub))) = (split_unit(from), split_unit(to))
        && (ua == ub || a == 0. || b == 0.)
    {
        let unit = if ua.is_empty() { ub } else { ua };
        return format!("{}{unit}", a as f64 + (b as f64 - a as f64) * p);
    }
    // colors: premultiplied sRGB, as CSSColorInterpolationType blends legacy colors
    if let (Some(a), Some(b)) = (
        crate::value::parse_color(from),
        crate::value::parse_color(to),
    ) {
        let alpha = (a.a + (b.a - a.a) * p as f32).clamp(0., 1.);
        let ch = |x: f32, y: f32| {
            if alpha == 0. {
                return 0.;
            }
            ((x * a.a + (y * b.a - x * a.a) * p as f32) / alpha).clamp(0., 1.)
        };
        let (r, g, bl) = (ch(a.r, b.r), ch(a.g, b.g), ch(a.b, b.b));
        return format!("rgba({}, {}, {}, {})", r * 255., g * 255., bl * 255., alpha);
    }
    discrete()
}

/// The initial value of a property that keyframes blend with when they leave out an end
/// (`from { opacity: 0 }`) and the element does not set it; empty when it depends on more
/// than the property, which changes halfway.
fn initial(prop: &str) -> &'static str {
    match prop {
        "opacity" | "fill-opacity" | "stroke-opacity" => "1",
        "transform" | "filter" => "none",
        "background-color" => "transparent",
        "stroke-dashoffset" | "letter-spacing" | "word-spacing" | "border-radius" => "0",
        _ if prop.starts_with("margin") || prop.starts_with("padding") => "0",
        _ => "",
    }
}

/// The declarations the element's CSS animations contribute at document time `t_ms`,
/// given its cascaded declarations (in cascade order) and the sheet's keyframes.
pub fn css_sample(
    decls: &[(String, String)],
    keyframes: &HashMap<String, Vec<(f32, Vec<(String, String)>)>>,
    t_ms: f64,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for a in &css_animations(decls) {
        let Some(frames) = keyframes.get(&a.name) else {
            continue;
        };
        let Some(p) = css_progress(a, t_ms / 1e3) else {
            continue;
        };
        // per property: its keyframes by offset; an interval eases with its start keyframe's
        // timing function (the animation's unless the keyframe sets one)
        let mut props: Vec<String> = Vec::new();
        for (_, d) in frames {
            for (k, _) in d {
                if k != "animation-timing-function" && !props.contains(k) {
                    props.push(k.clone());
                }
            }
        }
        for prop in props {
            let underlying = out
                .iter()
                .rev()
                .chain(decls.iter().rev())
                .find(|d| d.0 == prop)
                .map_or_else(|| initial(&prop).to_string(), |d| d.1.clone());
            let mut ks: Vec<(f64, String, Easing)> = frames
                .iter()
                .filter_map(|(o, d)| {
                    let v = d.iter().rev().find(|x| x.0 == prop)?.1.clone();
                    let e = d
                        .iter()
                        .rev()
                        .find(|x| x.0 == "animation-timing-function")
                        .and_then(|x| easing(&x.1))
                        .unwrap_or(a.easing);
                    Some((*o as f64, v, e))
                })
                .collect();
            ks.sort_by(|x, y| x.0.total_cmp(&y.0));
            if ks.first().is_none_or(|k| k.0 > 0.) {
                ks.insert(0, (0., underlying.clone(), a.easing));
            }
            if ks.last().is_none_or(|k| k.0 < 1.) {
                ks.push((1., underlying.clone(), a.easing));
            }
            // the interval holding p: start ≤ p < end, the last one closed
            let mut i = 0;
            while i + 2 < ks.len() && p >= ks[i + 1].0 {
                i += 1;
            }
            let (s, e) = (&ks[i], &ks[i + 1]);
            let local = if e.0 > s.0 {
                (p - s.0) / (e.0 - s.0)
            } else {
                1.
            };
            let eased = s.2.eval(local);
            let v = if eased == 0. {
                s.1.clone()
            } else if eased == 1. {
                e.1.clone()
            } else {
                interpolate(&s.1, &e.1, eased)
            };
            out.push((prop, v));
        }
    }
    out
}

/// The kind of compositor layer the element's CSS animations give it at `t_ms`: a
/// "transform" one wins over an "effect" one. They do so until they end, and after it too
/// when they fill forwards (ElementAnimations::HasCurrentOrInEffect…).
pub fn css_layer(
    decls: &[(String, String)],
    keyframes: &HashMap<String, Vec<(f32, Vec<(String, String)>)>>,
    t_ms: f64,
) -> Option<&'static str> {
    let mut kind = None;
    for a in css_animations(decls) {
        let Some(frames) = keyframes.get(&a.name) else {
            continue;
        };
        let end = (a.delay + a.duration * a.iterations) * 1e3;
        let current = t_ms.is_finite() && (a.paused || t_ms < end);
        if !current && css_progress(&a, t_ms / 1e3).is_none() {
            continue;
        }
        for (k, _) in frames.iter().flat_map(|(_, d)| d) {
            match k.as_str() {
                "transform" | "translate" | "rotate" | "scale" => return Some("transform"),
                "opacity" | "filter" | "backdrop-filter" => kind = Some("effect"),
                _ => {}
            }
        }
    }
    kind
}

/// What the CSS animations among `decls` do after `t_ms` (each animation's period is its
/// duration, two for alternate directions; one that ends or starts later is aperiodic).
pub fn css_activity(
    decls: &[(String, String)],
    keyframes: &HashMap<String, Vec<(f32, Vec<(String, String)>)>>,
    t_ms: f64,
) -> Act {
    let mut act = Act::default();
    if t_ms.is_infinite() {
        return act;
    }
    for a in css_animations(decls) {
        if !keyframes.contains_key(&a.name) || a.paused || a.duration <= 0. || a.iterations <= 0. {
            continue;
        }
        let end = (a.delay + a.duration * a.iterations) * 1e3;
        if end <= t_ms {
            continue;
        }
        if a.iterations.is_infinite() && a.delay * 1e3 <= t_ms {
            let cycle = if a.direction.starts_with("alternate") {
                2. * a.duration
            } else {
                a.duration
            } * 1e3;
            act.merge(Act {
                changes: true,
                aperiodic: false,
                period_ms: Some(cycle),
            });
        } else {
            act.merge(Act {
                changes: true,
                aperiodic: true,
                period_ms: None,
            });
        }
    }
    act
}

/// Whether something changes after a time, and when it repeats.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Act {
    pub changes: bool,
    /// something changes that doesn't (yet) repeat forever
    pub aperiodic: bool,
    /// the LCM of the periods of what repeats forever
    pub period_ms: Option<f64>,
}

impl Act {
    pub fn merge(&mut self, o: Act) {
        self.changes |= o.changes;
        self.aperiodic |= o.aperiodic;
        if let Some(p) = o.period_ms {
            self.period_ms = Some(self.period_ms.map_or(p, |q| lcm_ms(q, p)));
        }
    }

    /// The time after which everything repeats, when known.
    pub fn period(&self) -> Option<f64> {
        if self.aperiodic { None } else { self.period_ms }
    }
}

/// What the SMIL and CSS animations in `root`'s subtree do after `t_ms`; `decls` gives an
/// element's cascaded declarations.
pub fn subtree_activity(
    root: &ElementRef,
    decls: &dyn Fn(&ElementRef) -> Vec<(String, String)>,
    keyframes: &HashMap<String, Vec<(f32, Vec<(String, String)>)>>,
    t_ms: f64,
) -> Act {
    let mut act = Act::default();
    if t_ms.is_infinite() {
        return act;
    }
    let t = from_ms(t_ms);
    for e in root.descendants().filter_map(ElementRef::wrap) {
        match e.value().name() {
            "animate" | "animateTransform" | "set" => {
                act.merge(Timing::parse(e.value()).activity(t))
            }
            _ if !keyframes.is_empty() => {
                let d = decls(&e);
                if d.iter().any(|d| d.0.starts_with("animation")) {
                    act.merge(css_activity(&d, keyframes, t_ms));
                }
            }
            _ => {}
        }
    }
    act
}

/// The least common multiple of two periods in milliseconds (to 1 ms).
pub fn lcm_ms(a: f64, b: f64) -> f64 {
    let (x, y) = (a.round().max(1.) as u64, b.round().max(1.) as u64);
    let gcd = |mut a: u64, mut b: u64| {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    (x / gcd(x, y) * y) as f64
}
