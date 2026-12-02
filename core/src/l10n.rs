//! The interface's words in the reader's language (docs/adr/0003-localization.md).
//!
//! English is the source, in `locales/en/*.ftl`; a translation is in
//! `locales/<language>/*.ftl`. Both are in the binary. Crowdin exports only the
//! languages that ship (`export_languages` in `crowdin.yml`), so every folder in
//! `locales/` ships, and a test holds the two lists together.
//!
//! `t!("key", name = value)` looks a key up in the language in use, then in
//! English, then gives the key itself: a missing string shows, it never panics.
//! The language is the system's until the Language setting picks one, and a new
//! pick applies at once: views read their words when they draw.

use std::borrow::Cow;
use std::sync::{Arc, RwLock};

pub use fluent_bundle::FluentArgs;
use fluent_bundle::FluentResource;
use fluent_bundle::concurrent::FluentBundle;
use gpui::SharedString;
use rust_embed::RustEmbed;
use unic_langid::LanguageIdentifier;

#[derive(RustEmbed)]
#[folder = "../locales"]
struct Locales;

/// The source language, and the last step before the key itself.
pub const ENGLISH: &str = "en";

/// English with accented letters and about 35% more text, in brackets: text
/// that stays plain is hard-coded, and a cut-off bracket is clipped. Dev builds
/// only.
pub const PSEUDO: &str = "en-XA";

/// Looks `key` up with `name = value` arguments: in the language in use, then
/// English, then the key itself.
///
/// ```ignore
/// t!("settings-language-title");
/// t!("sessions-count", count = 3);
/// ```
#[macro_export]
macro_rules! t {
    ($key:literal $(,)?) => {
        $crate::l10n::text($key, None)
    };
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {{
        let mut args = $crate::l10n::FluentArgs::new();
        $(args.set(stringify!($name), $value);)+
        $crate::l10n::text($key, Some(&args))
    }};
}

/// A piece of interface text that is either English still in the code or a
/// key in `locales/`, so a table of strings can move one row at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Text {
    /// English that has not moved to `locales/` yet.
    Plain(&'static str),
    /// A key in `locales/en/*.ftl`, without arguments.
    Key(&'static str),
}

impl Text {
    pub fn get(self) -> SharedString {
        match self {
            Text::Plain(s) => SharedString::new_static(s),
            Text::Key(key) => text(key, None),
        }
    }

    /// The English, whatever language is in use: a search finds a row by its
    /// English words too.
    pub fn english(self) -> SharedString {
        match self {
            Text::Plain(s) => SharedString::new_static(s),
            Text::Key(key) => format(&loaded().english, key, None)
                .map_or_else(|| SharedString::from(key.to_string()), SharedString::from),
        }
    }
}

impl From<Text> for SharedString {
    fn from(t: Text) -> SharedString {
        t.get()
    }
}

impl std::fmt::Display for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.get())
    }
}

type Bundle = FluentBundle<FluentResource>;

/// The bundles of the language in use.
struct Loaded {
    /// The tag in use: `en`, a shipped language or `en-XA`.
    tag: String,
    /// `None` when the language in use is English.
    active: Option<Bundle>,
    english: Bundle,
    /// Worked out once here, since every window root asks each frame.
    han: Option<Han>,
}

static LOADED: RwLock<Option<Arc<Loaded>>> = RwLock::new(None);

/// The text for `key`. `t!` is the way to call it.
pub fn text(key: &str, args: Option<&FluentArgs>) -> SharedString {
    let loaded = loaded();
    let found = loaded
        .active
        .as_ref()
        .and_then(|b| format(b, key, args))
        .or_else(|| format(&loaded.english, key, args));
    match found {
        Some(s) if loaded.tag == PSEUDO => pad(&s).into(),
        Some(s) => s.into(),
        None => {
            if cfg!(debug_assertions) {
                eprintln!("arakun: no text for {key} in locales/en");
            }
            SharedString::from(key.to_string())
        }
    }
}

fn format(bundle: &Bundle, key: &str, args: Option<&FluentArgs>) -> Option<String> {
    let pattern = bundle.get_message(key)?.value()?;
    let mut errors = Vec::new();
    let s = bundle.format_pattern(pattern, args, &mut errors);
    // A missing argument shows as `{$name}`: wrong, but readable.
    if cfg!(debug_assertions) && !errors.is_empty() {
        eprintln!("arakun: {key}: {errors:?}");
    }
    Some(s.into_owned())
}

