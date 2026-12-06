//! One piece of interface text in ICU MessageFormat, the form the `.arb` files
//! in `locales/` hold (docs/adr/0004-arb-and-poeditor.md).
//!
//! Only what the interface uses is read: `{name}`, `{count, plural, one {…}
//! other {…}}` with `=0` and `#`, and `{kind, select, a {…} other {…}}`. A
//! number or date format is an error, so a translation that uses one fails the
//! tests instead of showing wrong text.
//!
//! An apostrophe is text, as in "don't". It only quotes when a `{`, a `}` or,
//! in a plural, a `#` follows it: `'{'` is a brace. `''` is one apostrophe
//! anywhere.

use std::borrow::Cow;
#[cfg(test)]
use std::collections::BTreeSet;

use intl_pluralrules::{PluralCategory, PluralRules};

/// Changes a message's own words and leaves its arguments alone.
pub(super) type Transform = fn(&str) -> Cow<'_, str>;

/// The `name = value` arguments of one `t!`.
#[derive(Default)]
pub struct Args<'a>(Vec<(&'static str, Arg<'a>)>);

impl<'a> Args<'a> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, name: &'static str, value: impl Into<Arg<'a>>) {
        self.0.push((name, value.into()));
    }

    fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.0.as_ref())
    }
}

/// An argument as the text it shows. A plural reads the number back from it.
pub struct Arg<'a>(Cow<'a, str>);

impl<'a> From<&'a str> for Arg<'a> {
    fn from(s: &'a str) -> Self {
        Arg(Cow::Borrowed(s))
    }
}

impl<'a> From<&'a String> for Arg<'a> {
    fn from(s: &'a String) -> Self {
        Arg(Cow::Borrowed(s))
    }
}

impl From<String> for Arg<'_> {
    fn from(s: String) -> Self {
        Arg(Cow::Owned(s))
    }
}

impl<'a> From<Cow<'a, str>> for Arg<'a> {
    fn from(s: Cow<'a, str>) -> Self {
        Arg(s)
    }
}

macro_rules! number_args {
    ($($t:ty),+) => {$(
        impl From<$t> for Arg<'_> {
            fn from(n: $t) -> Self {
                Arg(Cow::Owned(n.to_string()))
            }
        }
        impl From<&$t> for Arg<'_> {
            fn from(n: &$t) -> Self {
                Arg(Cow::Owned(n.to_string()))
            }
        }
    )+};
}
number_args!(
    i8, i16, i32, i64, i128, isize, u8, u16, u32, u64, u128, usize, f32, f64
);

#[derive(Debug, PartialEq)]
enum Part {
    Text(String),
    Arg(String),
    Plural {
        arg: String,
        cases: Vec<(Count, Vec<Part>)>,
        other: Vec<Part>,
    },
    Select {
        arg: String,
        cases: Vec<(String, Vec<Part>)>,
        other: Vec<Part>,
    },
}

/// What a plural's branch is for: `=0`, or a category such as `one` or `few`.
#[derive(Debug, PartialEq)]
enum Count {
    Exactly(f64),
    Category(PluralCategory),
}

#[derive(Debug, PartialEq)]
pub(super) struct Message(Vec<Part>);

impl Message {
    /// Reads `source`. The error says what is wrong, in words for whoever
    /// wrote the message.
    pub(super) fn parse(source: &str, transform: Option<Transform>) -> Result<Message, String> {
        let mut parser = Parser {
            src: source,
            at: 0,
            transform,
        };
        parser.pattern(false, None).map(Message)
    }

    /// The text with `args` in it. An argument the caller did not give shows
    /// as `{name}`, wrong but readable, and its name goes in `missing`.
    pub(super) fn format(
        &self,
        args: Option<&Args>,
        rules: Option<&PluralRules>,
        missing: &mut Vec<String>,
    ) -> String {
        let mut out = String::new();
        write(&self.0, args, rules, &mut out, missing);
        out
    }

    /// The names of the arguments the message reads, in every branch.
    #[cfg(test)]
    pub(super) fn args(&self) -> BTreeSet<String> {
        fn collect(parts: &[Part], out: &mut BTreeSet<String>) {
            for part in parts {
                match part {
                    Part::Text(_) => {}
                    Part::Arg(name) => {
                        out.insert(name.clone());
                    }
                    Part::Plural { arg, cases, other } => {
                        out.insert(arg.clone());
                        cases.iter().for_each(|(_, p)| collect(p, out));
                        collect(other, out);
                    }
                    Part::Select { arg, cases, other } => {
                        out.insert(arg.clone());
                        cases.iter().for_each(|(_, p)| collect(p, out));
                        collect(other, out);
                    }
                }
            }
        }
        let mut out = BTreeSet::new();
        collect(&self.0, &mut out);
        out
    }
}

