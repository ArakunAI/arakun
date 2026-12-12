//! System fonts on Windows, which has no fontconfig: the families Chrome's default
//! font settings name there, looked up in the fonts folders, and fallback to the first
//! font that has the character.

use std::sync::OnceLock;

use cosmic_text::fontdb::{Database, Family, ID, Query, Source, Stretch, Style, Weight};

/// The system's fonts folders, read once: a page asks for faces many times.
fn db() -> &'static Database {
    static DB: OnceLock<Database> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = Database::new();
        db.load_system_fonts();
        db
    })
}

/// A generic family as Chrome's default font settings on Windows name it.
fn generic(name: &str) -> Option<&'static str> {
    Some(match name {
        "sans-serif" => "Arial",
        "serif" => "Times New Roman",
        "monospace" | "ui-monospace" => "Consolas",
        // the system font: the message font (FontCache::SystemFontFamily)
        "system-ui" => "Segoe UI",
        "cursive" => "Comic Sans MS",
        "fantasy" => "Impact",
        _ => return None,
    })
}

/// The file and face index of `name` (lower case) at the closest weight and style,
/// when the system has that family, under its own name or its alternate one
/// (FontCache's AlternateFamilyName).
pub(super) fn family(name: &str, weight: f32, italic: bool) -> Option<(String, u32)> {
    let alternate = match name {
        "courier" => Some("courier new"),
        "times" => Some("times new roman"),
        "helvetica" => Some("arial"),
        _ => None,
    };
    let named = |fam: &str| {
        let db = db();
        // fontdb compares names exactly; CSS family names are case-insensitive
        let exact = db
            .faces()
            .flat_map(|f| f.families.iter())
            .find(|(n, _)| n.eq_ignore_ascii_case(fam))?
            .0
            .clone();
        let id = db.query(&Query {
            families: &[Family::Name(&exact)],
            weight: Weight(weight.round().clamp(1., 1000.) as u16),
            stretch: Stretch::Normal,
            style: if italic { Style::Italic } else { Style::Normal },
        })?;
        file_of(db, id)
    };
    match generic(name) {
        Some(fam) => named(fam),
        None => named(name).or_else(|| named(alternate?)),
    }
}

/// Fonts Windows ships for wide coverage, tried before the rest so the common scripts
/// get the face Chrome's Windows fallback picks.
const PREFERRED: &[&str] = &[
    "Segoe UI",
    "Arial",
    "Segoe UI Symbol",
    "Nirmala UI",
    "Microsoft YaHei",
    "Yu Gothic",
    "Malgun Gothic",
    "Leelawadee UI",
    "Ebrima",
    "Gadugi",
    "Microsoft Himalaya",
    "Mongolian Baiti",
    "Segoe UI Historic",
    "Cambria Math",
    "Segoe UI Emoji",
];

/// The first system font with `ch`: the locale's own fonts first (CJK, where one
/// character has a different shape per language), then `PREFERRED`, then every other.
pub(super) fn fallback(ch: char, locale: &str) -> Option<(String, u32)> {
    let db = db();
    let first: &[&str] = match locale {
        "und-Zsye" => &["Segoe UI Emoji"],
        l if l.starts_with("ja") => &["Yu Gothic", "Meiryo"],
        l if l.starts_with("ko") => &["Malgun Gothic"],
        "zh-TW" | "zh-HK" | "zh-Hant" => &["Microsoft JhengHei"],
        _ => &[],
    };
    let in_family = |fam: &'static str| {
        db.faces()
            .filter(move |f| f.families.iter().any(|(n, _)| n == fam))
            .map(|f| f.id)
    };
    let preferred = first.iter().chain(PREFERRED).flat_map(|f| in_family(f));
    let id = preferred
        .chain(db.faces().map(|f| f.id))
        .find(|&id| has(db, id, ch))?;
    file_of(db, id)
}

fn has(db: &Database, id: ID, ch: char) -> bool {
    db.with_face_data(id, |data, index| {
        skrifa::FontRef::from_index(data, index)
            .is_ok_and(|font| skrifa::charmap::Charmap::new(&font).map(ch).is_some())
    })
    .unwrap_or(false)
}

fn file_of(db: &Database, id: ID) -> Option<(String, u32)> {
    match db.face_source(id)? {
        (Source::File(path) | Source::SharedFile(path, _), index) => {
            Some((path.to_str()?.to_string(), index))
        }
        (Source::Binary(_), _) => None,
    }
}