fn loaded() -> Arc<Loaded> {
    if let Some(l) = LOADED.read().unwrap_or_else(|e| e.into_inner()).as_ref() {
        return l.clone();
    }
    let chosen = crate::settings::read(|s| s.general.language.clone());
    let mut slot = LOADED.write().unwrap_or_else(|e| e.into_inner());
    slot.get_or_insert_with(|| Arc::new(load(&resolve(chosen.as_deref()))))
        .clone()
}

/// The tag to use for a choice: the choice when this build has it, else the
/// system's language when it has that, else English.
fn resolve(chosen: Option<&str>) -> String {
    let have = languages();
    if let Some(c) = chosen.filter(|c| have.iter().any(|h| h == c)) {
        return c.to_string();
    }
    sys_locale::get_locales()
        .find_map(|l| matching(&l, &have))
        .unwrap_or_else(|| ENGLISH.to_string())
}

/// The language of `have` that a system locale such as `nl_BE.UTF-8` or
/// `pt-BR` asks for: the whole tag, then its language alone.
fn matching(system: &str, have: &[String]) -> Option<String> {
    let tag = system.split(['.', '@']).next()?.replace('_', "-");
    let id: LanguageIdentifier = tag.parse().ok()?;
    let real = |h: &&String| h.as_str() != PSEUDO;
    have.iter()
        .filter(real)
        .find(|h| h.parse::<LanguageIdentifier>().is_ok_and(|h| h == id))
        .or_else(|| {
            have.iter()
                .filter(real)
                .find(|h| h.as_str() == id.language.as_str())
        })
        .cloned()
}

fn load(tag: &str) -> Loaded {
    let english = bundle(ENGLISH, None);
    let active = match tag {
        ENGLISH => None,
        PSEUDO => Some(bundle(ENGLISH, Some(accented))),
        _ => Some(bundle(tag, None)),
    };
    Loaded {
        tag: tag.to_string(),
        active,
        english,
        han: Han::of(tag),
    }
}

fn bundle(folder: &str, transform: Option<fn(&str) -> Cow<'_, str>>) -> Bundle {
    let id: LanguageIdentifier = folder.parse().unwrap_or_default();
    let mut bundle = Bundle::new_concurrent(vec![id]);
    // The marks Fluent puts around a variable are for right-to-left text,
    // which the app does not lay out yet; GPUI would draw them as boxes.
    bundle.set_use_isolating(false);
    bundle.set_transform(transform);
    for (name, source) in files(folder) {
        let resource = FluentResource::try_new(source).unwrap_or_else(|(partial, errors)| {
            eprintln!("arakun: locales/{name}: {errors:?}");
            partial
        });
        if let Err(errors) = bundle.add_resource(resource) {
            eprintln!("arakun: locales/{name}: {errors:?}");
        }
    }
    bundle
}

/// The `.ftl` files of one folder of `locales/`, by path.
fn files(folder: &str) -> Vec<(String, String)> {
    let prefix = format!("{folder}/");
    let mut out: Vec<(String, String)> = Locales::iter()
        .filter(|p| p.starts_with(&prefix) && p.ends_with(".ftl"))
        .filter_map(|p| {
            let source = Locales::get(&p)?.data;
            Some((p.to_string(), String::from_utf8_lossy(&source).into_owned()))
        })
        .collect();
    out.sort();
    out
}

/// The languages this build has, in the order the setting lists them:
/// English, the shipped translations, then `en-XA` in a dev build.
pub fn languages() -> Vec<String> {
    let mut shipped: Vec<String> = Locales::iter()
        .filter(|p| p.ends_with(".ftl"))
        .filter_map(|p| p.split_once('/').map(|(folder, _)| folder.to_string()))
        .filter(|f| f != ENGLISH)
        .collect();
    shipped.sort();
    shipped.dedup();
    let mut out = vec![ENGLISH.to_string()];
    out.extend(shipped);
    if cfg!(debug_assertions) {
        out.push(PSEUDO.to_string());
    }
    out
}

