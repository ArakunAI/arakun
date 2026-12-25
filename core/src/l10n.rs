//! The interface's words in the reader's language (docs/adr/0004-arb-and-poeditor.md).
//!
//! English is the source, in `locales/en.arb`; a translation is in
//! `locales/<language>.arb`, exported from POEditor. Both are in the binary,
//! and every file in `locales/` ships, so a test keeps out a language that is
//! under 90% translated. A message is ICU MessageFormat (`message.rs`).
//!
//! `t!("key", name = value)` looks a key up in the language in use, then in
//! English, then gives the key itself: a missing string shows, it never panics.
//! The language is the system's until the Language setting picks one, and a new
//! pick applies at once: views read their words when they draw.

mod message;

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use gpui::SharedString;
use intl_pluralrules::{PluralRuleType, PluralRules};
use rust_embed::RustEmbed;
use unic_langid::LanguageIdentifier;

pub use message::{Arg, Args};
use message::{Message, Transform};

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
        let mut args = $crate::l10n::Args::new();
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
    /// A key in `locales/en.arb`, without arguments.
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

/// The messages of one language, with its plural rules.
struct Catalog {
    /// `None` for a language CLDR has no rules for: its plurals take `other`.
    rules: Option<PluralRules>,
    messages: HashMap<String, Message>,
}

/// The catalogs of the language in use.
struct Loaded {
    /// The tag in use: `en`, a shipped language or `en-XA`.
    tag: String,
    /// `None` when the language in use is English.
    active: Option<Catalog>,
    english: Catalog,
    /// Worked out once here, since every window root asks each frame.
    han: Option<Han>,
}

static LOADED: RwLock<Option<Arc<Loaded>>> = RwLock::new(None);

