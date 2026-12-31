//! What a bot, a group and a folder look like: the raccoon in colors of its
//! own, an icon or an image. Colors are `#rrggbb`.

use serde::{Deserialize, Serialize};

pub use crate::mascot::Face;

/// The colors offered for each part; any other can be picked too.
pub const FURS: [&str; 8] = [
    "#f1efe8", "#c3c7cf", "#e3c79a", "#f0a35a", "#f2a9b4", "#c3b0f0", "#9cc4f2", "#9edbbf",
];
pub const EYES: [&str; 8] = [
    "#ffb14f", "#6fb4ff", "#6ee7b7", "#ff8fa3", "#f4f4f4", "#ff6b57", "#b79bff", "#ffe066",
];
pub const BACKGROUNDS: [&str; 8] = [
    "#b07a1e", "#3f66b5", "#2c8560", "#b0485c", "#5b6472", "#7a52b0", "#1f7f8a", "#26262b",
];
pub const ICON_COLORS: [&str; 8] = [
    "#ffffff", "#1b1613", "#ffb14f", "#6fb4ff", "#6ee7b7", "#ff8fa3", "#ff6b57", "#b79bff",
];

/// A folder's icon has no background, so its colors are the ones that read as a
/// line.
pub const FOLDER_COLORS: [&str; 7] = [
    "#ffb14f", "#6fb4ff", "#6ee7b7", "#ff8fa3", "#ff6b57", "#b79bff", "#ffe066",
];

/// The icons a bot can have, files of `assets/icons`. A bot can write its own
/// record, so only one of these is ever read.
pub const ICONS: [&str; 40] = [
    "bot",
    "user",
    "computer-terminal01",
    "file-code",
    "git-branch",
    "git-pull-request",
    "github",
    "check-list",
    "wrench01",
    "settings01",
    "server-stack01",
    "cube",
    "shield-alert",
    "square-lock02",
    "flash",
    "gauge",
    "activity01",
    "chart-breakout-square",
    "calendar03",
    "alarm-clock",
    "inbox",
    "message-multiple01",
    "at",
    "notification01",
    "note01",
    "search01",
    "globe",
    "store01",
    "tag01",
    "paint-board",
    "image01",
    "video01",
    "music-note01",
    "ai-idea",
    "sparkles",
    "star",
    "favourite",
    "ghost",
    "sun03",
    "home01",
];

/// Those of a group or a folder.
pub const BADGE_ICONS: [&str; 16] = [
    "folder01",
    "star",
    "store01",
    "user",
    "file-code",
    "flash",
    "home01",
    "globe",
    "chart-breakout-square",
    "note01",
    "ai-idea",
    "wrench01",
    "calendar03",
    "favourite",
    "cube",
    "music-note01",
];

fn known(icon: &str) -> Option<&'static str> {
    let all = ICONS.iter().chain(&BADGE_ICONS);
    all.copied().find(|i| *i == icon)
}

/// `#rrggbb`, with or without the `#`, or `#rgb`: the color a person typed.
pub fn parse_color(text: &str) -> Option<[u8; 3]> {
    let hex = text.trim().trim_start_matches('#');
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let whole = match hex.len() {
        6 => hex.to_string(),
        3 => hex.chars().flat_map(|c| [c, c]).collect(),
        _ => return None,
    };
    let n = u32::from_str_radix(&whole, 16).ok()?;
    let [_, r, g, b] = n.to_be_bytes();
    Some([r, g, b])
}

