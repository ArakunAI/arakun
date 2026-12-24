//! Fonts for layout: the faces a document declares (Google Fonts `<link>`s and
//! `@font-face` rules) matched to local files, CSS font matching over them, system
//! fallback through fontconfig (the fonts folders on Windows), and text measured the way
//! Blink measures it (HarfBuzz advances in 16.16, summed per glyph in float; ascent/descent
//! rounded per face).

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use harfrust::{Buffer, ShapeOptions, ShaperFont};
use skrifa::{HintOptions, RasterTarget, ScalerFont};

use super::unit::Lu;
use crate::style::{FontFeature, FontFeatures};

#[cfg(windows)]
mod windows;

type Bytes = Arc<Vec<u8>>;

/// A font file found on disk.
struct File {
    bytes: Bytes,
    /// face index within a collection (.ttc)
    index: u32,
    family: String,
    italic: bool,
    /// the weight a static face has, or the wght axis range of a variable one
    weight: (f32, f32),
}

/// A face as the document declares it: a family, the weights and style CSS matching
/// sees, and the file that provides it.
#[derive(Clone)]
struct Declared {
    family: String,
    weight: (f32, f32),
    italic: bool,
    file: usize,
    /// unicode-range (empty: everything)
    ranges: Ranges,
    /// font-stretch (a range for variable faces), percent
    stretch: (f32, f32),
    /// text sets the optical size axis, if the file has one
    optical: bool,
}

type PlanKey = (
    FaceKey,
    harfrust::Direction,
    Option<harfrust::Script>,
    Option<harfrust::Language>,
    Vec<FontFeature>,
);

/// A face picked for a style: file, used axis values and synthesis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceKey {
    pub file: usize,
    pub weight: f32,
    pub stretch: f32,
    pub size: f32,
    pub synthetic_italic: bool,
    /// the optical size axis follows the font size (font-optical-sizing: auto)
    pub optical: bool,
}

impl Eq for FaceKey {}
impl std::hash::Hash for FaceKey {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        self.file.hash(h);
        self.weight.to_bits().hash(h);
        self.stretch.to_bits().hash(h);
        self.size.to_bits().hash(h);
    }
}

/// A shaped glyph: its character's index, advance in 16.16 (TextRunLayoutUnit, with
/// letter-spacing on a cluster's last glyph), face.
/// A shaped glyph: its character index, advance (16.16, letter-spacing included), face,
/// glyph id and HarfBuzz offsets (16.16).
#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    pub ch: usize,
    pub adv: i64,
    pub face: FaceKey,
    pub id: u32,
    pub dx: i32,
    pub dy: i32,
    /// it stands in a vertical line: `adv` is its height, and `dx` and `dy` place it from
    /// the middle of the line
    pub upright: bool,
}

impl Glyph {
    /// Where it goes (x, y down) with the pen at `pen`, from the start of its text's
    /// baseline.
    pub fn place(&self, pen: i64) -> (f32, f32) {
        if self.upright {
            let y = (pen as f64 / 65536.) as f32;
            return (self.dx as f32 / 65536., y + -self.dy as f32 / 65536.);
        }
        let x = ((pen + self.dx as i64) as f64 / 65536.) as f32;
        (x, -self.dy as f32 / 65536.)
    }
}

/// What a shaped text depends on: text, primary face, letter-spacing, families,
/// weight and italic.
type ShapeKey = (
    String,
    FaceKey,
    u32,
    Vec<String>,
    u32,
    bool,
    Lines,
    Arc<FontFeatures>,
);

/// What text needs from a computed style.
#[derive(Clone, Debug, PartialEq)]
pub struct FontSpec {
    pub families: Vec<String>,
    pub weight: f32,
    pub italic: bool,
    /// a face without an italic is slanted
    pub slants: bool,
    pub stretch: f32,
    pub size: f32,
    pub letter_spacing: f32,
    pub lines: Lines,
    pub features: Arc<FontFeatures>,
}

/// How letters stand in the lines text is set in (FontOrientation).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Lines {
    /// along the line, also when the whole line is turned
    #[default]
    Flat,
    /// in a vertical line, upright for the scripts written that way
    Mixed,
    /// in a vertical line, all upright
    Upright,
}

/// Whether a character stands upright in vertical text (Character::
/// IsUprightInMixedVertical).
fn stands(c: char) -> bool {
    use icu_properties::{CodePointMapData, props::VerticalOrientation};
    CodePointMapData::<VerticalOrientation>::new().get(c) != VerticalOrientation::Rotated
}

impl FontSpec {
    /// The OpenType features text is shaped with, in the order Blink appends them
    /// (FontFeatures::Initialize): a later one wins over an earlier one with its tag.
    fn features(&self) -> Vec<FontFeature> {
        let f = &self.features;
        let mut out = Vec::new();
        if f.no_kerning {
            out.push((*b"kern", 0));
        }
        out.extend(&f.ligatures);
        if self.letter_spacing != 0. {
            out.extend([(*b"liga", 0), (*b"clig", 0), (*b"calt", 0)]);
        }
        for list in [&f.east_asian, &f.numeric, &f.settings] {
            out.extend(list);
        }
        out
    }
}

/// Rounded ascent and descent of a primary font, its unrounded line gap.
#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub ascent: Lu,
    pub descent: Lu,
    /// FixedLineSpacing: lroundf(ascent) + lroundf(descent) + lroundf(gap)
    pub line_spacing: Lu,
    /// the line of a <select>, without the gap
    pub no_gap: Lu,
    pub x_height: f32,
}

impl Metrics {
    /// Vertical lines have their baseline in the middle of the font (kCentralBaseline).
    pub fn in_lines(self, lines: Lines) -> Metrics {
        if lines == Lines::Flat {
            return self;
        }
        let h = self.ascent + self.descent;
        let descent = Lu::from_int((h / 2).floor());
        Metrics {
            ascent: h - descent,
            descent,
            ..self
        }
    }
}

/// A unicode-range descriptor: `U+0-7F, U+4??` as inclusive code point ranges.
pub fn unicode_ranges(v: &str) -> Vec<(u32, u32)> {
    let mut ranges = Vec::new();
    for r in v.split(',') {
        let r = r
            .trim()
            .trim_start_matches(['U', 'u'])
            .trim_start_matches('+');
        let (a, b) = match r.split_once('-') {
            Some((a, b)) => (a.to_string(), b.to_string()),
            // wildcards: U+4?? is U+400-4FF
            None if r.contains('?') => (r.replace('?', "0"), r.replace('?', "F")),
            None => (r.to_string(), r.to_string()),
        };
        if let (Ok(a), Ok(b)) = (u32::from_str_radix(&a, 16), u32::from_str_radix(&b, 16)) {
            ranges.push((a, b));
        }
    }
    ranges
}

/// What text decorations take from a font (see `FontDb::deco_metrics`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecoMetrics {
    /// underline position (px below the baseline) and thickness
    pub underline: Option<(f32, f32)>,
    /// the em box's ascent and descent
    pub em_height: Option<(Lu, Lu)>,
}

/// A color bitmap glyph: its PNG, the strike's ppem, the outer bearings (font units),
/// the inner bearings (strike pixels) and whether the image hangs from its bottom left.
pub struct ColorBitmap {
    pub png: Vec<u8>,
    pub ppem: f32,
    pub bearing: (f32, f32),
    pub inner: (f32, f32),
    pub bottom_left: bool,
    pub upem: f32,
}

/// The characters a face is for: its unicode-range, sorted and without overlaps (empty:
/// every character the file has).
type Ranges = Arc<[(u32, u32)]>;