/// The text for `key`. `t!` is the way to call it.
pub fn text(key: &str, args: Option<&Args>) -> SharedString {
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

fn format(catalog: &Catalog, key: &str, args: Option<&Args>) -> Option<String> {
    let message = catalog.messages.get(key)?;
    let mut missing = Vec::new();
    let s = message.format(args, catalog.rules.as_ref(), &mut missing);
    if cfg!(debug_assertions) && !missing.is_empty() {
        eprintln!("arakun: {key}: no value for {missing:?}");
    }
    Some(s)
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

/// The tag to use for a choice: the choice when this build has it, else
/// `ARAKUN_LANGUAGE`, else the system's language when it has that, else
/// English.
fn resolve(chosen: Option<&str>) -> String {
    let have = languages();
    let shipped = |c: &&str| have.iter().any(|h| h == c);
    if let Some(c) = chosen.filter(shipped) {
        return c.to_string();
    }
    // `.cargo/config.toml` sets it to `en`, so tests, which compare English
    // text, pass on a machine in another language.
    let env = std::env::var("ARAKUN_LANGUAGE").ok();
    if let Some(c) = env.as_deref().filter(shipped) {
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
    let english = catalog(ENGLISH, ENGLISH, None);
    let active = match tag {
        ENGLISH => None,
        PSEUDO => Some(catalog(ENGLISH, ENGLISH, Some(accented))),
        _ => Some(catalog(tag, tag, None)),
    };
    Loaded {
        tag: tag.to_string(),
        active,
        english,
        han: Han::of(tag),
    }
}

/// The messages of `locales/<file>.arb`, with the plural rules of `tag`.
fn catalog(file: &str, tag: &str, transform: Option<Transform>) -> Catalog {
    let name = format!("{file}.arb");
    let source = Locales::get(&name).map(|f| f.data).unwrap_or_default();
    let mut messages = HashMap::new();
    match entries(&String::from_utf8_lossy(&source)) {
        Ok(entries) => {
            for (key, text) in texts(&entries) {
                match Message::parse(text, transform) {
                    Ok(message) => {
                        messages.insert(key.to_string(), message);
                    }
                    // Without it the key falls back to English.
                    Err(e) => eprintln!("arakun: locales/{name}: {key}: {e}"),
                }
            }
        }
        Err(e) => eprintln!("arakun: locales/{name}: {e}"),
    }
    Catalog {
        rules: plural_rules(tag),
        messages,
    }
}

/// CLDR's plural rules for a tag, or for its language alone: `pt-BR` has
/// none of its own and takes `pt`'s.
fn plural_rules(tag: &str) -> Option<PluralRules> {
    let id: LanguageIdentifier = tag.parse().ok()?;
    PluralRules::create(id.clone(), PluralRuleType::CARDINAL)
        .or_else(|_| {
            let language = LanguageIdentifier::from_parts(id.language, None, None, &[]);
            PluralRules::create(language, PluralRuleType::CARDINAL)
        })
        .ok()
}

/// The top level of an `.arb` file in the file's order: a message under its
/// key, and what describes it under `@key`. A list, so a test can find a key
/// that is there twice.
fn entries(source: &str) -> Result<Vec<(String, serde_json::Value)>, serde_json::Error> {
    struct Pairs;
    impl<'de> serde::de::Visitor<'de> for Pairs {
        type Value = Vec<(String, serde_json::Value)>;

        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            // l10n: part of serde's error about a broken file, for the log.
            f.write_str("an object of messages")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut out = Vec::new();
            while let Some(entry) = map.next_entry()? {
                out.push(entry);
            }
            Ok(out)
        }
    }
    serde::Deserializer::deserialize_map(&mut serde_json::Deserializer::from_str(source), Pairs)
}

/// The messages among an `.arb` file's entries. An empty one is a string
/// nobody translated yet, so it is left out and English shows.
fn texts(entries: &[(String, serde_json::Value)]) -> impl Iterator<Item = (&str, &str)> {
    entries
        .iter()
        .filter(|(key, _)| !key.starts_with('@'))
        .filter_map(|(key, value)| Some((key.as_str(), value.as_str()?)))
        .filter(|(_, text)| !text.is_empty())
}

/// The languages this build has, in the order the setting lists them:
/// English, the shipped translations, then `en-XA` in a dev build.
pub fn languages() -> Vec<String> {
    let mut shipped: Vec<String> = Locales::iter()
        .filter_map(|p| p.strip_suffix(".arb").map(str::to_string))
        .filter(|tag| tag != ENGLISH && !tag.contains('/'))
        .collect();
    shipped.sort();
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
        PSEUDO => "Pseudo (en-XA)", // l10n: a dev build's test language, named for developers.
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
        "id" => "Bahasa Indonesia", // l10n: a language's own name, see above.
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
        "vi" => "Tiếng Việt", // l10n: a language's own name, see above.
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

    /// The entries of `locales/<tag>.arb`, read from disk.
    fn file(tag: &str) -> Vec<(String, serde_json::Value)> {
        let path = root().join("locales").join(format!("{tag}.arb"));
        entries(&std::fs::read_to_string(&path).unwrap())
            .unwrap_or_else(|e| panic!("locales/{tag}.arb: {e}"))
    }

    /// Every message of a file, read: a message that does not parse fails here.
    fn messages(tag: &str, entries: &[(String, serde_json::Value)]) -> BTreeMap<String, Message> {
        texts(entries)
            .map(|(key, text)| {
                let message = Message::parse(text, None)
                    .unwrap_or_else(|e| panic!("locales/{tag}.arb: {key}: {e}"));
                (key.to_string(), message)
            })
            .collect()
    }

    /// Whether a translation with `have` of the `english` messages may ship:
    /// a half-translated screen reads worse than English
    /// (docs/adr/0003-localization.md).
    fn ships(have: usize, english: usize) -> bool {
        have * 10 >= english * 9
    }

    fn translations() -> Vec<String> {
        languages()
            .into_iter()
            .filter(|l| l != ENGLISH && l != PSEUDO)
            .collect()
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
        rust_files(&root().join("crates/canvas/src"), &mut files);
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
        let english = messages(ENGLISH, &file(ENGLISH));
        let used = used_keys();
        let missing: Vec<String> = used
            .iter()
            .filter(|(k, _)| !english.contains_key(*k))
            .map(|(k, f)| format!("{k} ({f})"))
            .collect();
        assert!(missing.is_empty(), "not in locales/en.arb: {missing:?}");
        let unused: Vec<&String> = english.keys().filter(|k| !used.contains_key(*k)).collect();
        assert!(
            unused.is_empty(),
            "in locales/en.arb but not used: {unused:?}"
        );
    }

    #[test]
    fn every_english_key_has_a_description_that_says_where_it_shows() {
        let entries = file(ENGLISH);
        let described: BTreeSet<&str> = entries
            .iter()
            .filter(|(_, about)| {
                about["description"]
                    .as_str()
                    .is_some_and(|d| !d.trim().is_empty())
            })
            .filter_map(|(key, _)| key.strip_prefix('@'))
            .collect();
        let bare: Vec<&str> = texts(&entries)
            .map(|(key, _)| key)
            .filter(|key| !described.contains(key))
            .collect();
        assert!(bare.is_empty(), "no \"@key\" with a description: {bare:?}");
    }

    #[test]
    fn no_file_has_a_key_twice() {
        let mut tags = translations();
        tags.push(ENGLISH.to_string());
        for tag in tags {
            let mut seen = BTreeSet::new();
            let twice: Vec<String> = file(&tag)
                .into_iter()
                .map(|(key, _)| key)
                .filter(|key| !seen.insert(key.clone()))
                .collect();
            assert!(twice.is_empty(), "locales/{tag}.arb: twice: {twice:?}");
        }
    }

    #[test]
    fn translations_take_the_english_arguments() {
        let english = messages(ENGLISH, &file(ENGLISH));
        for lang in translations() {
            for (key, m) in messages(&lang, &file(&lang)) {
                // A key removed from English stays in the translations until
                // POEditor's next export, and nothing looks it up.
                let Some(en) = english.get(&key) else {
                    continue;
                };
                assert_eq!(m.args(), en.args(), "locales/{lang}.arb: {key}'s arguments");
            }
        }
    }

    #[test]
    fn only_languages_that_are_nine_tenths_translated_ship() {
        assert!(ships(9, 10) && ships(713, 792));
        assert!(!ships(712, 792) && !ships(0, 1));
        let english = messages(ENGLISH, &file(ENGLISH)).len();
        for lang in translations() {
            let have = messages(&lang, &file(&lang)).len();
            assert!(
                ships(have, english),
                "locales/{lang}.arb has {have} of the {english} English messages. A language \
                 ships at 90%: take the file out until it is there."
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
    fn arguments_and_plurals_go_into_the_text() {
        let en = load(ENGLISH);
        let mut args = Args::new();
        args.set("count", 1);
        assert_eq!(
            format(&en.english, "picker-count-repositories", Some(&args)).as_deref(),
            Some("1 repository")
        );
        let mut args = Args::new();
        args.set("count", 3);
        assert_eq!(
            format(&en.english, "picker-count-repositories", Some(&args)).as_deref(),
            Some("3 repositories")
        );
    }

    #[test]
    fn a_region_takes_the_plural_rules_of_its_language() {
        for tag in ["en", "nl", "pt-BR", "zh-Hant", "ru"] {
            assert!(plural_rules(tag).is_some(), "{tag}");
        }
        assert!(plural_rules("not a tag").is_none());
    }

    #[test]
    fn an_empty_translation_is_left_to_english() {
        let entries =
            entries(r#"{"@@locale": "nl", "a": "", "b": "Taal", "@b": {"description": "x"}}"#)
                .unwrap();
        assert_eq!(texts(&entries).collect::<Vec<_>>(), [("b", "Taal")]);
    }
}
