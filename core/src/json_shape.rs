//! The shape of what a command prints with `--json`, for the tests that keep it: people's
//! scripts and agents read these fields, and `docs/compatibility.md` promises that none is
//! renamed or removed within a major version. A test gives samples of the output; the
//! fields and types in them must be the command's table in `docs/json-output.md`.
//!
//! Only tests use this. It is not behind `cfg(test)` because the app's tests need it too,
//! and they see this crate as it is built for the app.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read as _, Seek as _, Write as _};
use std::path::Path;

use serde_json::Value;

const DOC: &str = "docs/json-output.md";

/// What the samples say of one field.
#[derive(Default)]
struct Field {
    types: BTreeSet<Type>,
    words: BTreeSet<String>,
    /// How many times it was there, and how many of those as an object.
    seen: usize,
    objects: usize,
}

/// In the order a table names them.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Type {
    Any,
    String,
    Integer,
    Number,
    Boolean,
    List,
    Object,
    Null,
}

/// The output of one command.
pub struct Shape {
    command: &'static str,
    samples: Vec<Value>,
    words: Vec<&'static str>,
    any: Vec<&'static str>,
}

impl Shape {
    /// `command` as a person types it, `--json` included. The samples together must fill
    /// every field: one that is null or an empty list in all of them has no type to keep.
    pub fn new(command: &'static str, samples: impl IntoIterator<Item = Value>) -> Self {
        Self {
            command,
            samples: samples.into_iter().collect(),
            words: Vec::new(),
            any: Vec::new(),
        }
    }

