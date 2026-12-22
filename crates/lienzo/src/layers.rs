//! The layers of `background` and `mask`: every longhand is a list, and a layer takes the
//! entry at its place, going round a list shorter than the images' (css-backgrounds-3 §2.1,
//! css-masking-1 §7).

use crate::value::{
    Color, Image, Len, parse_color, parse_image, parse_len, parse_position_len, split_top, tokens,
};

/// How a layer's image repeats along one axis (`background-repeat`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tiling {
    Repeat,
    NoRepeat,
    /// whole tiles, with even gaps between them
    Space,
    /// as many tiles as fit once they are resized
    Round,
}

/// The box a layer is placed in, or cut to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Border,
    Padding,
    Content,
    /// the glyphs of the box's text (`background-clip` only)
    Text,
}

/// `background-size`; `auto` is [`Len::Auto`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Size {
    Cover,
    Contain,
    Explicit(Len, Len),
}

/// How a mask layer goes over the ones below it (`mask-composite`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Composite {
    Add,
    Subtract,
    Intersect,
    Exclude,
}

/// One layer, with every longhand's value.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    /// None: `none`, which paints nothing
    pub image: Option<Image>,
    pub size: Size,
    /// offsets from the left and top
    pub position: (Len, Len),
    pub repeat: (Tiling, Tiling),
    pub origin: Area,
    pub clip: Area,
    pub composite: Composite,
    /// the image's luminance masks, not its alpha (`mask-mode`)
    pub luminance: bool,
}

/// The longhands as specified; an empty list is the initial value.
#[derive(Clone, Debug, Default, PartialEq)]
struct Lists {
    images: Vec<Option<Image>>,
    size: Vec<Size>,
    x: Vec<Len>,
    y: Vec<Len>,
    repeat: Vec<(Tiling, Tiling)>,
    origin: Vec<Area>,
    clip: Vec<Area>,
    composite: Vec<Composite>,
    luminance: Vec<bool>,
}

/// An element's `background-*` or `mask-*` values.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layers(Option<Box<Lists>>);

impl Layers {
    /// Whether some layer has an image.
    pub fn has_image(&self) -> bool {
        self.images().next().is_some()
    }

    pub fn images(&self) -> impl Iterator<Item = &Image> {
        self.0.iter().flat_map(|l| l.images.iter().flatten())
    }

    /// The layers, top first; `origin` is the initial origin box (a mask's is the border
    /// box, a background's the padding box).
    pub fn iter(&self, origin: Area) -> impl Iterator<Item = Layer> {
        let count = self.0.as_ref().map_or(0, |l| l.images.len());
        (0..count).map(move |i| self.layer(i, origin))
    }

    /// Whether the text cuts some layer or the color.
    pub fn clips_to_text(&self) -> bool {
        self.0
            .as_ref()
            .is_some_and(|l| l.clip.contains(&Area::Text))
    }

    /// The box the background color fills: the bottom layer's clip.
    pub fn color_clip(&self) -> Area {
        let Some(l) = &self.0 else {
            return Area::Border;
        };
        at(&l.clip, l.images.len().max(1) - 1, Area::Border)
    }

    fn layer(&self, i: usize, origin: Area) -> Layer {
        let initial = Lists::default();
        let l = self.0.as_deref().unwrap_or(&initial);
        Layer {
            image: l.images.get(i).cloned().flatten(),
            size: at(&l.size, i, Size::Explicit(Len::Auto, Len::Auto)),
            position: (at(&l.x, i, Len::Pct(0.)), at(&l.y, i, Len::Pct(0.))),
            repeat: at(&l.repeat, i, (Tiling::Repeat, Tiling::Repeat)),
            origin: at(&l.origin, i, origin),
            clip: at(&l.clip, i, Area::Border),
            composite: at(&l.composite, i, Composite::Add),
            luminance: at(&l.luminance, i, false),
        }
    }

    /// Applies longhand `name` (without its `background-` or `mask-`). None, and nothing
    /// changes, when the value isn't valid.
    pub fn set(&mut self, name: &str, v: &str, font_size: f32, current: Color) -> Option<()> {
        let mut l = self.0.take().unwrap_or_default();
        let done = l.set(name, v, font_size, current);
        self.0 = Some(l);
        done
    }