pub fn color_text([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// How bright a color looks, 0 to 1.
pub fn brightness(color: [u8; 3]) -> f32 {
    let [r, g, b] = color.map(linear);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// How far apart two colors look (Oklab): black and white are 1 apart.
fn apart(a: [u8; 3], b: [u8; 3]) -> f32 {
    let lab = |c: [u8; 3]| {
        let [r, g, b] = c.map(linear);
        let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        [
            0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        ]
    };
    let (a, b) = (lab(a), lab(b));
    let sum: f32 = a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum();
    sum.sqrt()
}

/// Closer than this, a face is lost on its background.
const LOST: f32 = 0.17;
/// Arakun's own picks keep more apart than that.
const CLEAR: f32 = 0.24;

fn closer(a: &str, b: &str, than: f32) -> bool {
    match (parse_color(a), parse_color(b)) {
        (Some(a), Some(b)) => apart(a, b) < than,
        _ => false,
    }
}

/// Which of its three looks a bot shows. The others are kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Show {
    #[default]
    Raccoon,
    Icon,
    Image,
}

/// A bot's picture.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Kept")]
pub struct Picture {
    pub show: Show,
    pub face: Face,
    pub fur: String,
    pub eyes: String,
    pub background: String,
    pub icon: String,
    pub icon_color: String,
    /// An image kept by `picture::keep`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

impl Default for Picture {
    fn default() -> Self {
        Picture {
            show: Show::Raccoon,
            face: Face::Classic,
            fur: FURS[0].into(),
            eyes: EYES[0].into(),
            background: BACKGROUNDS[0].into(),
            icon: ICONS[0].into(),
            icon_color: ICON_COLORS[0].into(),
            image: None,
        }
    }
}

/// A picture as a file has it, one from before the Tech face too: it named a
/// mask, showed its image when it had one, and its backgrounds were so dark
/// that they all looked the same.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Kept {
    show: Option<Show>,
    face: Face,
    fur: Option<String>,
    mask: Option<String>,
    eyes: Option<String>,
    background: Option<String>,
    icon: Option<String>,
    icon_color: Option<String>,
    image: Option<String>,
}

/// The old backgrounds, and the livelier color each one turns into.
const LIVELIER: [(&str, &str); 6] = [
    ("#2a2216", "#b07a1e"),
    ("#161c2a", "#3f66b5"),
    ("#13211b", "#2c8560"),
    ("#2a1619", "#b0485c"),
    ("#1a1a1a", "#5b6472"),
    ("#22182a", "#7a52b0"),
];

impl From<Kept> for Picture {
    fn from(k: Kept) -> Picture {
        let usual = Picture::default();
        let mut background = k.background.unwrap_or(usual.background);
        if k.mask.is_some()
            && let Some((_, now)) = LIVELIER.iter().find(|(was, _)| *was == background)
        {
            background = (*now).into();
        }
        let shown = if k.image.is_some() {
            Show::Image
        } else {
            Show::Raccoon
        };
        Picture {
            show: k.show.unwrap_or(shown),
            face: k.face,
            fur: k.fur.unwrap_or(usual.fur),
            eyes: k.eyes.unwrap_or(usual.eyes),
            background,
            icon: k.icon.unwrap_or(usual.icon),
            icon_color: k.icon_color.unwrap_or(usual.icon_color),
            image: k.image,
        }
    }
}

/// FNV-1a: stable across builds and platforms, unlike the std hasher.
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

impl Picture {
    /// Every part picked from `seed`, the same each time for the same one,
    /// with nothing lost on the background.
    pub fn shuffled(seed: &str) -> Self {
        let pick = |n: u32| {
            let h = hash(&format!("{seed}#{n}"));
            let of = |all: &[&'static str], shift: u32| {
                all[((h >> shift) as usize) % all.len()].to_string()
            };
            Picture {
                show: Show::Raccoon,
                face: Face::ALL[((h >> 60) & 1) as usize],
                fur: of(&FURS, 8),
                eyes: of(&EYES, 16),
                background: of(&BACKGROUNDS, 24),
                icon: of(&ICONS, 32),
                icon_color: of(&ICON_COLORS, 40),
                image: None,
            }
        };
        let clear = |p: &Picture| {
            !closer(&p.fur, &p.background, CLEAR) && !closer(&p.icon_color, &p.background, CLEAR)
        };
        (0..64).map(pick).find(clear).unwrap_or_default()
    }

    /// The raccoon a bot named `name` starts with: on a background no bot of
    /// `others` has, while there is one.
    pub fn for_name(name: &str, others: &[Picture]) -> Self {
        let name = name.trim().to_lowercase();
        let taken = |p: &Picture| {
            let same = |o: &&Picture| o.background == p.background;
            let there = others.iter().filter(|o| o.show != Show::Image);
            let twins = there
                .clone()
                .filter(|o| (o.face, &o.fur, &o.background) == (p.face, &p.fur, &p.background));
            (there.filter(same).count(), twins.count())
        };
        let usual = Picture::default();
        let picked = (0..64)
            .map(|n| Picture::shuffled(&format!("{name}/{n}")))
            .min_by_key(taken)
            .unwrap_or_default();
        Picture {
            icon: usual.icon,
            icon_color: usual.icon_color,
            ..picked
        }
    }

    /// Whether what it shows can hardly be told from its background.
    pub fn is_lost(&self) -> bool {
        match self.show {
            Show::Raccoon => closer(&self.fur, &self.background, LOST),
            Show::Icon => closer(&self.icon_color, &self.background, LOST),
            Show::Image => false,
        }
    }

    pub fn icon(&self) -> &'static str {
        known(&self.icon).unwrap_or(ICONS[0])
    }
}

/// What a group or a folder shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BadgeShow {
    /// The faces of a group's bots, or a plain folder.
    #[default]
    Usual,
    Icon,
    Image,
}

/// The icon of a group or a folder, once the person gave it one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Badge {
    pub show: BadgeShow,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub icon: String,
    /// Behind a group's icon; a folder's icon itself. None: gray.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