fn sorted_ranges(ranges: &[(u32, u32)]) -> Ranges {
    let mut sorted = ranges.to_vec();
    sorted.sort_unstable();
    let mut out: Vec<(u32, u32)> = Vec::with_capacity(sorted.len());
    for (a, b) in sorted {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out.into()
}

/// The script guessed for a buffer, unless all of it is common to every script.
fn own_script(buf: &Buffer) -> Option<harfrust::Script> {
    buf.script()
        .filter(|&s| s != harfrust::Script::COMMON && s != harfrust::Script::UNKNOWN)
}

/// The script a run without one of its own, at `at`, takes from the text around it: the
/// last one before it, else the first one after (ScriptRunIterator).
fn script_around(chars: &[char], at: usize) -> Option<harfrust::Script> {
    let of = |&c: &char| {
        let mut buf = Buffer::new();
        buf.push_str(c.encode_utf8(&mut [0; 4]));
        buf.guess_segment_properties();
        own_script(&buf)
    };
    let before = chars[..at].iter().rev().find_map(of);
    before.or_else(|| chars[at..].iter().find_map(of))
}

fn covers(ranges: &Ranges, ch: char) -> bool {
    let ch = ch as u32;
    let i = ranges.partition_point(|r| r.1 < ch);
    ranges.is_empty() || ranges.get(i).is_some_and(|r| r.0 <= ch)
}

/// A family's matched face: its subsets (file and characters, the last one declared
/// first), the used weight, synthetic italic, optical sizing.
type FamilyMatch = (Vec<(usize, Ranges)>, f32, bool, bool);

enum Pending {
    Bytes(Vec<u8>),
    Url(String, crate::Fetcher),
}

pub struct FontDb {
    files: Vec<File>,
    declared: Vec<Declared>,
    instances: HashMap<FaceKey, (skrifa::Font, harfrust::Font, Arc<Vec<i32>>)>,
    /// `outline_bytes` of each file, with the bytes they come from
    outline_files: HashMap<usize, (Bytes, Option<Bytes>)>,
    /// fontconfig's sorted fallback list per locale: (path, index, charset ranges)
    #[cfg_attr(windows, allow(dead_code))]
    sorted: HashMap<String, Vec<(String, u32, Vec<(u32, u32)>)>>,
    fallback: HashMap<(char, String), Option<usize>>,
    system: HashMap<(String, i32, bool), Option<usize>>,
    /// the content language (LocaleOrDefault)
    locale: String,
    loaded: HashMap<(String, u32), usize>,
    /// web fonts not loaded yet, by file index: fetched bytes, or a URL to fetch first
    pending: HashMap<usize, Pending>,
    shaped: HashMap<ShapeKey, Arc<Vec<Glyph>>>,
    /// shape plans by face, segment properties and features
    plans: HashMap<PlanKey, harfrust::ShapePlan>,
    /// matching ignores the document's web fonts (an SVG image's own document)
    system_only: bool,
    /// files found through fontconfig (system fonts), not web fonts
    system_files: std::collections::HashSet<usize>,
}

fn name_of(font: &skrifa::Font) -> Option<String> {
    use skrifa::raw::types::NameId;
    let names = font.names();
    let n = names
        .get(NameId::TYPOGRAPHIC_FAMILY_NAME)
        .or_else(|| names.get(NameId::FAMILY_NAME))?;
    Some(n.english_or_first()?.name().chars().collect())
}

/// `font` with its GSUB table marked as version 1.0, which has no feature variations; None
/// when it has none. Chromium 156 has skrifa 0.46, whose autohinter doesn't look for glyphs
/// there and leaves unhinted the ones only they reach (a bold's alternates). Newer versions
/// hint them: drop this when Chromium updates.
fn without_feature_variations(font: &[u8], index: u32) -> Option<Vec<u8>> {
    use skrifa::raw::TableProvider;
    let fref = skrifa::FontRef::from_index(font, index).ok()?;
    fref.gsub().ok()?.feature_variations()?.ok()?;
    let gsub = skrifa::Tag::new(b"GSUB");
    let records = fref.table_directory().table_records();
    let at = records.iter().find(|r| r.tag() == gsub)?.offset() as usize;
    let mut out = font.to_vec();
    // the minor version, after the major one
    out.get_mut(at + 2..at + 4)?.fill(0);
    Some(out)
}

fn load_file(bytes: Bytes, index: u32) -> Option<File> {
    let blob: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes.clone();
    let font = skrifa::Font::new(blob, index)?;
    let family = name_of(&font)?.to_lowercase();
    let attrs = font.default_attributes();
    let italic = attrs.style != Default::default();
    let w = attrs.weight.value();
    let weight = match font.axes().get_by_tag(skrifa::Tag::new(b"wght")) {
        Some(a) => (a.min_value(), a.max_value()),
        None => (w, w),
    };
    Some(File {
        bytes,
        index,
        family,
        italic,
        weight,
    })
}

impl FontDb {
    pub fn new(dir: &Path) -> FontDb {
        let mut files = Vec::new();
        let mut paths: Vec<_> = std::fs::read_dir(dir)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        paths.sort();
        for p in paths {
            if let Ok(b) = std::fs::read(&p)
                && let Some(f) = load_file(Arc::new(b), 0)
            {
                files.push(f);
            }
        }
        FontDb {
            files,
            declared: Vec::new(),
            pending: HashMap::new(),
            instances: HashMap::new(),
            outline_files: HashMap::new(),
            sorted: HashMap::new(),
            fallback: HashMap::new(),
            system: HashMap::new(),
            locale: "en-US".into(),
            loaded: HashMap::new(),
            shaped: HashMap::new(),
            plans: HashMap::new(),
            system_only: false,
            system_files: Default::default(),
        }
    }

    fn local(&self, family: &str, italic: bool, weight: f32) -> Option<usize> {
        // the local file of the family closest in style and weight
        let mut best: Option<(f32, usize)> = None;
        for (i, f) in self.files.iter().enumerate() {
            if f.family != family {
                continue;
            }
            let d = (f.italic != italic) as i32 as f32 * 10000.
                + if weight < f.weight.0 {
                    f.weight.0 - weight
                } else if weight > f.weight.1 {
                    weight - f.weight.1
                } else {
                    0.
                };
            if best.is_none_or(|b| d < b.0) {
                best = Some((d, i));
            }
        }
        best.map(|b| b.1)
    }

    /// Declares the faces a Google Fonts css2 URL serves.
    pub fn declare_google(&mut self, url: &str) {
        let url = url.replace("&amp;", "&");
        let Some(q) = url.split_once('?').map(|p| p.1) else {
            return;
        };
        for part in q.split('&') {
            let Some(spec) = part.strip_prefix("family=") else {
                continue;
            };
            let spec = spec.replace('+', " ");
            let (name, axes) = match spec.split_once(':') {
                Some((n, a)) => (n.to_string(), Some(a.to_string())),
                None => (spec.clone(), None),
            };
            let family = name.to_lowercase();
            // (italic, weight range) per declared face
            let mut faces: Vec<(bool, (f32, f32))> = Vec::new();
            match axes.as_deref().and_then(|a| a.split_once('@')) {
                None => faces.push((false, (400., 400.))),
                Some((tags, values)) => {
                    let tags: Vec<&str> = tags.split(',').collect();
                    for tuple in values.split(';') {
                        let vals: Vec<&str> = tuple.split(',').collect();
                        let mut italic = false;
                        let mut weight = (400., 400.);
                        for (t, v) in tags.iter().zip(&vals) {
                            let range = match v.split_once("..") {
                                Some((a, b)) => {
                                    (a.parse().unwrap_or(400.), b.parse().unwrap_or(400.))
                                }
                                None => {
                                    let x = v.parse().unwrap_or(400.);
                                    (x, x)
                                }
                            };
                            match *t {
                                "wght" => weight = range,
                                "ital" => italic = range.0 == 1.,
                                _ => {}
                            }
                        }
                        faces.push((italic, weight));
                    }
                }
            }
            for (italic, weight) in faces {
                if let Some(file) = self.local(&family, italic, weight.0) {
                    self.declared.push(Declared {
                        family: family.clone(),
                        weight,
                        italic,
                        file,
                        ranges: Ranges::default(),
                        stretch: (100., 100.),
                        optical: true,
                    });
                }
            }
        }
    }

    /// Declares the faces of a Google Fonts stylesheet as Chrome receives it: one face
    /// per weight/style and unicode-range subset. A bundled family uses its bundled file;
    /// the files of any other come through `fetch` when text first uses them.
    pub fn declare_google_css(&mut self, css: &str, href: &str, fetch: Option<&crate::Fetcher>) {
        // the bundled Inter has an optical size axis; Google's only if the link asks for it
        let query = href.replace("&amp;", "&").replace('+', " ").to_lowercase();
        let optical: Vec<&str> = query
            .split(['?', '&'])
            .filter_map(|p| p.strip_prefix("family=")?.split_once(':'))
            .filter(|(_, axes)| axes.split(['@', ',']).any(|a| a == "opsz"))
            .map(|(family, _)| family)
            .collect();
        for block in css.split("@font-face").skip(1) {
            let body = block.split('}').next().unwrap_or("");
            let body = body.split_once('{').map(|b| b.1).unwrap_or(body);
            let get = |k: &str| -> Option<String> {
                body.split(';').find_map(|d| {
                    let (a, b) = d.split_once(':')?;
                    (a.trim() == k).then(|| b.trim().to_string())
                })
            };
            let Some(family) = get("font-family") else {
                continue;
            };
            let family = family
                .trim_matches(|c| c == '\'' || c == '"')
                .to_lowercase();
            let italic = get("font-style").is_some_and(|v| v == "italic");
            let weight = get("font-weight")
                .map(|w| {
                    let v: Vec<f32> = w
                        .split_whitespace()
                        .filter_map(|x| x.parse().ok())
                        .collect();
                    match v.as_slice() {
                        [a, b] => (*a, *b),
                        [a] => (*a, *a),
                        _ => (400., 400.),
                    }
                })
                .unwrap_or((400., 400.));
            let ranges = sorted_ranges(&unicode_ranges(&get("unicode-range").unwrap_or_default()));
            if let Some(file) = self.local(&family, italic, weight.0) {
                self.declared.push(Declared {
                    optical: optical.contains(&family.as_str()),
                    family,
                    weight,
                    italic,
                    file,
                    ranges,
                    stretch: (100., 100.),
                });
            } else if let Some(fetch) = fetch
                && let Some(url) = get("src").and_then(|s| crate::render2::font_src(&s))
            {
                let n = self.declared.len();
                self.declare_face_url(&family, &url, fetch.clone(), Some(weight), italic);
                for d in &mut self.declared[n..] {
                    d.ranges = ranges.clone();
                }
            }
        }
    }

    /// Declares an `@font-face` (weight normal, style normal unless given).
    pub fn declare_face(
        &mut self,
        family: &str,
        src: &str,
        weight: Option<(f32, f32)>,
        italic: bool,
    ) {
        let family = family.to_lowercase();
        let weight = weight.unwrap_or((400., 400.));
        let file = self
            .local(&family, italic, weight.0)
            .or_else(|| self.file_url(src))
            .or_else(|| {
                // by the file name of the url
                let base = src
                    .rsplit('/')
                    .next()?
                    .split(['"', '\'', ')'])
                    .next()?
                    .to_lowercase();
                let stem = base.split('.').next()?.to_string();
                self.files
                    .iter()
                    .position(|f| f.family.replace(' ', "") == stem)
            });
        if let Some(file) = file {
            self.declared.push(Declared {
                family,
                weight,
                italic,
                file,
                ranges: Ranges::default(),
                stretch: (100., 100.),
                optical: true,
            });
        }
    }

    /// An `@font-face` whose source was fetched (`bytes`: TrueType/OpenType, WOFF or
    /// WOFF2). Returns whether the face could be loaded.
    pub fn declare_face_bytes(
        &mut self,
        family: &str,
        key: &str,
        bytes: Vec<u8>,
        weight: Option<(f32, f32)>,
        italic: bool,
    ) -> bool {
        let file = match self.loaded.get(&(key.to_string(), 0)) {
            Some(&i) => i,
            None => {
                if !(bytes.starts_with(b"wOF2")
                    || bytes.starts_with(b"wOFF")
                    || bytes.starts_with(&[0, 1, 0, 0])
                    || bytes.starts_with(b"OTTO")
                    || bytes.starts_with(b"true"))
                {
                    return false;
                }
                // decoded when matching first picks it: pages declare many faces they never use
                self.files.push(File {
                    bytes: Arc::new(Vec::new()),
                    index: 0,
                    family: String::new(),
                    italic,
                    weight: weight.unwrap_or((400., 400.)),
                });
                let i = self.files.len() - 1;
                self.pending.insert(i, Pending::Bytes(bytes));
                self.loaded.insert((key.to_string(), 0), i);
                i
            }
        };
        let weight = weight.unwrap_or((400., 400.));
        self.declared.push(Declared {
            family: family.to_lowercase(),
            weight,
            italic,
            file,
            ranges: Ranges::default(),
            stretch: (100., 100.),
            optical: true,
        });
        true
    }

    /// An `@font-face` whose source is fetched (and decoded) when matching first picks it,
    /// as Chrome loads only the faces text uses.
    pub fn declare_face_url(
        &mut self,
        family: &str,
        url: &str,
        fetch: crate::Fetcher,
        weight: Option<(f32, f32)>,
        italic: bool,
    ) {
        let file = match self.loaded.get(&(url.to_string(), 0)) {
            Some(&i) => i,
            None => {
                self.files.push(File {
                    bytes: Arc::new(Vec::new()),
                    index: 0,
                    family: String::new(),
                    italic,
                    weight: weight.unwrap_or((400., 400.)),
                });
                let i = self.files.len() - 1;
                self.pending.insert(i, Pending::Url(url.to_string(), fetch));
                self.loaded.insert((url.to_string(), 0), i);
                i
            }
        };
        self.declared.push(Declared {
            family: family.to_lowercase(),
            weight: weight.unwrap_or((400., 400.)),
            italic,
            file,
            ranges: Ranges::default(),
            stretch: (100., 100.),
            optical: true,
        });
    }

    /// Fetches and decodes a web font the first time it is used. False if it is not a font.
    fn ensure_loaded(&mut self, file: usize) -> bool {
        let bytes = match self.pending.remove(&file) {
            None => {
                return !self.files[file].family.is_empty() || !self.files[file].bytes.is_empty();
            }
            Some(Pending::Bytes(b)) => b,
            Some(Pending::Url(u, fetch)) => fetch(&u).unwrap_or_default(),
        };
        let raw = if bytes.starts_with(b"wOF2") {
            wuff::decompress_woff2(&bytes).ok()
        } else if bytes.starts_with(b"wOFF") {
            wuff::decompress_woff1(&bytes).ok()
        } else {
            Some(bytes)
        };
        match raw.and_then(|r| load_file(Arc::new(r), 0)) {
            Some(f) => {
                self.files[file] = f;
                true
            }
            None => {
                // not a font, or not there (offline): the bundled face of that family
                for i in (0..self.declared.len()).rev() {
                    let d = &self.declared[i];
                    if d.file != file {
                        continue;
                    }
                    match self.local(&d.family, d.italic, d.weight.0) {
                        Some(f) => self.declared[i].file = f,
                        None => {
                            self.declared.remove(i);
                        }
                    }
                }
                false
            }
        }
    }

    /// A `src: url(file:///...)` font, loaded from disk.
    fn file_url(&mut self, src: &str) -> Option<usize> {
        let start = src.find("file://")?;
        let url = src[start..].split(['"', '\'', ')']).next()?;
        let path = crate::embed::file_path(url)?;
        self.load_path(path.to_str()?, 0)
    }

    /// Whether the page's language is `lang`.
    pub fn is_locale(&self, lang: &str) -> bool {
        self.locale.split('-').next() == Some(lang)
    }

    /// The document language for system fallback; no `lang` means the browser's.
    pub fn set_locale(&mut self, lang: &str) {
        self.locale = if lang.is_empty() {
            "en-US".into()
        } else {
            lang.to_string()
        };
    }

    fn system_family(&mut self, name: &str, weight: f32, italic: bool) -> Option<usize> {
        // CSS weight to fontconfig's scale (SkFontMgr_fontconfig skia_weight_to_fc)
        const MAP: [(f32, f32); 12] = [
            (100., 0.),
            (200., 40.),
            (300., 50.),
            (350., 55.),
            (380., 75.),
            (400., 80.),
            (500., 100.),
            (600., 180.),
            (700., 200.),
            (800., 205.),
            (900., 210.),
            (1000., 215.),
        ];
        let fcw = match MAP.iter().position(|&(c, _)| weight <= c) {
            Some(0) => 0.,
            Some(i) => {
                let ((c0, f0), (c1, f1)) = (MAP[i - 1], MAP[i]);
                f0 + (weight - c0) * (f1 - f0) / (c1 - c0)
            }
            None => 215.,
        } as i32;
        let key = (name.to_string(), fcw, italic);
        if let Some(v) = self.system.get(&key) {
            return *v;
        }
        #[cfg(windows)]
        let v = windows::family(name, weight, italic)
            .and_then(|(path, index)| self.load_system(&path, index));
        #[cfg(not(windows))]
        let v = self.fontconfig_family(name, fcw, italic);
        self.system.insert(key, v);
        v
    }

    /// `system_family` through fontconfig.
    #[cfg(not(windows))]
    fn fontconfig_family(&mut self, name: &str, fcw: i32, italic: bool) -> Option<usize> {
        // Chrome's default font settings on Linux, resolved through fontconfig
        let family = match name {
            "sans-serif" => "Arial",
            // the system font: fontconfig's default (FontCache::SystemFontFamily)
            "system-ui" => "sans",
            "serif" => "Times New Roman",
            "monospace" => "Monospace",
            "cursive" => "Comic Sans MS",
            "fantasy" => "Impact",
            _ => "",
        };
        let slant = if italic { 100 } else { 0 };
        if !family.is_empty() {
            self.fc_match(&format!("{family}:weight={fcw}:slant={slant}"))
        } else {
            // a named family: fontconfig's match only when it is that family or a metric-
            // compatible one (SkFontConfigInterfaceDirect::isAcceptableMatch); else Blink
            // retries under its alternate name (FontCache's AlternateFamilyName)
            let named = |db: &mut FontDb, fam: &str| {
                let pat = format!("{}:weight={fcw}:slant={slant}", fam.replace('-', "\\-"));
                let out = String::from_utf8(fc_match_cached(&[
                    "-f",
                    "%{family}|%{file}|%{index}",
                    &pat,
                ])?)
                .ok()?;
                let mut it = out.trim().rsplitn(3, '|');
                let (index, path, fams) = (it.next()?, it.next()?, it.next()?);
                let ok = fams
                    .split(',')
                    .any(|f| f.eq_ignore_ascii_case(fam) || metric_compatible(fam, f));
                if ok {
                    db.load_system(path, index.parse().unwrap_or(0))
                } else {
                    None
                }
            };
            let alternate = match name {
                "courier" => Some("courier new"),
                "courier new" => Some("courier"),
                "times" => Some("times new roman"),
                "times new roman" => Some("times"),
                "arial" => Some("helvetica"),
                "helvetica" => Some("arial"),
                _ => None,
            };
            named(self, name).or_else(|| named(self, alternate?))
        }
    }

    /// Whether the page brings `family` itself: `@font-face` or Google Fonts.
    pub(crate) fn declares(&self, family: &str) -> bool {
        let family = family.to_lowercase();
        self.declared.iter().any(|d| d.family == family)
    }

    /// Whether matching skips the document's web fonts (text of an SVG image).
    pub fn set_system_only(&mut self, on: bool) {
        self.system_only = on;
    }

    #[cfg(not(windows))]
    fn fc_match(&mut self, pattern: &str) -> Option<usize> {
        let line =
            String::from_utf8(fc_match_cached(&["-f", "%{file}|%{index}", pattern])?).ok()?;
        let (path, index) = line.trim().rsplit_once('|')?;
        self.load_system(path, index.parse().unwrap_or(0))
    }

    fn load_path(&mut self, path: &str, index: u32) -> Option<usize> {
        // one file per path, so faces compare equal wherever they were found
        if let Some(&i) = self.loaded.get(&(path.to_string(), index)) {
            return Some(i);
        }
        let bytes = Arc::new(std::fs::read(path).ok()?);
        let f = load_file(bytes, index)?;
        self.files.push(f);
        self.loaded
            .insert((path.to_string(), index), self.files.len() - 1);
        Some(self.files.len() - 1)
    }

    /// `load_path` for a font fontconfig found (a system font).
    fn load_system(&mut self, path: &str, index: u32) -> Option<usize> {
        let i = self.load_path(path, index)?;
        self.system_files.insert(i);
        Some(i)
    }

    /// CSS font matching within one family (CSS Fonts 4 §5.2, weight then style).
    /// The number of faces declared so far.
    pub fn declared_len(&self) -> usize {
        self.declared.len()
    }

    /// Gives the faces declared since `from` an `@font-face` unicode-range.
    pub fn set_ranges_from(&mut self, from: usize, ranges: &[(u32, u32)]) {
        let ranges = sorted_ranges(ranges);
        for d in self.declared.iter_mut().skip(from) {
            d.ranges = ranges.clone();
        }
    }

    /// Gives the faces declared since `from` an `@font-face` font-stretch descriptor.
    pub fn set_stretch_from(&mut self, from: usize, stretch: (f32, f32)) {
        for d in self.declared.iter_mut().skip(from) {
            d.stretch = stretch;
        }
    }

    fn match_family(
        &mut self,
        family: &str,
        weight: f32,
        italic: bool,
        stretch: f32,
    ) -> Option<FamilyMatch> {
        let fam = family.to_lowercase();
        let mut faces: Vec<&Declared> = if self.system_only {
            Vec::new()
        } else {
            self.declared.iter().filter(|d| d.family == fam).collect()
        };
        // font-stretch narrows the faces first (CSS Fonts 4 §5.2): the closest width,
        // narrower ones first at or below normal and wider ones first above it
        let sdist = |d: &Declared| -> (i32, f32) {
            let (lo, hi) = d.stretch;
            if stretch >= lo && stretch <= hi {
                (0, 0.)
            } else if stretch <= 100. {
                if hi < stretch {
                    (1, stretch - hi)
                } else {
                    (2, lo - stretch)
                }
            } else if lo > stretch {
                (1, lo - stretch)
            } else {
                (2, stretch - hi)
            }
        };
        if let Some(best) = faces
            .iter()
            .map(|d| sdist(d))
            .min_by(|a, b| a.partial_cmp(b).unwrap())
        {
            faces.retain(|d| sdist(d) == best);
        }
        if faces.is_empty() {
            let file = self.system_family(&fam, weight, italic)?;
            let f = &self.files[file];
            let w = weight.clamp(f.weight.0, f.weight.1);
            let subsets = vec![(file, Ranges::default())];
            return Some((subsets, w, italic && !f.italic, true));
        }
        if faces.iter().any(|d| d.italic == italic) {
            faces.retain(|d| d.italic == italic);
        }
        let dist = |d: &Declared| -> (i32, f32) {
            let (lo, hi) = d.weight;
            if weight >= lo && weight <= hi {
                return (0, 0.);
            }
            // the search order around the desired weight
            if (400.0..=500.0).contains(&weight) {
                if lo > weight && lo <= 500. {
                    (1, lo - weight)
                } else if hi < weight {
                    (2, weight - hi)
                } else {
                    (3, lo - weight)
                }
            } else if weight < 400. {
                if hi < weight {
                    (1, weight - hi)
                } else {
                    (2, lo - weight)
                }
            } else if lo > weight {
                (1, lo - weight)
            } else {
                (2, weight - hi)
            }
        };
        let best = faces
            .iter()
            .min_by(|a, b| dist(a).partial_cmp(&dist(b)).unwrap())?;
        let used = weight.clamp(best.weight.0, best.weight.1);
        let synthetic_italic = italic && !best.italic;
        // the segmented face: every subset declared with that weight and style
        let subsets = faces
            .iter()
            .rev()
            .filter(|d| d.weight == best.weight && d.italic == best.italic)
            .map(|d| (d.file, d.ranges.clone()))
            .collect();
        Some((subsets, used, synthetic_italic, best.optical))
    }

    /// The faces `family` has for `chars`, each with the characters it is for. A web
    /// font's file is fetched here, the first time text needs it, as in Chrome.
    fn faces_for(
        &mut self,
        spec: &FontSpec,
        family: &str,
        chars: &[char],
    ) -> Vec<(FaceKey, Ranges)> {
        let needed = |r: &Ranges| chars.iter().any(|&c| covers(r, c));
        let (subsets, weight, synthetic_italic, optical) = loop {
            let found = self.match_family(family, spec.weight, spec.italic, spec.stretch);
            let Some(mut found) = found else {
                return Vec::new();
            };
            found.0.retain(|(_, r)| needed(r));
            found.2 &= spec.slants;
            // a file that fails to load takes its faces with it: match again
            if found.0.iter().all(|&(file, _)| self.ensure_loaded(file)) {
                break found;
            }
        };
        // FontDescription::EffectiveFontSize: the font cache's 1/100 precision, floored
        let size = (spec.size * 100.).floor() / 100.;
        subsets
            .into_iter()
            .map(|(file, ranges)| {
                let key = FaceKey {
                    file,
                    weight,
                    stretch: spec.stretch,
                    size,
                    synthetic_italic,
                    optical,
                };
                (key, ranges)
            })
            .collect()
    }

    /// The primary font: the first family of the list that resolves.
    pub fn primary(&mut self, spec: &FontSpec) -> Option<FaceKey> {
        // the first available font covers U+0020 (a unicode-range that leaves the space
        // out skips the face)
        let serif = "serif".to_string();
        spec.families
            .iter()
            .chain([&serif])
            .find_map(|f| self.faces_for(spec, f, &[' ']).first().map(|k| k.0))
    }

    /// The bytes a face's outlines are read from when they aren't the file's own.
    fn outline_bytes(&mut self, file: usize) -> Option<Bytes> {
        let bytes = &self.files[file].bytes;
        if let Some((of, changed)) = self.outline_files.get(&file)
            && Arc::ptr_eq(of, bytes)
        {
            return changed.clone();
        }
        let changed = without_feature_variations(bytes, self.files[file].index).map(Arc::new);
        let entry = (bytes.clone(), changed.clone());
        self.outline_files.insert(file, entry);
        changed
    }

    fn instance(&mut self, key: FaceKey) -> &(skrifa::Font, harfrust::Font, Arc<Vec<i32>>) {
        if !self.instances.contains_key(&key) {
            let bytes = self.files[key.file].bytes.clone();
            let index = self.files[key.file].index;
            let blob: Arc<dyn AsRef<[u8]> + Send + Sync> = bytes.clone();
            let outlines: Arc<dyn AsRef<[u8]> + Send + Sync> = match self.outline_bytes(key.file) {
                Some(changed) => changed,
                None => blob.clone(),
            };
            let base = skrifa::Font::new(outlines, index).expect("a font");
            let hbase = harfrust::Font::new(blob, index).expect("a font");
            let has = |tag: &[u8; 4]| base.axes().iter().any(|a| a.tag() == skrifa::Tag::new(tag));
            let mut vars: Vec<(&str, f32)> = Vec::new();
            if has(b"wght") {
                vars.push(("wght", key.weight));
            }
            if has(b"wdth") && key.stretch != 100. {
                vars.push(("wdth", key.stretch));
            }
            if key.optical && has(b"opsz") {
                vars.push(("opsz", key.size));
            }
            let (s, h) = if vars.is_empty() {
                (base, hbase)
            } else {
                (
                    base.instance_builder().variations(vars.clone()).build(),
                    hbase.instance_builder().variations(vars).build(),
                )
            };
            // advances as Skia's Fontations scaler reports them (unhinted, linear metrics:
            // skrifa's FreeType-style 16.16 scale), then SkiaScalarToHarfBuzzPosition
            let advances = {
                // text drawn as paths is measured at one size and scaled
                // (SkStrikeSpec::MakeCanonicalized, kCanonicalTextSizeForPaths)
                let measured = if key.size > 256. { 64. } else { key.size };
                let fref = skrifa::FontRef::from_index(bytes.as_slice(), index).expect("a font");
                let coords: Vec<_> = s.normalized_coords().to_vec();
                let gm = skrifa::metrics::GlyphMetrics::new(
                    &fref,
                    skrifa::instance::Size::new(measured),
                    skrifa::instance::LocationRef::new(&coords),
                );
                let mut adv: Vec<i32> = (0..gm.glyph_count())
                    .map(|g| {
                        let w = gm.advance_width(skrifa::GlyphId::new(g)).unwrap_or(0.);
                        (w * (key.size / measured) * 65536.0) as i32
                    })
                    .collect();
                // bitmap-only fonts (Noto Color Emoji): Skia's FreeType scaler loads the strike
                // closest above the size (else the largest) and scales its integral advances
                // by size / ppem (SkScalerContext_FreeType::chooseBitmapStrike)
                use skrifa::raw::TableProvider;
                let outlines = fref.glyf().is_ok() || fref.cff().is_ok() || fref.cff2().is_ok();
                let strikes = skrifa::bitmap::BitmapStrikes::new(&fref);
                if !outlines && !strikes.is_empty() {
                    let strike = strikes
                        .iter()
                        .filter(|s| s.ppem() >= key.size)
                        .min_by(|a, b| a.ppem().total_cmp(&b.ppem()))
                        .or_else(|| strikes.iter().max_by(|a, b| a.ppem().total_cmp(&b.ppem())));
                    if let Some(strike) = strike {
                        let scale = key.size / strike.ppem();
                        for (g, a) in adv.iter_mut().enumerate() {
                            if let Some(px) = strike
                                .get(skrifa::GlyphId::new(g as u32))
                                .and_then(|b| b.advance)
                            {
                                *a = (px * scale * 65536.0) as i32;
                            }
                        }
                    }
                }
                adv
            };
            self.instances.insert(key, (s, h, Arc::new(advances)));
        }
        &self.instances[&key]
    }

    fn has_char(&mut self, key: FaceKey, ch: char) -> bool {
        self.instance(key).0.charmap().map_unicode(ch).is_some()
    }

    /// System fallback for a character: the first font of fontconfig's sort for the
    /// locale that has it (gfx::GetFallbackFontForChar, CachedFontSet).
    fn fallback_for(&mut self, ch: char, locale: &str) -> Option<usize> {
        let key = (ch, locale.to_string());
        if let Some(v) = self.fallback.get(&key) {
            return *v;
        }
        #[cfg(windows)]
        let hit = windows::fallback(ch, locale);
        #[cfg(not(windows))]
        let hit = {
            if !self.sorted.contains_key(locale) {
                let list = fc_sort(locale);
                self.sorted.insert(locale.to_string(), list);
            }
            let cp = ch as u32;
            self.sorted[locale]
                .iter()
                .find(|(_, _, cs)| cs.iter().any(|&(a, b)| cp >= a && cp <= b))
                .map(|(p, i, _)| (p.clone(), *i))
        };
        let v = hit.and_then(|(p, i)| self.load_system(&p, i));
        self.fallback.insert(key, v);
        v
    }

    /// Metrics of the primary font as the text's lines align it.
    pub fn metrics(&mut self, spec: &FontSpec) -> Metrics {
        self.flat_metrics(spec).in_lines(spec.lines)
    }

    /// Metrics of the primary font about its alphabetic baseline, as Blink's FontMetrics
    /// rounds them.
    pub fn flat_metrics(&mut self, spec: &FontSpec) -> Metrics {
        let Some(key) = self.primary(spec) else {
            return Metrics {
                ascent: Lu(0),
                descent: Lu(0),
                line_spacing: Lu(0),
                no_gap: Lu(0),
                x_height: 0.,
            };
        };
        self.face_metrics(key)
    }

    /// The ascent and descent of the font that shows until the web fonts load.
    pub fn height_before_web_fonts(&mut self, spec: &FontSpec) -> Lu {
        let web = std::mem::replace(&mut self.system_only, true);
        let m = self.metrics(spec);
        self.system_only = web;
        m.no_gap
    }

    pub fn face_metrics(&mut self, key: FaceKey) -> Metrics {
        let size = key.size;
        let font = self.instance(key).0.clone();
        let scaler = ScalerFont::hinted(
            font,
            size,
            HintOptions::auto().with_target(RasterTarget::Light),
        );
        let m = scaler.metrics();
        let lb = m.h_line().expect("a line");
        let (a, d, g) = (lb.ascender, -lb.descender, lb.line_gap);
        let (mut ai, mut di, gi) = (a.round() as i32, d.round() as i32, g.round() as i32);
        // FontMetrics::AscentDescentWithHacks: with subpixel positioning (a system font
        // above a device scale factor of 1) a descent that rounded down borrows a pixel
        // from the ascent, so overflow clips don't cut descenders
        if crate::value::dsf() > 1. && self.is_system(key) && (di as f32) < d && ai >= 1 {
            ai -= 1;
            di += 1;
        }
        let x_height = m.x_height().unwrap_or(a * 0.56);
        Metrics {
            ascent: Lu::from_int(ai),
            descent: Lu::from_int(di),
            line_spacing: Lu::from_int(ai + di + gi),
            no_gap: Lu::from_int(ai + di),
            x_height,
        }
    }

    /// The primary font's decoration metrics: the post table's underline position (px
    /// below the baseline, as Skia gives fUnderlinePosition) and thickness, and the OS/2
    /// typo ascender and descender normalized to the em (Blink's
    /// NormalizedTypoAscentAndDescent), falling back to the ascent and descent.
    pub fn deco_metrics(&mut self, spec: &FontSpec) -> DecoMetrics {
        use skrifa::raw::TableProvider;
        let m = self.flat_metrics(spec);
        let em = spec.size;
        let fallback = |a: f32, d: f32| {
            let h = a + d;
            (h > 0. && a >= 0. && a <= h).then(|| {
                let na = Lu::from_f32_round(a * em / h);
                (na, Lu::from_f32_round(em) - na)
            })
        };
        let mut out = DecoMetrics {
            underline: None,
            em_height: fallback(m.ascent.to_f32(), m.descent.to_f32()),
        };
        let Some(key) = self.primary(spec) else {
            return out;
        };
        let file = &self.files[key.file];
        let Ok(fref) = skrifa::FontRef::from_index(file.bytes.as_slice(), file.index) else {
            return out;
        };
        let upem = fref
            .head()
            .map(|h| h.units_per_em() as f32)
            .unwrap_or(1000.);
        let k = key.size / upem;
        if let Ok(post) = fref.post() {
            out.underline = Some((
                -(post.underline_position().to_i16() as f32) * k,
                post.underline_thickness().to_i16() as f32 * k,
            ));
        }
        if let Ok(os2) = fref.os2() {
            let (a, d) = (os2.s_typo_ascender(), -os2.s_typo_descender());
            if a > 0
                && let Some(v) = fallback(a as f32, d as f32)
            {
                out.em_height = Some(v);
            }
        }
        if spec.lines != Lines::Flat {
            let h = Lu::from_f32_round(em);
            out.em_height = Some((h - h / 2, h / 2));
        }
        out
    }

    /// The primary font's average and maximum character widths in px (OS/2
    /// xAvgCharWidth and the head bounding box's width, as Skia's SkFontMetrics gives
    /// fAvgCharWidth and fMaxCharWidth), for form controls' default sizes.
    pub fn char_widths(&mut self, spec: &FontSpec) -> (f32, Option<f32>) {
        use skrifa::raw::TableProvider;
        let Some(key) = self.primary(spec) else {
            return (0., None);
        };
        let file = &self.files[key.file];
        let Ok(fref) = skrifa::FontRef::from_index(file.bytes.as_slice(), file.index) else {
            return (0., None);
        };
        let Ok(head) = fref.head() else {
            return (0., None);
        };
        let upm = head.units_per_em() as f32;
        let k = key.size / upm;
        let avg = fref
            .os2()
            .map(|o| o.x_avg_char_width() as f32 * k)
            .unwrap_or(0.);
        let max = (head.x_max() as f32 - head.x_min() as f32) * k;
        // fonts that give the width of a full-width character are measured by their 0
        // (HasValidAvgCharWidth)
        let zero = Self::width_of(&self.shape("0", spec), 0..usize::MAX);
        if avg > zero * 1.7 {
            return (zero, None);
        }
        // the average is rounded up from a half and left as it is below
        (avg.max(avg.round()), Some(max))
    }

    /// Advances of `text` in `spec`: one (char index, advance + letter-spacing) per glyph,
    /// in visual (= logical, LTR) order. Characters go to the first family that has them,
    /// then to the system fallback.
    pub fn shape(&mut self, text: &str, spec: &FontSpec) -> Arc<Vec<Glyph>> {
        let Some(primary) = self.primary(spec) else {
            return Arc::new(Vec::new());
        };
        // the fallback families and the requested style pick the faces of characters
        // the primary font lacks, so they are part of the key
        let cache_key = (
            text.to_string(),
            primary,
            spec.letter_spacing.to_bits(),
            spec.families.clone(),
            spec.weight.to_bits(),
            spec.italic,
            spec.lines,
            spec.features.clone(),
        );
        if let Some(v) = self.shaped.get(&cache_key) {
            return v.clone();
        }
        let chars: Vec<char> = text.chars().collect();
        let mut keys: Vec<(FaceKey, Ranges)> = Vec::new();
        for f in &spec.families {
            keys.extend(self.faces_for(spec, f, &chars));
        }
        // with the families exhausted, the user's standard font (Times New Roman) comes
        // before system fallback (FontFallbackList::GetFontData, -webkit-standard)
        for (k, r) in self.faces_for(spec, "serif", &chars) {
            if !keys.iter().any(|(q, _)| *q == k) {
                keys.push((k, r));
            }
        }
        if keys.is_empty() {
            keys.push((primary, Ranges::default()));
        }
        // the font of each cluster: the family list, then system fallback
        let mut face: Vec<Option<FaceKey>> = vec![None; chars.len()];
        let clusters = clusters(text, &chars);
        for &(a, b, look) in &clusters {
            for (k, ranges) in &keys {
                if self.shows(*k, ranges, &chars[a..b], look, spec) {
                    face[a..b].fill(Some(*k));
                    break;
                }
            }
        }
        // System fallback runs per segment (emoji presentation or text) over all the
        // clusters still unshaped: one font per hint character, applied to every
        // remaining cluster it has (HarfBuzzShaper's reshape queue,
        // FontFallbackIterator). Emoji first get the emoji font (kFallbackPriorityFonts).
        let locale = self.locale.clone();
        let mut used: Vec<FaceKey> = keys.iter().map(|k| k.0).collect();
        for emoji in [false, true] {
            let mut asked: Vec<char> = Vec::new();
            let mut priority_done = !emoji;
            loop {
                let rem: Vec<(usize, usize, Look)> = clusters
                    .iter()
                    .copied()
                    .filter(|&(a, _, look)| face[a].is_none() && look.is_emoji() == emoji)
                    .collect();
                if rem.is_empty() {
                    break;
                }
                let file = if !priority_done {
                    priority_done = true;
                    // FAMILY emoji in the color-emoji locale (PlatformFallbackFontForCharacter)
                    self.fallback_for('\u{1F46A}', "und-Zsye")
                } else {
                    // ChooseHintIndex: the first character with a likely script, else the first
                    let hint = rem
                        .iter()
                        .skip(1)
                        .map(|&(a, ..)| chars[a])
                        .find(|c| c.is_alphabetic())
                        .unwrap_or(chars[rem[0].0]);
                    if asked.contains(&hint) {
                        break;
                    }
                    asked.push(hint);
                    self.fallback_for(hint, &locale)
                };
                let Some(file) = file else { continue };
                let (lo, hi) = self.files[file].weight;
                let key = FaceKey {
                    file,
                    weight: spec.weight.clamp(lo, hi),
                    synthetic_italic: spec.italic && spec.slants && !self.files[file].italic,
                    optical: true,
                    ..primary
                };
                // a font already tried shapes nothing new (UniqueOrNext)
                if used.contains(&key) {
                    continue;
                }
                used.push(key);
                for &(a, b, look) in &rem {
                    if self.shows(key, &Ranges::default(), &chars[a..b], look, spec) {
                        face[a..b].fill(Some(key));
                    }
                }
            }
        }
        // split into runs by face; what nothing has stays with the primary font (.notdef)
        // or turns another way (OrientationIterator)
        let mut upright = vec![spec.lines == Lines::Upright; chars.len()];
        if spec.lines == Lines::Mixed {
            for &(a, b, _) in &clusters {
                upright[a..b].fill(stands(chars[a]));
            }
        }
        let mut runs: Vec<(FaceKey, bool, usize, usize)> = Vec::new();
        for (i, f) in face.iter().enumerate() {
            let f = f.unwrap_or(primary);
            match runs.last_mut() {
                Some((g, u, _, e)) if *g == f && *u == upright[i] => *e = i + 1,
                _ => runs.push((f, upright[i], i, i + 1)),
            }
        }
        let mut out = Vec::new();
        for (key, upright, s, e) in runs {
            let run: String = chars[s..e].iter().collect();
            // char index of each byte offset in the run
            let mut byte_to_char = vec![0usize; run.len() + 1];
            for (ci, (bi, _)) in run.char_indices().enumerate() {
                byte_to_char[bi] = s + ci;
            }
            let script = || script_around(&chars, s);
            // a wide space the font lacks is its own space while the text before it is
            // shaped, so that text kerns against it; another font then draws it
            let shaped = match chars.get(e) {
                Some(&c) if space_stands_in(c) && !self.has_char(key, c) => format!("{run}{c}"),
                _ => run.clone(),
            };
            let Some(buf) = self.shape_run(key, &shaped, spec, upright, script) else {
                continue;
            };
            // letter-spacing as TextRunLayoutUnit(float) (truncated), once per cluster
            // (ShapeResultSpacing::SetSpacing, ApplySpacingOrExpansion)
            let ls = (spec.letter_spacing * 65536.0) as i32 as i64;
            let infos = buf.glyph_infos();
            let positions = buf.glyph_positions();
            for (i, (info, pos)) in infos.iter().zip(positions).enumerate() {
                if info.cluster as usize >= run.len() {
                    continue;
                }
                let ci = byte_to_char[info.cluster as usize];
                let last_of_cluster = infos.get(i + 1).is_none_or(|n| n.cluster != info.cluster);
                let spacing = if last_of_cluster && !is_zero_width(chars[ci]) {
                    ls
                } else {
                    0
                };
                out.push(Glyph {
                    ch: ci,
                    adv: if upright {
                        -(pos.y_advance as i64)
                    } else {
                        pos.x_advance as i64
                    } + spacing,
                    face: key,
                    id: info.glyph_id,
                    dx: pos.x_offset,
                    dy: pos.y_offset,
                    upright,
                });
            }
        }
        let v = Arc::new(out);
        self.shaped.insert(cache_key, v.clone());
        v
    }

    /// Shapes a run of text in one face; `script` is the text's around it, for a run of
    /// punctuation and symbols alone.
    fn shape_run(
        &mut self,
        key: FaceKey,
        run: &str,
        spec: &FontSpec,
        upright: bool,
        script: impl Fn() -> Option<harfrust::Script>,
    ) -> Option<Buffer> {
        let (hfont, advances) = {
            let i = self.instance(key);
            (i.1.clone(), i.2.clone())
        };
        let tall = upright.then(|| self.tall_metrics(key));
        let funcs = BlinkAdvances {
            advances: &advances,
            tall: tall.as_ref(),
        };
        let shaper = ShaperFont::new(&hfont)
            .with_scale((key.size * 65536.0) as i32)
            .with_font_funcs(Some(&funcs));
        let mut buf = Buffer::new();
        buf.push_str(run);
        buf.guess_segment_properties();
        if upright {
            buf.set_direction(harfrust::Direction::TopToBottom);
        }
        if own_script(&buf).is_none()
            && let Some(s) = script()
        {
            buf.set_script(Some(s));
        }
        let wanted = spec.features();
        let features: Vec<harfrust::Feature> = wanted
            .iter()
            .map(|(tag, on)| harfrust::Feature::new(harfrust::Tag::new(tag), *on, ..))
            .collect();
        // the plan depends on the face and segment properties only (hb_shape_plan_create_cached)
        let pk = (
            key,
            buf.direction(),
            buf.script(),
            buf.language().cloned(),
            wanted,
        );
        let plan = (buf.direction() != harfrust::Direction::Invalid).then(|| {
            &*self.plans.entry(pk).or_insert_with(|| {
                harfrust::ShapePlan::new(
                    &hfont,
                    buf.direction(),
                    buf.script(),
                    buf.language(),
                    &features,
                )
            })
        });
        harfrust::shape(
            &shaper,
            &mut buf,
            ShapeOptions::new().features(&features).plan(plan),
        )
        .is_ok()
        .then_some(buf)
    }

    /// Whether a face can show a cluster: it has every character, on its own or composed
    /// with the ones before it, and it is a color font if the cluster asks for one.
    fn shows(
        &mut self,
        key: FaceKey,
        ranges: &Ranges,
        cluster: &[char],
        look: Look,
        spec: &FontSpec,
    ) -> bool {
        if matches!(look, Look::Color | Look::Plain)
            && self.is_color(key.file) != (look == Look::Color)
        {
            return false;
        }
        let inside = |c: char| covers(ranges, c) || stands_in(c);
        if !cluster.iter().all(|&c| inside(c)) {
            return false;
        }
        if cluster
            .iter()
            .all(|&c| self.has_char(key, c) || stands_in(c))
        {
            return true;
        }
        // an accented letter the font has only as one character
        cluster.len() > 1 && {
            let text: String = cluster.iter().collect();
            self.shape_run(key, &text, spec, false, || None)
                .is_some_and(|b| b.glyph_infos().iter().all(|g| g.glyph_id != 0))
        }
    }

    /// Whether a font has glyphs in color.
    fn is_color(&self, file: usize) -> bool {
        use skrifa::raw::TableProvider;
        let f = &self.files[file];
        skrifa::FontRef::from_index(f.bytes.as_slice(), f.index).is_ok_and(|f| {
            f.colr().is_ok() || f.cbdt().is_ok() || f.sbix().is_ok() || f.svg().is_ok()
        })
    }

    /// The width of characters `range` of a shaped text as ShapeResult(View) has it:
    /// each run's advances summed exactly, then converted to float and added up.
    pub fn width_of(glyphs: &[Glyph], range: std::ops::Range<usize>) -> f32 {
        let mut w = 0.0f32;
        let mut run: Option<(FaceKey, i64)> = None;
        for &Glyph {
            ch: c,
            adv: a,
            face: f,
            ..
        } in glyphs
        {
            if !range.contains(&c) {
                continue;
            }
            match &mut run {
                Some((rf, sum)) if *rf == f => *sum += a,
                _ => {
                    if let Some((_, sum)) = run {
                        w += sum.max(0) as f32 / 65536.0;
                    }
                    run = Some((f, a));
                }
            }
        }
        if let Some((_, sum)) = run {
            w += sum.max(0) as f32 / 65536.0;
        }
        w
    }
}

/// Whether HarfBuzz shows `c` with the font's space, at another width, when the font lacks it
/// (hb_unicode_funcs_t::space_fallback_type).
fn space_stands_in(c: char) -> bool {
    matches!(
        c,
        '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

/// fontconfig's font list sorted for a locale, scalable TrueType/CFF faces only, with
/// their charsets (CachedFontSet::CreateFcFontSetForLocale, IsValidFontFromPattern).
#[cfg(not(windows))]
fn fc_sort(locale: &str) -> Vec<(String, u32, Vec<(u32, u32)>)> {
    let pattern = format!(":lang={locale}:scalable=true");
    let Some(out) = fc_match_cached(&[
        "-s",
        &pattern,
        "-f",
        "%{file}|%{index}|%{fontformat}|%{charset}\\n",
    ]) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out)
        .lines()
        .filter_map(|l| {
            let mut it = l.splitn(4, '|');
            let (path, index, format, cs) = (it.next()?, it.next()?, it.next()?, it.next()?);
            if format != "TrueType" && format != "CFF" {
                return None;
            }
            let ranges = cs
                .split_whitespace()
                .filter_map(|r| {
                    let (a, b) = r.split_once('-').unwrap_or((r, r));
                    Some((
                        u32::from_str_radix(a, 16).ok()?,
                        u32::from_str_radix(b, 16).ok()?,
                    ))
                })
                .collect();
            Some((path.to_string(), index.parse().ok()?, ranges))
        })
        .collect()
}

/// SkFontConfigInterface_direct's GetFontEquivClass for the Latin families: two names in
/// the same class are metric-compatible replacements.
#[cfg(not(windows))]
fn metric_compatible(a: &str, b: &str) -> bool {
    const CLASSES: [&[&str]; 4] = [
        &["arial", "arimo", "liberation sans"],
        &["times new roman", "tinos", "liberation serif"],
        &["courier new", "cousine", "liberation mono"],
        &["symbol", "symbol neu"],
    ];
    let class = |n: &str| {
        CLASSES
            .iter()
            .position(|c| c.iter().any(|f| f.eq_ignore_ascii_case(n)))
    };
    class(a).is_some() && class(a) == class(b)
}

/// `fc-match` output, memoized on disk: each spawn costs ~10 ms and a page makes a dozen.
/// The key includes the mtimes of fontconfig's cache directories, which fc-cache rewrites
/// whenever the installed fonts change.
#[cfg(not(windows))]
fn fc_match_cached(args: &[&str]) -> Option<Vec<u8>> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    args.hash(&mut h);
    let home = std::env::var_os("HOME").map(|d| Path::new(&d).join(".cache/fontconfig"));
    for d in [Some(Path::new("/var/cache/fontconfig").to_path_buf()), home]
        .into_iter()
        .flatten()
    {
        std::fs::metadata(&d)
            .and_then(|m| m.modified())
            .ok()
            .hash(&mut h);
    }
    let dir = std::env::temp_dir().join("lz_fc");
    let path = dir.join(format!("{:016x}", h.finish()));
    if let Ok(b) = std::fs::read(&path) {
        return Some(b);
    }
    let out = std::process::Command::new("fc-match")
        .args(args)
        .output()
        .ok()?;
    if out.status.success() {
        let _ = std::fs::create_dir_all(&dir);
        // write then rename, so a concurrent reader never sees a partial file
        let tmp = dir.join(format!("{:016x}.{}", h.finish(), std::process::id()));
        if std::fs::write(&tmp, &out.stdout).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
    Some(out.stdout)
}

/// Whether this machine has a font family called `name`, or one that stands for it.
pub(crate) fn installed(name: &str) -> bool {
    let name = name.to_lowercase();
    #[cfg(windows)]
    return windows::family(&name, 400., false).is_some();
    #[cfg(not(windows))]
    fc_match_cached(&["-f", "%{family}", &name.replace('-', "\\-")])
        .and_then(|out| String::from_utf8(out).ok())
        .is_some_and(|found| {
            found
                .split(',')
                .any(|f| f.eq_ignore_ascii_case(&name) || metric_compatible(&name, f))
        })
}

/// What a grapheme cluster asks of its font (Blink's FontFallbackPriority): emoji fall
/// back to the emoji font first, and a variation selector accepts no other kind of font.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Look {
    Text,
    Emoji,
    /// ends in U+FE0E: text, not emoji
    Plain,
    /// has U+FE0F: emoji, not text
    Color,
}

impl Look {
    fn is_emoji(self) -> bool {
        matches!(self, Look::Emoji | Look::Color)
    }

    /// The classes of Chrome's emoji segmenter (emoji_presentation_scanner.rl).
    fn of(cluster: &[char]) -> Look {
        use unicode_properties::{EmojiStatus, UnicodeEmoji};
        let status = cluster[0].emoji_status();
        if !cluster[0].is_emoji_char() {
            return Look::Text;
        }
        if cluster.get(1) == Some(&'\u{FE0E}') {
            return Look::Plain;
        }
        if cluster.contains(&'\u{FE0F}') {
            return Look::Color;
        }
        let flag = |c: char| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c);
        if flag(cluster[0]) {
            return if cluster.len() > 1 {
                Look::Emoji
            } else {
                Look::Text
            };
        }
        let joined = cluster.contains(&'\u{200D}') || cluster.get(1) == Some(&'\u{20E0}');
        let by_default = matches!(
            status,
            EmojiStatus::EmojiPresentation
                | EmojiStatus::EmojiModifierBase
                | EmojiStatus::EmojiPresentationAndModifierBase
                | EmojiStatus::EmojiPresentationAndEmojiComponent
                | EmojiStatus::EmojiPresentationAndModifierAndEmojiComponent
        );
        if joined || by_default {
            Look::Emoji
        } else {
            Look::Text
        }
    }
}