    /// Longhand `name` takes `from`'s value.
    pub fn copy(&mut self, name: &str, from: &Layers) {
        let initial = Lists::default();
        let from = from.0.as_deref().unwrap_or(&initial);
        let to = self.0.get_or_insert_default();
        match name {
            "image" => to.images = from.images.clone(),
            "size" => to.size = from.size.clone(),
            "position" => (to.x, to.y) = (from.x.clone(), from.y.clone()),
            "position-x" => to.x = from.x.clone(),
            "position-y" => to.y = from.y.clone(),
            "repeat" => to.repeat = from.repeat.clone(),
            "origin" => to.origin = from.origin.clone(),
            "clip" => to.clip = from.clip.clone(),
            "composite" => to.composite = from.composite.clone(),
            "mode" => to.luminance = from.luminance.clone(),
            _ => {}
        }
    }

    /// A `background` or `mask` shorthand; for a background, with its color.
    pub fn shorthand(
        v: &str,
        mask: bool,
        font_size: f32,
        current: Color,
    ) -> Option<(Layers, Option<Color>)> {
        let mut l = Lists::default();
        let mut color = None;
        let parts = split_top(v, ',');
        for (i, part) in parts.iter().enumerate() {
            let last = i + 1 == parts.len();
            let bottom = (last && !mask).then_some(&mut color);
            l.push(part.trim(), mask, bottom, font_size, current)?;
        }
        Some((Layers(Some(Box::new(l))), color))
    }
}

/// The list a `background-*` or `mask-*` longhand sets, and whether it is a mask's.
pub fn longhand(k: &str) -> Option<(bool, &str)> {
    let k = k.strip_prefix("-webkit-").unwrap_or(k);
    let (mask, name) = match k.strip_prefix("mask-") {
        Some(n) => (true, n),
        None => (false, k.strip_prefix("background-")?),
    };
    let known = match name {
        "image" | "size" | "position" | "position-x" | "position-y" | "repeat" | "origin"
        | "clip" => true,
        "composite" | "mode" => mask,
        _ => false,
    };
    known.then_some((mask, name))
}

fn at<T: Copy>(list: &[T], i: usize, initial: T) -> T {
    if list.is_empty() {
        initial
    } else {
        list[i % list.len()]
    }
}

/// Every comma-separated part of `v` through `one`; None when one of them isn't valid.
fn list<T>(v: &str, one: impl Fn(&str) -> Option<T>) -> Option<Vec<T>> {
    split_top(v, ',').iter().map(|p| one(p.trim())).collect()
}

fn size(v: &str, font_size: f32) -> Option<Size> {
    match v {
        "cover" => return Some(Size::Cover),
        "contain" => return Some(Size::Contain),
        _ => {}
    }
    let lens: Vec<Len> = tokens(v)
        .iter()
        .map(|t| {
            parse_len(t, font_size).filter(|l| !matches!(l, Len::Px(v) | Len::Pct(v) if *v < 0.))
        })
        .collect::<Option<_>>()?;
    match lens[..] {
        [w] => Some(Size::Explicit(w, Len::Auto)),
        [w, h] => Some(Size::Explicit(w, h)),
        _ => None,
    }
}

fn repeat(v: &str) -> Option<(Tiling, Tiling)> {
    let one = |t: &str| {
        Some(match t {
            "repeat" => Tiling::Repeat,
            "no-repeat" => Tiling::NoRepeat,
            "space" => Tiling::Space,
            "round" => Tiling::Round,
            _ => return None,
        })
    };
    match tokens(v).iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["repeat-x"] => Some((Tiling::Repeat, Tiling::NoRepeat)),
        ["repeat-y"] => Some((Tiling::NoRepeat, Tiling::Repeat)),
        [both] => one(both).map(|r| (r, r)),
        [x, y] => Some((one(x)?, one(y)?)),
        _ => None,
    }
}

/// A box keyword; an HTML box has no fill or stroke box of its own, so they are its content
/// and border boxes.
fn area(v: &str) -> Option<Area> {
    Some(match v {
        "border-box" | "stroke-box" | "view-box" => Area::Border,
        "padding-box" => Area::Padding,
        "content-box" | "fill-box" => Area::Content,
        _ => return None,
    })
}

fn clip(v: &str, mask: bool) -> Option<Area> {
    match v {
        "text" if !mask => Some(Area::Text),
        "no-clip" if mask => Some(Area::Border),
        _ => area(v),
    }
}

fn composite(v: &str) -> Option<Composite> {
    Some(match v {
        "add" | "source-over" => Composite::Add,
        "subtract" | "source-out" => Composite::Subtract,
        "intersect" | "source-in" => Composite::Intersect,
        "exclude" | "xor" => Composite::Exclude,
        _ => return None,
    })
}

fn luminance(v: &str) -> Option<bool> {
    match v {
        "alpha" | "match-source" => Some(false),
        "luminance" => Some(true),
        _ => None,
    }
}