impl Badge {
    pub fn is_usual(&self) -> bool {
        *self == Badge::default()
    }

    pub fn icon(&self) -> &'static str {
        known(&self.icon).unwrap_or(BADGE_ICONS[0])
    }

    /// The image it shows, when it shows one.
    pub fn image(&self) -> Option<&str> {
        let image = self.image.as_deref();
        image.filter(|_| self.show == BadgeShow::Image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_from_before_keeps_its_colors_on_a_livelier_background() {
        let old = r##"{"fur":"#9a9389","mask":"#4a2a2a","eyes":"#86a6f2","background":"#161c2a","wears":"cap"}"##;
        let p: Picture = serde_json::from_str(old).unwrap();
        assert_eq!((p.show, p.face), (Show::Raccoon, Face::Classic));
        assert_eq!((p.fur.as_str(), p.eyes.as_str()), ("#9a9389", "#86a6f2"));
        assert_eq!(p.background, "#3f66b5");
        // The same dark one picked now is what the person wants.
        let now = Picture {
            background: "#161c2a".into(),
            ..p
        };
        let back: Picture = serde_json::from_str(&serde_json::to_string(&now).unwrap()).unwrap();
        assert_eq!(back, now);
    }

    #[test]
    fn a_picture_from_before_with_an_image_shows_it() {
        let old = r##"{"mask":"#151515","background":"#2a2216","image":"ab.png"}"##;
        let p: Picture = serde_json::from_str(old).unwrap();
        assert_eq!((p.show, p.image.as_deref()), (Show::Image, Some("ab.png")));
        let kept = Picture {
            show: Show::Icon,
            ..p
        };
        let back: Picture = serde_json::from_str(&serde_json::to_string(&kept).unwrap()).unwrap();
        assert_eq!((back.show, back.image.is_some()), (Show::Icon, true));
    }

    #[test]
    fn new_bots_take_the_free_backgrounds_first() {
        assert_eq!(
            Picture::for_name("Pip", &[]),
            Picture::for_name(" pip ", &[])
        );
        let mut all: Vec<Picture> = Vec::new();
        for n in 0..BACKGROUNDS.len() {
            all.push(Picture::for_name(&format!("bot{n}"), &all));
        }
        let grounds: std::collections::HashSet<_> = all.iter().map(|p| &p.background).collect();
        assert_eq!(grounds.len(), BACKGROUNDS.len());
        assert!(all.iter().all(|p| p.icon == "bot" && !p.is_lost()));
    }

    #[test]
    fn a_shuffle_loses_nothing_on_the_background() {
        let faces: std::collections::HashSet<_> = (0..200)
            .map(|n| {
                let p = Picture::shuffled(&format!("bot{n}"));
                for show in [Show::Raccoon, Show::Icon] {
                    assert!(!Picture { show, ..p.clone() }.is_lost(), "{p:?}");
                }
                p.face
            })
            .collect();
        assert_eq!(faces.len(), 2);
    }

    #[test]
    fn a_face_like_its_background_is_lost() {
        let on = |fur: &str, background: &str| Picture {
            fur: fur.into(),
            background: background.into(),
            ..Picture::default()
        };
        assert!(on("#8fb3e6", "#6f9bd3").is_lost());
        assert!(!on("#8fb3e6", "#26262b").is_lost());
        assert!(!on("#9cc4f2", "#8a3f7a").is_lost());
    }

    #[test]
    fn a_color_is_read_as_people_write_it() {
        assert_eq!(parse_color(" #8A3f7a "), Some([0x8a, 0x3f, 0x7a]));
        assert_eq!(parse_color("8a3f7a"), Some([0x8a, 0x3f, 0x7a]));
        assert_eq!(parse_color("#fa0"), Some([0xff, 0xaa, 0]));
        for bad in ["", "#", "#12345", "#gggggg", "red", "#12é4"] {
            assert_eq!(parse_color(bad), None, "{bad}");
        }
        assert_eq!(color_text([0x8a, 0x3f, 0x07]), "#8a3f07");
        for c in [FURS, EYES, BACKGROUNDS, ICON_COLORS].concat() {
            assert_eq!(parse_color(c).map(color_text).as_deref(), Some(c));
        }
    }

    #[test]
    fn only_arakuns_icons_are_drawn() {
        let p = Picture {
            icon: "../../secret".into(),
            ..Picture::default()
        };
        assert_eq!(p.icon(), "bot");
        for i in ICONS.iter().chain(&BADGE_ICONS) {
            let file = format!("{}/../assets/icons/{i}.svg", env!("CARGO_MANIFEST_DIR"));
            assert!(std::path::Path::new(&file).is_file(), "{i}");
        }
    }
}