/// The tag in use now.
pub fn active() -> String {
    loaded().tag.clone()
}

/// The Han shapes of the language in use, if it writes with Han characters.
pub fn han() -> Option<Han> {
    loaded().han
}

/// The shapes a reader expects of the Han characters that Chinese, Japanese
/// and Korean share. One code point is drawn differently in each, and the
/// system picks by the system's language, so a font for the interface's
/// language has to come first (`theme::sans_fallbacks`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Han {
    Simplified,
    Traditional,
    Japanese,
    Korean,
}

impl Han {
    /// The shapes for a tag such as `ja`, `zh-CN`, `zh-Hant` or `zh-TW`;
    /// `None` for a language without Han characters.
    pub fn of(tag: &str) -> Option<Han> {
        let id: LanguageIdentifier = tag.parse().ok()?;
        match id.language.as_str() {
            "ja" => Some(Han::Japanese),
            "ko" => Some(Han::Korean),
            "zh" => {
                let traditional = match id.script {
                    Some(script) => script.as_str() == "Hant",
                    None => id
                        .region
                        .is_some_and(|r| matches!(r.as_str(), "TW" | "HK" | "MO")),
                };
                Some(if traditional {
                    Han::Traditional
                } else {
                    Han::Simplified
                })
            }
            _ => None,
        }
    }
}

/// What the Language setting holds: `None` follows the system.
pub fn choice() -> Option<String> {
    crate::settings::read(|s| s.general.language.clone())
}

/// Saves the Language setting and uses it from the next string on. The
/// caller redraws the windows.
pub fn set_choice(tag: Option<String>) -> crate::settings::Saving {
    let next = Arc::new(load(&resolve(tag.as_deref())));
    *LOADED.write().unwrap_or_else(|e| e.into_inner()) = Some(next);
    crate::settings::change(|s| s.general.language = tag)
}

/// A language's name in that language, which is how someone finds their own.
/// It stays the same whatever language the interface is in.
pub fn name(tag: &str) -> Cow<'static, str> {
    let known = match tag {
        "en" => "English",
        PSEUDO => "Pseudo (en-XA)",
        "ar" => "العربية",
        "ca" => "Català",
        "cs" => "Čeština",
        "da" => "Dansk",
        "de" => "Deutsch",
        "el" => "Ελληνικά",
        "es" => "Español",
        "fi" => "Suomi",
        "fr" => "Français",
        "he" => "עברית",
        "hu" => "Magyar",
        "id" => "Bahasa Indonesia",
        "it" => "Italiano",
        "ja" => "日本語",
        "ko" => "한국어",
        "nb" | "no" => "Norsk",
        "nl" => "Nederlands",
        "pl" => "Polski",
        "pt" => "Português",
        "ro" => "Română",
        "ru" => "Русский",
        "sv" => "Svenska",
        "tr" => "Türkçe",
        "uk" => "Українська",
        "vi" => "Tiếng Việt",
        "zh" => "中文",
        _ => return Cow::Owned(tag.to_string()),
    };
    Cow::Borrowed(known)
}

/// `en-XA`'s letters: the same word, with accents, so it still reads. Only
/// letters Geist has (assets/fonts): one it lacks comes from a fallback font
/// and looks broken for a reason that isn't the interface's.
fn accented(s: &str) -> Cow<'_, str> {
    Cow::Owned(
        s.chars()
            .map(|c| match c {
                'a' => 'à',
                'c' => 'ç',
                'e' => 'é',
                'g' => 'ğ',
                'i' => 'î',
                'n' => 'ñ',
                'o' => 'ö',
                's' => 'š',
                'u' => 'û',
                'y' => 'ý',
                'z' => 'ž',
                'A' => 'Å',
                'C' => 'Ç',
                'E' => 'É',
                'I' => 'Î',
                'N' => 'Ñ',
                'O' => 'Ö',
                'S' => 'Š',
                'U' => 'Û',
                'Y' => 'Ý',
                c => c,
            })
            .collect(),
    )
}