/// The grapheme clusters of a text, by character index: shaping never splits one between
/// fonts, so an emoji sequence or an accented letter stays whole.
fn clusters(text: &str, chars: &[char]) -> Vec<(usize, usize, Look)> {
    use unicode_segmentation::UnicodeSegmentation;
    // nothing below U+0300 joins its neighbors or is an emoji on its own
    if chars.iter().all(|&c| c < '\u{300}') {
        return (0..chars.len()).map(|i| (i, i + 1, Look::Text)).collect();
    }
    let mut at = 0;
    text.graphemes(true)
        .map(|g| {
            let a = at;
            at += g.chars().count();
            (a, at, Look::of(&chars[a..at]))
        })
        .collect()
}

/// Characters HarfBuzz shows with any font that has a space: the spaces of a set width
/// (Chrome leaves the ideographic one to a font that has it) and the ones with no mark of
/// their own.
fn stands_in(c: char) -> bool {
    matches!(
        c as u32,
        0xA0 | 0x2000..=0x200A | 0x202F | 0x205F
            | 0xAD
            | 0x034F
            | 0x061C
            | 0x180B..=0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xE0000..=0xE0FFF
    ) || c.is_control()
}

/// Characters letter-spacing skips (Character::TreatAsZeroWidthSpace).
fn is_zero_width(c: char) -> bool {
    matches!(c as u32, 0x200B..=0x200F | 0x202A..=0x202E | 0xFEFF | 0x00AD)
        || (c as u32) < 0x20 && c != '\t' && c != '\n'
}