/// The value of `name`, noting it in `missing` when the caller gave none.
fn value<'a>(args: Option<&'a Args>, name: &str, missing: &mut Vec<String>) -> Option<&'a str> {
    let found = args.and_then(|a| a.get(name));
    if found.is_none() && !missing.iter().any(|m| m == name) {
        missing.push(name.to_string());
    }
    found
}

fn write(
    parts: &[Part],
    args: Option<&Args>,
    rules: Option<&PluralRules>,
    out: &mut String,
    missing: &mut Vec<String>,
) {
    for part in parts {
        match part {
            Part::Text(text) => out.push_str(text),
            Part::Arg(name) => match value(args, name, missing) {
                Some(v) => out.push_str(v),
                None => {
                    out.push('{');
                    out.push_str(name);
                    out.push('}');
                }
            },
            Part::Plural { arg, cases, other } => {
                let branch = value(args, arg, missing).and_then(|v| {
                    let number = v.parse::<f64>().ok();
                    let category = rules.and_then(|r| r.select(v).ok());
                    // `=1` wins over `one`, as ICU has it.
                    cases
                        .iter()
                        .find(|(c, _)| matches!(c, Count::Exactly(n) if Some(*n) == number))
                        .or_else(|| {
                            cases.iter().find(
                                |(c, _)| matches!(c, Count::Category(k) if Some(k) == category.as_ref()),
                            )
                        })
                });
                let parts = branch.map_or(other, |(_, parts)| parts);
                write(parts, args, rules, out, missing);
            }
            Part::Select { arg, cases, other } => {
                let branch = value(args, arg, missing)
                    .and_then(|v| cases.iter().find(|(label, _)| label == v));
                let parts = branch.map_or(other, |(_, parts)| parts);
                write(parts, args, rules, out, missing);
            }
        }
    }
}

struct Parser<'s> {
    src: &'s str,
    at: usize,
    transform: Option<Transform>,
}

impl<'s> Parser<'s> {
    fn peek(&self) -> Option<char> {
        self.src[self.at..].chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += c.len_utf8();
        Some(c)
    }