/// `none` or an image. One lienzo doesn't know is a layer that paints nothing, so the rest
/// of the declaration still applies.
fn image(v: &str, font_size: f32, current: Color) -> Option<Option<Image>> {
    if v == "none" {
        return Some(None);
    }
    if let Some(i) = parse_image(v, font_size, current) {
        return Some(Some(i));
    }
    let other = [
        "image-set(",
        "-webkit-image-set(",
        "cross-fade(",
        "-webkit-cross-fade(",
        "element(",
        "paint(",
        "-webkit-gradient(",
        "-webkit-linear-gradient(",
        "-webkit-radial-gradient(",
    ];
    other.iter().any(|f| v.starts_with(f)).then_some(None)
}

impl Lists {
    fn set(&mut self, name: &str, v: &str, font_size: f32, current: Color) -> Option<()> {
        match name {
            "image" => self.images = list(v, |p| image(p, font_size, current))?,
            "size" => self.size = list(v, |p| size(p, font_size))?,
            "position" => {
                (self.x, self.y) = list(v, |p| parse_position_len(p, font_size))?
                    .into_iter()
                    .unzip();
            }
            // one axis is a position whose other axis is centered
            "position-x" => {
                self.x = list(v, |p| {
                    Some(parse_position_len(&format!("{p} center"), font_size)?.0)
                })?;
            }
            "position-y" => {
                self.y = list(v, |p| {
                    Some(parse_position_len(&format!("center {p}"), font_size)?.1)
                })?;
            }
            "repeat" => self.repeat = list(v, repeat)?,
            "origin" => self.origin = list(v, area)?,
            "clip" => self.clip = list(v, |p| clip(p, false).or_else(|| clip(p, true)))?,
            "composite" => self.composite = list(v, composite)?,
            "mode" => self.luminance = list(v, luminance)?,
            _ => return None,
        }
        Some(())
    }

    /// One layer of a shorthand. `color`: where the last background layer's color goes.
    fn push(
        &mut self,
        v: &str,
        mask: bool,
        mut color: Option<&mut Option<Color>>,
        font_size: f32,
        current: Color,
    ) -> Option<()> {
        let (before, after) = match split_top(v, '/')[..] {
            [ref b] => (tokens(b), Vec::new()),
            [ref b, ref a] => (tokens(b), tokens(a)),
            _ => return None,
        };
        // the size follows the slash: one or two of its tokens
        let sized = if after.is_empty() {
            None
        } else {
            let two = after
                .get(..2)
                .and_then(|t| Some((size(&t.join(" "), font_size)?, 2)));
            Some(two.or_else(|| Some((size(&after[0], font_size)?, 1)))?)
        };
        let rest = &after[sized.map_or(0, |s| s.1)..];
        let (mut img, mut place, mut repeats) = (None, Vec::new(), Vec::new());
        let (mut boxes, mut op, mut lum) = (Vec::new(), None, None);
        for t in before.iter().chain(rest) {
            let t = t.as_str();
            let known = if let Some(i) = image(t, font_size, current) {
                img.replace(i).is_none()
            } else if matches!(
                t,
                "repeat" | "no-repeat" | "space" | "round" | "repeat-x" | "repeat-y"
            ) {
                repeats.push(t);
                true
            } else if area(t).or_else(|| clip(t, mask)).is_some() {
                boxes.push(t);
                boxes.len() <= 2
            } else if !mask && matches!(t, "scroll" | "fixed" | "local") {
                true
            } else if let Some(c) = composite(t).filter(|_| mask) {
                op.replace(c).is_none()
            } else if let Some(l) = luminance(t).filter(|_| mask) {
                lum.replace(l).is_none()
            } else if let Some(c) = one_color(t, current) {
                match &mut color {
                    Some(slot) => slot.replace(c).is_none(),
                    None => false,
                }
            } else {
                place.push(t);
                true
            };
            if !known {
                return None;
            }
        }
        let (x, y) = if place.is_empty() {
            // a size only comes after a position
            if sized.is_some() {
                return None;
            }
            (Len::Pct(0.), Len::Pct(0.))
        } else {
            parse_position_len(&place.join(" "), font_size)?
        };
        self.images.push(img.flatten());
        self.x.push(x);
        self.y.push(y);
        self.size
            .push(sized.map_or(Size::Explicit(Len::Auto, Len::Auto), |s| s.0));
        self.repeat.push(if repeats.is_empty() {
            (Tiling::Repeat, Tiling::Repeat)
        } else {
            repeat(&repeats.join(" "))?
        });
        // one box sets both; `text` and `no-clip` only cut
        let initial = if mask { Area::Border } else { Area::Padding };
        self.origin
            .push(boxes.first().and_then(|b| area(b)).unwrap_or(initial));
        self.clip.push(match boxes.last() {
            Some(b) => clip(b, mask)?,
            None => Area::Border,
        });
        self.composite.push(op.unwrap_or(Composite::Add));
        self.luminance.push(lum.unwrap_or(false));
        Some(())
    }
}