struct BlinkAdvances<'a> {
    advances: &'a [i32],
    tall: Option<&'a TallMetrics>,
}

/// What sets a font's glyphs in vertical lines (OpenTypeVerticalData), in font units.
struct TallMetrics {
    /// px per font unit
    scale: f32,
    widths: Vec<u16>,
    heights: Vec<u16>,
    top_bearings: Vec<i16>,
    /// the VORG table: its default and the glyphs with an origin of their own
    origins: Option<(i16, HashMap<u32, i16>)>,
    /// for a font without vertical metrics
    ascent: f32,
    height: f32,
    scaler: ScalerFont,
    slanted: bool,
}

impl TallMetrics {
    fn at<T: Copy>(v: &[T], glyph: u32) -> Option<T> {
        v.get(glyph as usize).or(v.last()).copied()
    }

    fn advance(&self, glyph: u32) -> f32 {
        Self::at(&self.heights, glyph).map_or(self.height, |h| h as f32 * self.scale)
    }

    /// The middle of the glyph's top, from its horizontal origin (y up).
    fn origin(&self, glyph: u32) -> (f32, f32) {
        let x = Self::at(&self.widths, glyph).unwrap_or(0) as f32 * self.scale / 2.;
        if let Some((default, own)) = &self.origins {
            return (x, *own.get(&glyph).unwrap_or(default) as f32 * self.scale);
        }
        let Some(bearing) = Self::at(&self.top_bearings, glyph) else {
            return (x, self.ascent);
        };
        // the top of the glyph's mask, in whole pixels
        let all = crate::raster::IntRect::new(-4096, -4096, 4096, 4096);
        let top =
            crate::text2::glyph_coverage(&self.scaler, self.slanted, 0., glyph, 0., 0., all, 1.)
                .map_or(0, |(b, _)| b.top);
        (x, bearing as f32 * self.scale - top as f32)
    }
}
impl harfrust::FontFuncs for BlinkAdvances<'_> {
    fn glyph_h_advance(&self, _font: &ShaperFont, glyph: harfrust::GlyphId) -> i32 {
        self.advances
            .get(glyph.to_u32() as usize)
            .copied()
            .unwrap_or(0)
    }

    fn glyph_v_advance(&self, font: &ShaperFont, glyph: harfrust::GlyphId) -> i32 {
        match self.tall {
            Some(t) => (-t.advance(glyph.to_u32()) * 65536.) as i32,
            None => font.default_glyph_v_advance(glyph),
        }
    }

    fn glyph_v_origin(&self, font: &ShaperFont, glyph: harfrust::GlyphId) -> (i32, i32) {
        match self.tall {
            Some(t) => {
                let (x, y) = t.origin(glyph.to_u32());
                ((x * 65536.) as i32, (y * 65536.) as i32)
            }
            None => font.default_glyph_v_origin(glyph),
        }
    }
}