    /// Fields with a fixed set of words, such as a status, which are kept too.
    pub fn words(mut self, fields: &[&'static str]) -> Self {
        self.words.extend(fields);
        self
    }

    /// Fields that hold whatever someone else put there, so nothing in them is promised.
    pub fn any(mut self, fields: &[&'static str]) -> Self {
        self.any.extend(fields);
        self
    }

    /// Fails unless the command's table in the docs has exactly these fields. With
    /// `ARAKUN_BLESS=1` it writes the table, but never takes a field away.
    pub fn check(self) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(DOC);
        let bless = crate::env_flag::on("ARAKUN_BLESS");
        let mut file = std::fs::File::options()
            .read(true)
            .write(bless)
            .open(&path)
            .unwrap();
        if bless {
            // The tests of the other commands write the same file at the same time.
            file.lock().unwrap();
        }
        let mut doc = String::new();
        file.read_to_string(&mut doc).unwrap();
        // A Windows checkout has CRLF (Git's core.autocrlf); the tables are LF.
        let doc = doc.replace("\r\n", "\n");
        match self.against(&doc, bless) {
            Ok(None) => {}
            Ok(Some(new)) => {
                file.set_len(0).unwrap();
                file.rewind().unwrap();
                file.write_all(new.as_bytes()).unwrap();
            }
            Err(why) => panic!("{why}"),
        }
    }

    /// Why `doc` does not have the shape, or, with `bless`, the page that does.
    fn against(&self, doc: &str, bless: bool) -> Result<Option<String>, String> {
        let command = self.command;
        let begin = format!("<!-- json: {command}; begin -->\n");
        let end = format!("<!-- json: {command}; end -->\n");
        let part = doc.find(&begin).and_then(|at| {
            let start = at + begin.len();
            Some(start..start + doc[start..].find(&end)?)
        });
        let Some(part) = part else {
            return Err(format!(
                "{DOC} has no place for `{command}`: give it a heading, with {} and {} below it",
                begin.trim_end(),
                end.trim_end()
            ));
        };
        let new = self.table()?;
        let old = &doc[part.clone()];
        if old == new {
            return Ok(None);
        }
        let lost = lost(old, &new);
        if !lost.is_empty() {
            return Err(format!(
                "`{command}` no longer prints these as {DOC} says: {}. Scripts read them, and \
                 docs/compatibility.md keeps them for the whole major version: bring them back, \
                 and add what is new beside them. Only when a new major may drop them, or the \
                 table was wrong, delete their rows by hand and write the table again",
                lost.join(", ")
            ));
        }
        if bless {
            return Ok(Some(format!(
                "{}{new}{}",
                &doc[..part.start],
                &doc[part.end..]
            )));
        }
        Err(format!(
            "`{command}` prints more than {DOC} says; run this test again with ARAKUN_BLESS=1 \
             to write its table"
        ))
    }

    /// What goes between the command's markers.
    fn table(&self) -> Result<String, String> {
        let mut fields = BTreeMap::new();
        for sample in &self.samples {
            self.read(String::new(), sample, &mut fields);
        }
        for path in self.words.iter().chain(&self.any) {
            if !fields.contains_key(*path) {
                return Err(format!(
                    "the samples of `{}` have no `{path}`",
                    self.command
                ));
            }
        }
        let root = fields.remove("").unwrap_or_default();
        let empty = |path: &str, f: &Field| {
            f.types.iter().all(|t| *t == Type::Null)
                || f.types.contains(&Type::List) && !fields.contains_key(&format!("{path}[]"))
        };
        let unfilled = std::iter::once(("", &root))
            .chain(fields.iter().map(|(path, f)| (path.as_str(), f)))
            .find(|(path, f)| empty(path, f));
        if let Some((path, _)) = unfilled {
            let what = match path {
                "" => "the output".to_string(),
                path => format!("`{path}`"),
            };
            return Err(format!(
                "{what} is empty in all samples of `{}`: fill it in one of them, so its type \
                 is kept",
                self.command
            ));
        }
        let what = if root.types.contains(&Type::List) {
            "A list"
        } else {
            "An object"
        };
        let mut out = format!("\n{what}:\n\n| Field | Type |\n| -- | -- |\n");
        for (path, field) in &fields {
            // An item of a list is always there; a field is when its object is.
            let parent = path.rsplit_once('.').map_or("", |(parent, _)| parent);
            let parents = match parent {
                "" => &root,
                parent => &fields[parent],
            };
            let missing = !path.ends_with("[]") && field.seen < parents.objects;
            out.push_str(&format!(
                "| `{path}` | {}{} |\n",
                field.cell(),
                if missing { "; not always there" } else { "" }
            ));
        }
        out.push('\n');
        Ok(out)
    }

    fn read(&self, path: String, value: &Value, fields: &mut BTreeMap<String, Field>) {
        let field = fields.entry(path.clone()).or_default();
        field.seen += 1;
        if self.any.contains(&path.as_str()) {
            field.types.insert(Type::Any);
            return;
        }
        field.types.insert(match value {
            Value::Null => Type::Null,
            Value::Bool(_) => Type::Boolean,
            Value::Number(n) if n.is_f64() => Type::Number,
            Value::Number(_) => Type::Integer,
            Value::String(word) => {
                if self.words.contains(&path.as_str()) {
                    field.words.insert(word.clone());
                }
                Type::String
            }
            Value::Array(_) => Type::List,
            Value::Object(_) => {
                field.objects += 1;
                Type::Object
            }
        });
        match value {
            Value::Array(items) => {
                for item in items {
                    self.read(format!("{path}[]"), item, fields);
                }
            }
            Value::Object(map) => {
                for (name, value) in map {
                    let path = match path.as_str() {
                        "" => name.clone(),
                        path => format!("{path}.{name}"),
                    };
                    self.read(path, value, fields);
                }
            }
            _ => {}
        }
    }
}

impl Field {
    /// `string`, `integer or null`, or its words: `` `ok`, `fail` or null ``.
    fn cell(&self) -> String {
        let types = self.types.iter().filter_map(|t| {
            Some(match t {
                Type::Any => "anything".to_string(),
                Type::String if self.words.is_empty() => "string".into(),
                Type::String => {
                    let words: Vec<String> = self.words.iter().map(|w| format!("`{w}`")).collect();
                    words.join(", ")
                }
                Type::Integer if self.types.contains(&Type::Number) => return None,
                Type::Integer => "integer".into(),
                Type::Number => "number".into(),
                Type::Boolean => "boolean".into(),
                Type::List => "list".into(),
                Type::Object => "object".into(),
                Type::Null => "null".into(),
            })
        });
        types.collect::<Vec<_>>().join(" or ")
    }
}

/// The fields of the table `old` that `new` does not have as they were. More words for a
/// field are fine: `docs/compatibility.md` says a status may get new values.
fn lost(old: &str, new: &str) -> Vec<String> {
    let new: BTreeMap<&str, &str> = rows(new).collect();
    let words = |cell: &str| -> BTreeSet<String> {
        cell.split('`')
            .skip(1)
            .step_by(2)
            .map(str::to_string)
            .collect()
    };
    let rest = |cell: &str| cell.rsplit('`').next().map(str::to_string);
    let kept = |path: &str, was: &str| {
        new.get(path)
            .is_some_and(|is| words(was).is_subset(&words(is)) && rest(was) == rest(is))
    };
    rows(old)
        .filter(|(path, was)| !kept(path, was))
        .map(|(path, was)| match new.get(path) {
            Some(is) => format!("`{path}` ({was}; now {is})"),
            None => format!("`{path}` ({was})"),
        })
        .collect()
}

/// Each field of a table and what it says of it.
fn rows(table: &str) -> impl Iterator<Item = (&str, &str)> {
    table.lines().filter_map(|line| {
        line.strip_prefix("| `")?
            .strip_suffix(" |")?
            .split_once("` | ")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const COMMAND: &str = "arakun checks --json";

    fn shape(samples: impl IntoIterator<Item = Value>) -> Shape {
        Shape::new(COMMAND, samples)
    }

    fn page(rows: &str) -> String {
        format!(
            "# Page\n\n<!-- json: {COMMAND}; begin -->\n\nAn object:\n\n\
             | Field | Type |\n| -- | -- |\n{rows}\n<!-- json: {COMMAND}; end -->\n\nMore.\n"
        )
    }

    fn sample(status: &str) -> Value {
        json!({"ok": true, "checks": [
            {"name": "git", "status": status, "ms": 3, "fix": null},
            {"name": "gh", "status": "fail", "ms": 4, "fix": "brew install gh", "load": 0.5},
        ]})
    }

    const ROWS: &str = "\
| `checks` | list |
| `checks[]` | object |
| `checks[].fix` | string or null |
| `checks[].load` | number; not always there |
| `checks[].ms` | integer |
| `checks[].name` | string |
| `checks[].status` | `fail`, `ok` |
| `ok` | boolean |
";

    fn checks(status: &str) -> Shape {
        shape([sample(status)]).words(&["checks[].status"])
    }

    #[test]
    fn a_table_has_every_field_with_its_type() {
        assert_eq!(checks("ok").against(&page(ROWS), false), Ok(None));
        assert_eq!(checks("ok").against(&page(""), true), Ok(Some(page(ROWS))));
    }

    #[test]
    fn a_renamed_field_fails_and_cannot_be_blessed() {
        let mut renamed = sample("ok");
        let checks = renamed["checks"].as_array_mut().unwrap();
        for c in checks {
            let c = c.as_object_mut().unwrap();
            let name = c.remove("name").unwrap();
            c.insert("title".into(), name);
        }
        for bless in [false, true] {
            let why = shape([renamed.clone()])
                .words(&["checks[].status"])
                .against(&page(ROWS), bless)
                .unwrap_err();
            assert!(why.contains(COMMAND), "{why}");
            assert!(why.contains("`checks[].name`"), "{why}");
            assert!(why.contains("compatibility.md"), "{why}");
        }
    }

    #[test]
    fn a_changed_type_or_a_lost_word_cannot_be_blessed() {
        let mut text = sample("ok");
        text["ok"] = json!("yes");
        let why = shape([text])
            .words(&["checks[].status"])
            .against(&page(ROWS), true)
            .unwrap_err();
        assert!(why.contains("`ok`"), "{why}");
        let why = checks("fine").against(&page(ROWS), true).unwrap_err();
        assert!(why.contains("`checks[].status`"), "{why}");
        // What was always there may not go missing.
        let mut missing = sample("ok");
        missing["checks"][0].as_object_mut().unwrap().remove("ms");
        let why = shape([missing])
            .words(&["checks[].status"])
            .against(&page(ROWS), true)
            .unwrap_err();
        assert!(why.contains("`checks[].ms`"), "{why}");
    }

    #[test]
    fn a_new_field_or_word_only_asks_for_a_bless() {
        let mut more = sample("ok");
        more["at"] = json!(1);
        let shape = || shape([more.clone(), sample("warn")]).words(&["checks[].status"]);
        let why = shape().against(&page(ROWS), false).unwrap_err();
        assert!(why.contains("ARAKUN_BLESS=1"), "{why}");
        assert!(!why.contains("compatibility.md"), "{why}");
        let blessed = shape().against(&page(ROWS), true).unwrap().unwrap();
        assert!(blessed.contains("| `at` | integer; not always there |\n"));
        assert!(blessed.contains("| `checks[].status` | `fail`, `ok`, `warn` |\n"));
        assert!(blessed.ends_with("end -->\n\nMore.\n"));
    }

    #[test]
    fn a_list_and_what_others_put_in_it() {
        let list = shape([json!([{"args": {"a": 1}}, {"args": [2]}])]).any(&["[].args"]);
        let page = list.against(&page(""), true).unwrap().unwrap();
        assert!(page.contains("\nA list:\n"), "{page}");
        assert!(page.contains("| `[]` | object |\n| `[].args` | anything |\n"));
    }

    #[test]
    fn a_field_the_samples_never_fill_is_refused() {
        for (sample, field) in [
            (json!({"a": null}), "`a`"),
            (json!({"a": {"b": []}}), "`a.b`"),
            (json!([]), "the output"),
        ] {
            let why = shape([sample]).against(&page(""), true).unwrap_err();
            assert!(why.contains(field), "{why}");
            assert!(why.contains("samples"), "{why}");
        }
        let why = shape([json!({"a": 1})])
            .words(&["b"])
            .against(&page(""), true);
        assert!(why.unwrap_err().contains("`b`"));
    }

    #[test]
    fn a_command_without_a_place_in_the_page_is_named() {
        let why = checks("ok").against("# Page\n", true).unwrap_err();
        assert!(why.contains(&format!("<!-- json: {COMMAND}; begin -->")));
    }

    /// The commands whose help names `--json`, without their arguments.
    fn commands() -> Vec<String> {
        let vcs = crate::vcs::cli::USAGE.lines().map(str::to_string);
        let server = crate::server::HELP.replace("{name}", "arakun server");
        let usages = crate::cli::COMMANDS
            .iter()
            .map(|c| format!("arakun {}", c.usage))
            .chain(vcs)
            .chain(server.lines().map(str::to_string).collect::<Vec<_>>());
        usages
            .filter(|usage| usage.contains("[--json]"))
            .map(|usage| {
                let words = usage.split_whitespace().skip_while(|w| *w != "arakun");
                let name = words.take_while(|w| !w.starts_with(['<', '[', '-']));
                name.collect::<Vec<_>>().join(" ")
            })
            .collect()
    }

    /// A new `--json` needs a test of its shape too: `Shape::check` in the file that
    /// prints it, or, where it prints what another command does, a sentence on the page.
    #[test]
    fn the_page_has_every_command_that_prints_json() {
        let commands = commands();
        assert!(commands.len() > 15, "{commands:?}");
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(DOC);
        let doc = std::fs::read_to_string(path).unwrap();
        for command in commands {
            let shown = format!("`{command} --json`");
            assert!(doc.contains(&shown), "{DOC} says nothing of {shown}");
        }
    }
}