    fn eat(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        if found {
            self.at += c.len_utf8();
        }
        found
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.bump();
        }
    }

    /// A name, a keyword or a branch's label: up to a space, a comma or a brace.
    fn word(&mut self) -> &'s str {
        let start = self.at;
        while self
            .peek()
            .is_some_and(|c| !c.is_whitespace() && !matches!(c, ',' | '{' | '}'))
        {
            self.bump();
        }
        &self.src[start..self.at]
    }

    fn text(&self, text: &mut String, parts: &mut Vec<Part>) {
        if text.is_empty() {
            return;
        }
        let text = std::mem::take(text);
        parts.push(Part::Text(match self.transform {
            Some(transform) => transform(&text).into_owned(),
            None => text,
        }));
    }

    /// Text and arguments to the end, or in a branch to the `}` that closes
    /// it. `plural` is the argument a `#` stands for.
    fn pattern(&mut self, branch: bool, plural: Option<&'s str>) -> Result<Vec<Part>, String> {
        let mut parts = Vec::new();
        let mut text = String::new();
        loop {
            match self.peek() {
                None if branch => return Err("a `{` is never closed".into()),
                None => break,
                Some('}') if branch => break,
                Some('}') => return Err("a `}` has no `{` before it".into()),
                Some('{') => {
                    self.text(&mut text, &mut parts);
                    parts.push(self.argument(plural)?);
                }
                Some('#') if plural.is_some() => {
                    self.bump();
                    self.text(&mut text, &mut parts);
                    parts.push(Part::Arg(plural.unwrap_or_default().to_string()));
                }
                Some('\'') => {
                    self.bump();
                    self.apostrophe(&mut text, plural.is_some());
                }
                Some(c) => {
                    self.bump();
                    text.push(c);
                }
            }
        }
        self.text(&mut text, &mut parts);
        Ok(parts)
    }

    /// What follows an apostrophe: see the top of the file.
    fn apostrophe(&mut self, text: &mut String, plural: bool) {
        match self.peek() {
            Some('\'') => {
                self.bump();
                text.push('\'');
            }
            Some(c) if matches!(c, '{' | '}') || (c == '#' && plural) => {
                while let Some(c) = self.bump() {
                    match c {
                        '\'' if self.eat('\'') => text.push('\''),
                        '\'' => break,
                        c => text.push(c),
                    }
                }
            }
            _ => text.push('\''),
        }
    }

    /// `{name}`, `{name, plural, …}` or `{name, select, …}`, from its `{`.
    fn argument(&mut self, plural: Option<&'s str>) -> Result<Part, String> {
        self.bump();
        self.skip_space();
        let name = self.word();
        let named = name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_');
        if !named {
            return Err(format!(
                "`{{{name}` is not an argument's name; write a brace that is text as `'{{'`"
            ));
        }
        self.skip_space();
        if self.eat('}') {
            return Ok(Part::Arg(name.to_string()));
        }
        if !self.eat(',') {
            return Err(format!("`{{{name}` is never closed"));
        }
        self.skip_space();
        let kind = self.word();
        if !matches!(kind, "plural" | "select") {
            return Err(format!(
                "`{{{name}, {kind}}}`: only `plural` and `select` are read"
            ));
        }
        self.skip_space();
        if !self.eat(',') {
            return Err(format!("`{{{name}, {kind}}}` has no branches"));
        }
        let inner = if kind == "plural" { Some(name) } else { plural };
        let mut branches = Vec::new();
        let mut other = None;
        loop {
            self.skip_space();
            if self.eat('}') {
                break;
            }
            let label = self.word();
            self.skip_space();
            if label.is_empty() || !self.eat('{') {
                return Err(format!(
                    "`{{{name}, {kind}}}`: each branch is a label and its text in braces"
                ));
            }
            let parts = self.pattern(true, inner)?;
            self.bump();
            if label == "other" {
                other = Some(parts);
            } else {
                branches.push((label, parts));
            }
        }
        let Some(other) = other else {
            return Err(format!("`{{{name}, {kind}}}` has no `other` branch"));
        };
        let arg = name.to_string();
        if kind == "select" {
            let cases = branches
                .into_iter()
                .map(|(label, parts)| (label.to_string(), parts))
                .collect();
            return Ok(Part::Select { arg, cases, other });
        }
        let mut cases = Vec::new();
        for (label, parts) in branches {
            let count = match label {
                "zero" => Count::Category(PluralCategory::ZERO),
                "one" => Count::Category(PluralCategory::ONE),
                "two" => Count::Category(PluralCategory::TWO),
                "few" => Count::Category(PluralCategory::FEW),
                "many" => Count::Category(PluralCategory::MANY),
                exact => match exact.strip_prefix('=').and_then(|n| n.parse().ok()) {
                    Some(n) => Count::Exactly(n),
                    None => {
                        return Err(format!(
                            "`{{{name}, plural}}`: `{label}` is not `=0`, `zero`, `one`, `two`, \
                             `few`, `many` or `other`"
                        ));
                    }
                },
            };
            cases.push((count, parts));
        }
        Ok(Part::Plural { arg, cases, other })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use intl_pluralrules::PluralRuleType;

    fn rules(tag: &str) -> PluralRules {
        let id: unic_langid::LanguageIdentifier = tag.parse().unwrap();
        PluralRules::create(id, PluralRuleType::CARDINAL).unwrap()
    }

    /// `source` in `tag`'s plural rules, with `args` as `name = value` pairs.
    fn show(tag: &str, source: &str, args: &[(&'static str, &str)]) -> String {
        let mut given = Args::new();
        for (name, value) in args {
            given.set(name, *value);
        }
        let mut missing = Vec::new();
        Message::parse(source, None)
            .unwrap()
            .format(Some(&given), Some(&rules(tag)), &mut missing)
    }

    #[test]
    fn arguments_go_into_the_text() {
        assert_eq!(show("en", "Hello", &[]), "Hello");
        assert_eq!(
            show(
                "en",
                "{ found } of {total} found",
                &[("found", "2"), ("total", "5")]
            ),
            "2 of 5 found"
        );
        let mut args = Args::new();
        args.set("count", 3_usize);
        args.set("name", String::from("main"));
        let mut missing = Vec::new();
        let message = Message::parse("{count} open on {name}", None).unwrap();
        assert_eq!(
            message.format(Some(&args), None, &mut missing),
            "3 open on main"
        );
        assert!(missing.is_empty());
    }

    #[test]
    fn a_missing_argument_shows_as_its_name() {
        let message = Message::parse(
            "{count, plural, one {# day} other {# days}} on {branch}",
            None,
        )
        .unwrap();
        let mut missing = Vec::new();
        assert_eq!(
            message.format(None, Some(&rules("en")), &mut missing),
            "{count} days on {branch}"
        );
        assert_eq!(missing, ["count", "branch"]);
    }

    #[test]
    fn a_plural_picks_the_branch_of_the_language() {
        let en = "{count, plural, one {{count} session} other {{count} sessions}}";
        assert_eq!(show("en", en, &[("count", "1")]), "1 session");
        assert_eq!(show("en", en, &[("count", "0")]), "0 sessions");
        assert_eq!(show("en", en, &[("count", "12")]), "12 sessions");
        let ru = "{count, plural, one {# сессия} few {# сессии} many {# сессий} other {# сессии}}";
        assert_eq!(show("ru", ru, &[("count", "1")]), "1 сессия");
        assert_eq!(show("ru", ru, &[("count", "3")]), "3 сессии");
        assert_eq!(show("ru", ru, &[("count", "5")]), "5 сессий");
        assert_eq!(show("ru", ru, &[("count", "21")]), "21 сессия");
        // Japanese has one form: every number takes `other`.
        let ja = "{count, plural, other {#件}}";
        assert_eq!(show("ja", ja, &[("count", "1")]), "1件");
    }

    #[test]
    fn an_exact_number_wins_over_its_category() {
        let source = "{count, plural, =0 {None} =1 {Just one} one {# thing} other {# things}}";
        assert_eq!(show("en", source, &[("count", "0")]), "None");
        assert_eq!(show("en", source, &[("count", "1")]), "Just one");
        assert_eq!(show("en", source, &[("count", "4")]), "4 things");
    }

    #[test]
    fn a_plural_without_rules_or_a_number_takes_other() {
        let message = Message::parse("{count, plural, one {one} other {other}}", None).unwrap();
        let mut args = Args::new();
        args.set("count", 1);
        assert_eq!(message.format(Some(&args), None, &mut Vec::new()), "other");
        assert_eq!(
            show(
                "en",
                "{count, plural, one {one} other {other}}",
                &[("count", "many")]
            ),
            "other"
        );
    }

    #[test]
    fn a_select_picks_by_the_text() {
        let source = "Deletes it.{remote, select, yes { The server's copy too.} other {}}";
        assert_eq!(
            show("en", source, &[("remote", "yes")]),
            "Deletes it. The server's copy too."
        );
        assert_eq!(show("en", source, &[("remote", "no")]), "Deletes it.");
    }

    #[test]
    fn branches_nest() {
        let source = "{kind, select, pull {{count, plural, one {# pull request} other {# pull \
                      requests}}} other {{count} of {kind}}}";
        assert_eq!(
            show("en", source, &[("kind", "pull"), ("count", "1")]),
            "1 pull request"
        );
        assert_eq!(
            show("en", source, &[("kind", "issue"), ("count", "2")]),
            "2 of issue"
        );
    }

    #[test]
    fn an_apostrophe_is_text_unless_it_quotes_a_brace() {
        assert_eq!(show("en", "Don't", &[]), "Don't");
        assert_eq!(
            show("en", "{name}'s approval", &[("name", "Ana")]),
            "Ana's approval"
        );
        assert_eq!(show("en", "It''s", &[]), "It's");
        assert_eq!(show("en", "''{name}''", &[("name", "x")]), "'x'");
        assert_eq!(show("en", "Type '{' or '}'", &[]), "Type { or }");
        assert_eq!(
            show("en", "'{name}' stays", &[("name", "x")]),
            "{name} stays"
        );
        assert_eq!(show("en", "'{it''s}'", &[]), "{it's}");
    }

    #[test]
    fn a_hash_is_the_number_only_in_a_plural() {
        assert_eq!(
            show("en", "Merged #{number}", &[("number", "12")]),
            "Merged #12"
        );
        assert_eq!(
            show(
                "en",
                "{count, plural, one {'#'# is open} other {# open, the first is '#'{first}}}",
                &[("count", "2"), ("first", "7")]
            ),
            "2 open, the first is #7"
        );
    }

    #[test]
    fn the_transform_changes_words_and_not_arguments() {
        fn upper(s: &str) -> Cow<'_, str> {
            Cow::Owned(s.to_uppercase())
        }
        let message = Message::parse(
            "{count, plural, one {# day} other {# days}} on {branch}",
            Some(upper),
        )
        .unwrap();
        let mut args = Args::new();
        args.set("count", 2);
        args.set("branch", "main");
        assert_eq!(
            message.format(Some(&args), Some(&rules("en")), &mut Vec::new()),
            "2 DAYS ON main"
        );
    }

    #[test]
    fn it_lists_the_arguments_of_every_branch() {
        let message = Message::parse(
            "{count, plural, one {{found} of #} other {{total} in {kind, select, a {{x}} other {}}}}",
            None,
        )
        .unwrap();
        let names: Vec<String> = message.args().into_iter().collect();
        assert_eq!(names, ["count", "found", "kind", "total", "x"]);
    }

    #[test]
    fn what_it_does_not_read_is_an_error() {
        for bad in [
            "{count",
            "{count, plural, one {# day}",
            "{count, plural, one {# day}}",
            "{count, plural, lots {# days} other {#}}",
            "{count, plural, offset:1 one {# day} other {# days}}",
            "{kind, select, a {A}}",
            "{count, number}",
            "{when, date, short}",
            "{ }",
            "{two words}",
            "{$count}",
            "a } b",
            "{count, plural}",
            "{count, plural, one other {x}}",
        ] {
            assert!(Message::parse(bad, None).is_err(), "{bad}");
        }
    }
}