impl FontDb {
    fn tall_metrics(&mut self, key: FaceKey) -> TallMetrics {
        use skrifa::raw::TableProvider;
        let m = self.face_metrics(key);
        let font = self.instance(key).0.clone();
        let file = &self.files[key.file];
        let mut t = TallMetrics {
            scale: 0.,
            widths: Vec::new(),
            heights: Vec::new(),
            top_bearings: Vec::new(),
            origins: None,
            ascent: m.ascent.to_f32(),
            height: (m.ascent + m.descent).to_f32(),
            scaler: crate::text2::glyph_scaler(&font, key.size, key.synthetic_italic),
            slanted: key.synthetic_italic,
        };
        let Ok(fref) = skrifa::FontRef::from_index(file.bytes.as_slice(), file.index) else {
            return t;
        };
        t.scale = key.size / fref.head().map_or(1000., |h| h.units_per_em() as f32);
        if let Ok(hmtx) = fref.hmtx() {
            t.widths = hmtx.h_metrics().iter().map(|m| m.advance()).collect();
        }
        let (Ok(_), Ok(vmtx)) = (fref.vhea(), fref.vmtx()) else {
            return t;
        };
        t.heights = vmtx.v_metrics().iter().map(|m| m.advance()).collect();
        if let Ok(vorg) = fref.vorg() {
            let own = vorg
                .vert_origin_y_metrics()
                .iter()
                .map(|m| (m.glyph_index().to_u32(), m.vert_origin_y()))
                .collect();
            t.origins = Some((vorg.default_vert_origin_y(), own));
            return t;
        }
        t.top_bearings = vmtx.v_metrics().iter().map(|m| m.side_bearing()).collect();
        t.top_bearings
            .extend(vmtx.top_side_bearings().iter().map(|b| b.get()));
        t
    }