fn one_color(t: &str, current: Color) -> Option<Color> {
    if t.eq_ignore_ascii_case("currentcolor") {
        Some(current)
    } else {
        parse_color(t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn background(v: &str) -> Option<(Vec<Layer>, Option<Color>)> {
        let (l, c) = Layers::shorthand(v, false, 16., Color::BLACK)?;
        Some((l.iter(Area::Padding).collect(), c))
    }

    fn mask(v: &str) -> Vec<Layer> {
        let (l, _) = Layers::shorthand(v, true, 16., Color::BLACK).unwrap();
        l.iter(Area::Border).collect()
    }

    #[test]
    fn a_shorthand_sets_every_longhand() {
        let (l, c) = background(
            "url(a.png) right 10px top / 20px auto repeat-x content-box padding-box, \
             linear-gradient(#000, #fff) center/cover no-repeat #f00",
        )
        .unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].image, Some(Image::Url("a.png".into())));
        assert_eq!(l[0].position, (Len::Calc(100., -10.), Len::Pct(0.)));
        assert_eq!(l[0].size, Size::Explicit(Len::Px(20.), Len::Auto));
        assert_eq!(l[0].repeat, (Tiling::Repeat, Tiling::NoRepeat));
        assert_eq!((l[0].origin, l[0].clip), (Area::Content, Area::Padding));
        assert_eq!(l[1].size, Size::Cover);
        assert_eq!(l[1].position, (Len::Pct(50.), Len::Pct(50.)));
        assert_eq!((l[1].origin, l[1].clip), (Area::Padding, Area::Border));
        assert_eq!(c, parse_color("#f00"));
    }

    #[test]
    fn an_invalid_shorthand_is_dropped() {
        for v in [
            "#f00, #00f",
            "red blue",
            "url(a) url(b)",
            "wat",
            "/ cover",
            "0 0 / cover / cover",
        ] {
            assert_eq!(background(v), None, "{v}");
        }
    }

    #[test]
    fn an_image_nobody_knows_keeps_the_color() {
        let (l, c) = background("image-set(\"a.png\" 1x) #0f0").unwrap();
        assert_eq!(l[0].image, None);
        assert_eq!(c, parse_color("#0f0"));
    }

    #[test]
    fn a_short_list_goes_round() {
        let mut l = Layers::default();
        let set = |l: &mut Layers, k: &str, v: &str| l.set(k, v, 16., Color::BLACK);
        set(&mut l, "size", "1px, 2px 3px").unwrap();
        set(&mut l, "image", "url(a), none, url(c)").unwrap();
        set(&mut l, "position-y", "bottom 4px").unwrap();
        let v: Vec<Layer> = l.iter(Area::Padding).collect();
        assert_eq!(v[2].size, Size::Explicit(Len::Px(1.), Len::Auto));
        assert_eq!(v[1].size, Size::Explicit(Len::Px(2.), Len::Px(3.)));
        assert_eq!(v[1].image, None);
        assert_eq!(v[2].position, (Len::Pct(0.), Len::Calc(100., -4.)));
        assert_eq!(l.images().count(), 2);
        // an invalid value leaves the one before
        assert_eq!(set(&mut l, "size", "wat"), None);
        assert_eq!(l.iter(Area::Padding).next().unwrap().size, v[0].size);
    }

    #[test]
    fn the_color_fills_the_bottom_layers_clip() {
        let mut l = Layers::default();
        assert_eq!(l.color_clip(), Area::Border);
        l.set("clip", "text, padding-box", 16., Color::BLACK)
            .unwrap();
        assert_eq!(l.color_clip(), Area::Text);
        l.set("image", "url(a), url(b)", 16., Color::BLACK).unwrap();
        assert_eq!(l.color_clip(), Area::Padding);
    }

    #[test]
    fn mask_layers_composite() {
        let l = mask("linear-gradient(#fff 0 0) content-box exclude, linear-gradient(#fff 0 0)");
        assert_eq!((l[0].origin, l[0].clip), (Area::Content, Area::Content));
        assert_eq!(l[0].composite, Composite::Exclude);
        assert_eq!((l[1].origin, l[1].clip), (Area::Border, Area::Border));
        let mut m = Layers::default();
        m.set("composite", "xor", 16., Color::BLACK).unwrap();
        m.set("image", "url(a)", 16., Color::BLACK).unwrap();
        assert_eq!(
            m.iter(Area::Border).next().unwrap().composite,
            Composite::Exclude
        );
    }
}