/// `en-XA`'s length: brackets around the whole text and words to about 35%
/// more, as a translation into a longer language such as German runs. Words,
/// not a run of one symbol, so the text wraps as a sentence would.
fn pad(s: &str) -> String {
    const WORDS: [&str; 10] = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten",
    ];
    let want = s.chars().count() + (s.chars().count() * 35).div_ceil(100);
    let mut out = format!("[{s}");
    for word in WORDS.iter().cycle() {
        // The closing bracket counts too.
        if out.chars().count() + 1 >= want {
            break;
        }
        out.push(' ');
        out.push_str(word);
    }
    out.push(']');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};

    #[test]
    fn han_shapes_follow_the_tag() {
        assert_eq!(Han::of("ja"), Some(Han::Japanese));
        assert_eq!(Han::of("ja-JP"), Some(Han::Japanese));
        assert_eq!(Han::of("ko"), Some(Han::Korean));
        assert_eq!(Han::of("zh"), Some(Han::Simplified));
        assert_eq!(Han::of("zh-CN"), Some(Han::Simplified));
        assert_eq!(Han::of("zh-Hans-HK"), Some(Han::Simplified));
        assert_eq!(Han::of("zh-TW"), Some(Han::Traditional));
        assert_eq!(Han::of("zh-HK"), Some(Han::Traditional));
        assert_eq!(Han::of("zh-Hant"), Some(Han::Traditional));
        for none in [ENGLISH, PSEUDO, "nl", "ru", "el", "not a tag"] {
            assert_eq!(Han::of(none), None, "{none}");
        }
    }

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    /// The messages of an `.ftl` source: key, the comment above it, and the
    /// variables its text uses.
    struct Message {
        commented: bool,
        vars: BTreeSet<String>,
    }

    fn messages(source: &str) -> BTreeMap<String, Message> {
        let var = regex::Regex::new(r"\{\s*\$([A-Za-z][A-Za-z0-9_-]*)").unwrap();
        let mut out = BTreeMap::new();
        let mut current: Option<String> = None;
        let mut comment = false;
        for line in source.lines() {
            if line.starts_with('#') {
                comment = true;
                current = None;
                continue;
            }
            if line.trim().is_empty() {
                comment = false;
                current = None;
                continue;
            }
            let text = if line.starts_with([' ', '\t']) {
                line
            } else if let Some((key, rest)) = line.split_once('=') {
                let key = key.trim().to_string();
                out.insert(
                    key.clone(),
                    Message {
                        commented: comment,
                        vars: BTreeSet::new(),
                    },
                );
                comment = false;
                current = Some(key);
                rest
            } else {
                continue;
            };
            if let Some(m) = current.as_ref().and_then(|k| out.get_mut(k)) {
                m.vars
                    .extend(var.captures_iter(text).map(|c| c[1].to_string()));
            }
        }
        out
    }

    /// Every message of one folder of `locales/`, read from disk.
    fn folder(name: &str) -> BTreeMap<String, Message> {
        let mut out = BTreeMap::new();
        for e in std::fs::read_dir(root().join("locales").join(name))
            .unwrap()
            .flatten()
        {
            if e.path().extension().is_some_and(|x| x == "ftl") {
                out.extend(messages(&std::fs::read_to_string(e.path()).unwrap()));
            }
        }
        out
    }

    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                rust_files(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }

    /// The keys the code looks up, with where: `t!("key"` and
    /// `Text::Key("key"`, outside this file.
    fn used_keys() -> BTreeMap<String, String> {
        let call = regex::Regex::new(r#"(?:\bt!|Text::Key)\(\s*"([^"]+)""#).unwrap();
        let mut files = Vec::new();
        rust_files(&root().join("src"), &mut files);
        rust_files(&root().join("core/src"), &mut files);
        let mut out = BTreeMap::new();
        for f in files {
            if f.ends_with("core/src/l10n.rs") {
                continue;
            }
            let text = std::fs::read_to_string(&f).unwrap();
            for c in call.captures_iter(&text) {
                out.entry(c[1].to_string())
                    .or_insert_with(|| f.strip_prefix(root()).unwrap_or(&f).display().to_string());
            }
        }
        out
    }

    #[test]
    fn every_key_the_code_uses_is_in_english_and_every_english_key_is_used() {
        let english = folder(ENGLISH);
        let used = used_keys();
        let missing: Vec<String> = used
            .iter()
            .filter(|(k, _)| !english.contains_key(*k))
            .map(|(k, f)| format!("{k} ({f})"))
            .collect();
        assert!(missing.is_empty(), "not in locales/en: {missing:?}");
        let unused: Vec<&String> = english.keys().filter(|k| !used.contains_key(*k)).collect();
        assert!(unused.is_empty(), "in locales/en but not used: {unused:?}");
    }

    #[test]
    fn every_english_key_has_a_comment_that_says_where_it_shows() {
        let bare: Vec<String> = folder(ENGLISH)
            .into_iter()
            .filter(|(_, m)| !m.commented)
            .map(|(k, _)| k)
            .collect();
        assert!(bare.is_empty(), "no comment above: {bare:?}");
    }

    #[test]
    fn translations_have_english_keys_with_the_same_variables() {
        let english = folder(ENGLISH);
        for lang in languages()
            .into_iter()
            .filter(|l| l != ENGLISH && l != PSEUDO)
        {
            for (key, m) in folder(&lang) {
                let Some(en) = english.get(&key) else {
                    panic!("locales/{lang}: {key} is not in English");
                };
                assert_eq!(m.vars, en.vars, "locales/{lang}: {key}'s variables");
            }
        }
    }

    #[test]
    fn only_the_languages_crowdin_exports_ship() {
        let yml = std::fs::read_to_string(root().join("crowdin.yml")).unwrap();
        let exported: Vec<String> = yml
            .lines()
            .skip_while(|l| !l.starts_with("export_languages:"))
            .skip(1)
            .take_while(|l| l.starts_with("  - ") || l.trim_start().starts_with('#'))
            .filter_map(|l| l.trim().strip_prefix("- "))
            // `%two_letters_code%` names the folder: `pt-BR` goes in `pt/`.
            .map(|id| id.split('-').next().unwrap_or(id).to_lowercase())
            .collect();
        for lang in languages()
            .into_iter()
            .filter(|l| l != ENGLISH && l != PSEUDO)
        {
            assert!(
                exported.contains(&lang),
                "locales/{lang} is not in crowdin.yml's export_languages {exported:?}"
            );
        }
    }

    #[test]
    fn english_loads_and_falls_back_to_the_key() {
        let en = load(ENGLISH);
        assert!(en.active.is_none());
        assert_eq!(
            format(&en.english, "settings-language-title", None).as_deref(),
            Some("Language")
        );
        assert_eq!(format(&en.english, "no-such-key", None), None);
    }

    #[test]
    fn the_pseudo_language_accents_and_lengthens() {
        let xa = load(PSEUDO);
        let s = format(xa.active.as_ref().unwrap(), "settings-language-title", None).unwrap();
        assert_eq!(s, "Làñğûàğé");
        let padded = pad(&s);
        assert!(padded.starts_with('[') && padded.ends_with(']'));
        assert!(padded.chars().count() as f32 >= s.chars().count() as f32 * 1.3);
        assert_eq!(pad("Zoom"), "[Zoom]");
        assert_eq!(
            pad("Makes the whole interface bigger"),
            "[Makes the whole interface bigger one two three]"
        );
    }

    #[test]
    fn a_system_locale_finds_its_language() {
        let have: Vec<String> = ["en", "nl", "pt-BR", PSEUDO].map(String::from).to_vec();
        assert_eq!(matching("nl_BE.UTF-8", &have).as_deref(), Some("nl"));
        assert_eq!(matching("pt-BR", &have).as_deref(), Some("pt-BR"));
        assert_eq!(matching("en-US", &have).as_deref(), Some("en"));
        assert_eq!(matching("de-DE", &have), None);
        assert_eq!(matching("C", &have), None);
        assert_eq!(matching("en-XA", &have).as_deref(), Some("en"));
    }

    #[test]
    fn variables_go_into_the_text() {
        let mut b = Bundle::new_concurrent(vec![ENGLISH.parse().unwrap()]);
        b.set_use_isolating(false);
        b.add_resource(FluentResource::try_new("n = { $count } open".into()).unwrap())
            .unwrap();
        let mut args = FluentArgs::new();
        args.set("count", 3);
        assert_eq!(format(&b, "n", Some(&args)).as_deref(), Some("3 open"));
    }
}