    /// The face's font with its variations applied, for drawing.
    pub fn face_font(&mut self, key: FaceKey) -> skrifa::Font {
        self.instance(key).0.clone()
    }

    /// A PNG bitmap glyph (CBDT, sbix) as Skia's Fontations scaler picks it: the strike
    /// skrifa's `glyph_for_size` returns for the size (exact, else nearest larger, else
    /// nearest smaller), when the font has no COLR glyph for the id (vector color wins).
    pub fn color_bitmap(&mut self, key: FaceKey, gid: u32) -> Option<ColorBitmap> {
        use skrifa::raw::TableProvider;
        let file = &self.files[key.file];
        let fref = skrifa::FontRef::from_index(file.bytes.as_slice(), file.index).ok()?;
        if fref.colr().is_ok() {
            return None;
        }
        let strikes = skrifa::bitmap::BitmapStrikes::new(&fref);
        if strikes.is_empty() {
            return None;
        }
        let g = strikes.glyph_for_size(
            skrifa::instance::Size::new(key.size),
            skrifa::GlyphId::new(gid),
        )?;
        let skrifa::bitmap::BitmapData::Png(png) = g.data else {
            return None;
        };
        Some(ColorBitmap {
            png: png.to_vec(),
            ppem: g.ppem_y,
            bearing: (g.bearing_x, g.bearing_y),
            inner: (g.inner_bearing_x, g.inner_bearing_y),
            bottom_left: matches!(g.placement_origin, skrifa::bitmap::Origin::BottomLeft),
            upem: fref.head().ok()?.units_per_em() as f32,
        })
    }

    /// The weight range the face's file covers (a static face: one weight).
    /// A system font (found through fontconfig) rather than a web font. Chrome on Linux
    /// renders system fonts with gfx::FontRenderParams, which turn hinting off when the
    /// device scale factor is above 1 (subpixel positioning); web fonts keep the default
    /// render style.
    pub fn is_system(&self, key: FaceKey) -> bool {
        self.system_files.contains(&key.file)
    }

    pub fn face_weights(&self, key: FaceKey) -> (f32, f32) {
        self.files[key.file].weight
    }

    /// The family of a face and its used weight, for debugging.
    pub fn face_name(&self, key: FaceKey) -> String {
        format!("{} {}", self.files[key.file].family, key.weight)
    }

    pub fn debug_declared(&self) {
        for d in &self.declared {
            eprintln!(
                "{} {:?} {} file={} ({}) ranges={}",
                d.family,
                d.weight,
                d.italic,
                d.file,
                self.files[d.file].family,
                d.ranges.len()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(families: &[&str]) -> FontSpec {
        FontSpec {
            families: families.iter().map(|f| f.to_string()).collect(),
            weight: 400.,
            italic: false,
            slants: true,
            stretch: 100.,
            size: 16.,
            letter_spacing: 0.,
            lines: Lines::Flat,
            features: Default::default(),
        }
    }

    fn faces(g: &[Glyph]) -> Vec<usize> {
        g.iter().map(|g| g.face.file).collect()
    }

    #[test]
    fn shaping_cache_tells_fallback_lists_apart() {
        let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/fonts"));
        // characters the primary family lacks go to the second family
        let text = "a\u{2192}\u{2116}\u{25CF}";
        let inter = spec(&["instrument serif", "inter"]);
        let mono = spec(&["instrument serif", "jetbrains mono"]);
        let db = || {
            let mut db = FontDb::new(dir);
            for f in ["instrument serif", "inter", "jetbrains mono"] {
                db.declare_face(f, "", None, false);
            }
            db
        };
        let mut shared = db();
        let a = shared.shape(text, &inter);
        let b = shared.shape(text, &mono);
        assert_ne!(faces(&a), faces(&b));
        let fresh = db().shape(text, &mono);
        assert_eq!(faces(&b), faces(&fresh));
    }

    #[test]
    fn a_google_family_loads_the_subset_files_its_text_needs() {
        let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/fonts"));
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = asked.clone();
        let fetch: crate::Fetcher = Arc::new(move |url: &str| {
            log.lock().unwrap().push(url.to_string());
            let file = match url {
                "https://f/cyrillic" => "JetBrainsMono[wght].ttf",
                "https://f/latin" => "InstrumentSerif-Regular.ttf",
                _ => return None,
            };
            std::fs::read(dir.join(file)).ok()
        });
        let face = |family: &str, name: &str, range: &str| {
            format!(
                "@font-face {{ font-family: '{family}'; font-weight: 400; \
                 src: url(https://f/{name}) format('woff2'); unicode-range: {range}; }}"
            )
        };
        let mut db = FontDb::new(dir);
        let css = face("Cut", "cyrillic", "U+0301, U+0400-045F")
            + &face("Cut", "latin", "U+0000-00FF, U+2000-206F")
            + &face("Gone", "gone", "U+0000-00FF");
        db.declare_google_css(&css, "https://fonts.googleapis.com/css2", Some(&fetch));
        let cut = spec(&["cut", "inter"]);
        let latin = db.shape("a b", &cut);
        assert_eq!(*asked.lock().unwrap(), ["https://f/latin"]);
        assert_eq!(db.files[latin[0].face.file].family, "instrument serif");
        let both = db.shape("a\u{0431}", &cut);
        let family = |g: &Glyph| db.files[g.face.file].family.clone();
        assert_eq!(
            both.iter().map(family).collect::<Vec<_>>(),
            ["instrument serif", "jetbrains mono"]
        );
        // a file that cannot be fetched leaves the text to the next family
        let next = db.shape("a", &spec(&["gone", "cut"]));
        assert_eq!(next[0].face, latin[0].face);
        assert_eq!(asked.lock().unwrap().len(), 3);
    }

    #[test]
    fn unicode_ranges_are_searched_in_order() {
        let r = sorted_ranges(&unicode_ranges("U+4??, U+0-7F, U+60-90, U+2122"));
        assert_eq!(&*r, [(0, 0x90), (0x400, 0x4FF), (0x2122, 0x2122)]);
        for (ch, want) in [
            ('a', true),
            ('\u{91}', false),
            ('\u{4FF}', true),
            ('\u{2123}', false),
        ] {
            assert_eq!(covers(&r, ch), want, "{ch:?}");
        }
        assert!(covers(&Ranges::default(), 'a'));
    }

    #[test]
    fn generic_and_named_families_find_system_fonts() {
        let mut db = FontDb::new(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/fonts")));
        for family in ["sans-serif", "serif", "monospace", "arial"] {
            let glyphs = db.shape("Hamburg", &spec(&[family]));
            assert_eq!(glyphs.len(), 7, "{family}");
            assert!(
                glyphs.iter().all(|g| g.id != 0 && db.is_system(g.face)),
                "{family}: {glyphs:?}"
            );
        }
        // a script the primary font lacks falls back to a system font that has it;
        // only Windows ships one for Devanagari on every machine
        if cfg!(windows) {
            let glyphs = db.shape("\u{0915}", &spec(&["arial"]));
            assert!(glyphs.iter().all(|g| g.id != 0), "{glyphs:?}");
        }
    }

    #[test]
    fn a_grapheme_cluster_is_never_split_between_faces() {
        // an accented letter, a family joined by U+200D, a flag and a letter
        let text = "e\u{301}\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{1F1E8}\u{1F1F1}a";
        let chars: Vec<char> = text.chars().collect();
        assert_eq!(
            clusters(text, &chars),
            [
                (0, 2, Look::Text),
                (2, 7, Look::Emoji),
                (7, 9, Look::Emoji),
                (9, 10, Look::Text),
            ]
        );
    }

    #[test]
    fn a_clusters_look_follows_its_presentation() {
        for (cluster, want) in [
            ("a", Look::Text),
            // text by default, unless U+FE0F asks for the emoji
            ("\u{2764}", Look::Text),
            ("\u{2764}\u{FE0F}", Look::Color),
            ("\u{1F600}", Look::Emoji),
            ("\u{1F600}\u{FE0E}", Look::Plain),
            // a lone regional indicator is a letter, a pair is a flag
            ("\u{1F1E8}", Look::Text),
            ("\u{1F1E8}\u{1F1F1}", Look::Emoji),
        ] {
            let chars: Vec<char> = cluster.chars().collect();
            assert_eq!(Look::of(&chars), want, "{cluster:?}");
        }
    }

    #[test]
    fn spaces_and_invisible_characters_need_no_font_of_their_own() {
        for c in ['\u{A0}', '\u{2003}', '\u{200D}', '\u{FE0F}', '\u{AD}', '\n'] {
            assert!(stands_in(c), "{c:?}");
        }
        // the ideographic space is left to a font that has it
        for c in ['a', ' ', '\u{3000}', '\u{1F600}'] {
            assert!(!stands_in(c), "{c:?}");
        }
    }
}
