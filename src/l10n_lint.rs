//! Keeps new interface text translatable: a test that reads the sources and
//! fails on English prose written inline instead of through `t!`
//! (core/src/l10n.rs, docs/adr/0003-localization.md).
//!
//! A string literal counts when it is prose: a space between words, once its
//! `{placeholders}` are left out. So a key, a path, a flag or a format such as
//! `"{} {}"` passes. What stays English is skipped: comments, attributes, tests,
//! the files in `EXEMPT`, and literals inside the calls in `ENGLISH_MACROS` and
//! `ENGLISH_CALLS` (logs, CLI output, panics, errors, process arguments, and
//! matching on what other tools print). A literal that stays English for
//! another reason says why in an `// l10n: …` comment on its line or the line
//! above.
//!
//! The app had thousands of such literals when this lint came in.
//! `l10n_baseline.txt` counts them per file. A file may not get more, and when
//! one gets fewer, the test asks for the lower count: `ARAKUN_BLESS=1 cargo test
//! --no-default-features --features extras --bin arakun l10n_lint` writes it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::a11y_lint::{blank, sources};

const BASELINE: &str = "src/l10n_baseline.txt";

/// Files and folders (ending in `/`) whose strings are not the interface:
/// prompts and requests to an agent or a service, the CLI, and the lints.
const EXEMPT: &[&str] = &[
    "src/a11y_lint.rs",
    "src/design_lint.rs",
    "src/l10n_lint.rs",
    "src/secrets_lint.rs",
    "src/words_lint.rs",
    // The command line, which stays English.
    "core/src/cli.rs",
    "src/control.rs",
    "src/artifacts/cli.rs",
    "src/canvas/cli.rs",
    "src/canvas/cli/",
    "src/dev.rs",
    "src/doctor.rs",
    // Prompts to agents, and what every agent is told about the app.
    "core/src/agent/knobs.rs",
    "core/src/agent/launch.rs",
    "core/src/github/prompts.rs",
    "core/src/linear/prompt.rs",
    "src/github/pr/prompts.rs",
    // Other agents' protocols and other apps' hooks, in their words.
    "core/src/agent/native.rs",
    "core/src/agent/rpc.rs",
    "core/src/agent/workers_ai.rs",
    "src/island_host/external.rs",
    // Patterns that find secrets.
    "core/src/secrets.rs",
    // The windowless server: its text goes to the terminal and to phones.
    "core/src/server/daemon.rs",
    "core/src/server/daemon/",
];

/// Macros whose text stays English: `t!` itself, logs, CLI output, panics,
/// errors, and JSON for a service.
const ENGLISH_MACROS: &[&str] = &[
    "t",
    "eprintln",
    "eprint",
    "println",
    "print",
    "trace",
    "debug",
    "info",
    "warn",
    "error",
    "log",
    "panic",
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "unreachable",
    "todo",
    "unimplemented",
    "anyhow",
    "bail",
    "ensure",
    "json",
    "include_str",
    "compile_error",
];

/// Methods and functions whose string arguments stay English: panic and
/// error messages, process arguments, and matching on what another tool wrote.
const ENGLISH_CALLS: &[&str] = &[
    "expect",
    "expect_err",
    "context",
    "with_context",
    "arg",
    "args",
    "env",
    "contains",
    "starts_with",
    "ends_with",
    "strip_prefix",
    "strip_suffix",
    "find",
    "rfind",
    "split",
    "split_once",
    "rsplit_once",
    "replace",
    "matches",
    "trim_start_matches",
    "trim_end_matches",
];

/// Whether a literal's text is prose: two words that start with a letter,
/// leaving out `{placeholders}` and escapes, so `--no-verify -m` is not.
fn is_prose(raw: &str) -> bool {
    let mut text = String::new();
    let mut chars = raw.chars().peekable();
    let mut depth = 0;
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                text.push('{');
            }
            '}' if depth == 0 && chars.peek() == Some(&'}') => {
                chars.next();
                text.push('}');
            }
            '{' => depth += 1,
            '}' if depth > 0 => {
                depth -= 1;
                text.push('_');
            }
            _ if depth > 0 => {}
            // `\n`, `\t`, `\"` and a line continuation: a space will do.
            '\\' => {
                chars.next();
                text.push(' ');
            }
            _ => text.push(c),
        }
    }
    text.split_whitespace()
        .filter(|w| {
            w.trim_start_matches(['(', '[', '"', '\'', '“', '‘', '¿', '¡'])
                .starts_with(char::is_alphabetic)
        })
        .count()
        >= 2
}

fn ident(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// The identifier that ends at `at`, after any spaces.
fn word_before(code: &[u8], mut at: usize) -> &str {
    while at > 0 && code[at - 1].is_ascii_whitespace() {
        at -= 1;
    }
    let end = at;
    while at > 0 && ident(code[at - 1]) {
        at -= 1;
    }
    std::str::from_utf8(&code[at..end]).unwrap_or("")
}

/// Whether the literal that opens at `at` stays English because of where it
/// is: in an attribute, or in an argument to a call that keeps English. Looks
/// outwards through the brackets around it up to the block it is in.
fn english_by_place(code: &[u8], at: usize) -> bool {
    let mut depth = 0i32;
    let mut i = at;
    while i > 0 {
        i -= 1;
        match code[i] {
            b')' | b']' | b'}' => depth += 1,
            b'(' | b'[' if depth > 0 => depth -= 1,
            b'{' if depth > 0 => depth -= 1,
            b'(' => {
                let bang = i > 0 && code[i - 1] == b'!';
                let name = word_before(code, if bang { i - 1 } else { i });
                if bang && ENGLISH_MACROS.contains(&name) {
                    return true;
                }
                if !bang && ENGLISH_CALLS.contains(&name) {
                    return true;
                }
            }
            b'[' => {
                let mut j = i;
                while j > 0 && matches!(code[j - 1], b' ' | b'!') {
                    j -= 1;
                }
                if j > 0 && code[j - 1] == b'#' {
                    return true;
                }
            }
            // The block the literal is in: what is outside is another statement.
            b'{' => return false,
            b';' if depth == 0 => return false,
            _ => {}
        }
    }
    false
}

/// Byte ranges of code that only the tests build: an item after `#[test]` or
/// `#[cfg(test)]`, to its closing brace or semicolon.
fn test_items(code: &[u8]) -> Vec<(usize, usize)> {
    let text = String::from_utf8_lossy(code);
    let mut out = Vec::new();
    for attr in ["#[cfg(test)]", "#[test]"] {
        for (start, _) in text.match_indices(attr) {
            let mut i = start + attr.len();
            let mut depth = 0;
            while i < code.len() {
                match code[i] {
                    b';' if depth == 0 => break,
                    b'{' => depth += 1,
                    b'}' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            out.push((start, i));
        }
    }
    out
}

/// The interface literals in a file: their line and text.
fn inline_text(text: &str) -> Vec<(usize, String)> {
    let code = blank(text);
    let tests = test_items(&code);
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < code.len() {
        if code[i] != b'"' {
            i += 1;
            continue;
        }
        // `blank` keeps a literal's quotes and blanks what is between them.
        let open = i;
        let Some(len) = code[open + 1..].iter().position(|&c| c == b'"') else {
            break;
        };
        let close = open + 1 + len;
        i = close + 1;
        let raw = &text[open + 1..close];
        if !is_prose(raw)
            || tests.iter().any(|&(a, b)| (a..b).contains(&open))
            || english_by_place(&code, open)
        {
            continue;
        }
        let line = text[..open].matches('\n').count();
        let noted = |n: usize| lines.get(n).is_some_and(|l| l.contains("// l10n:"));
        if noted(line) || (line > 0 && noted(line - 1)) {
            continue;
        }
        out.push((line + 1, raw.to_string()));
    }
    out
}

#[test]
fn interface_text_goes_through_t() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut paths: Vec<PathBuf> = Vec::new();
    sources(&root.join("src"), &mut paths);
    sources(&root.join("core/src"), &mut paths);
    paths.sort();
    let mut found: BTreeMap<String, Vec<(usize, String)>> = BTreeMap::new();
    for path in &paths {
        let rel = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let exempt = EXEMPT.iter().any(|e| {
            if e.ends_with('/') {
                rel.starts_with(e)
            } else {
                rel == *e
            }
        });
        if exempt {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let literals = inline_text(&text);
        if !literals.is_empty() {
            found.insert(rel, literals);
        }
    }

    let path = root.join(BASELINE);
    if crate::env_flag::on("ARAKUN_BLESS") {
        let mut out = String::from(
            "# Interface text still written inline instead of through t!, per file\n\
             # (see src/l10n_lint.rs). Only ever lower these: move the text to\n\
             # locales/en/*.ftl instead.\n",
        );
        for (rel, literals) in &found {
            out.push_str(&format!("{rel} {}\n", literals.len()));
        }
        std::fs::write(&path, out).expect("write the baseline");
        return;
    }
    let baseline: BTreeMap<String, usize> = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let (file, n) = l.rsplit_once(' ')?;
            Some((file.to_string(), n.parse().ok()?))
        })
        .collect();
    let mut more = Vec::new();
    let mut fewer = Vec::new();
    for (rel, literals) in &found {
        let allowed = baseline.get(rel).copied().unwrap_or(0);
        if literals.len() > allowed {
            let at: Vec<String> = literals
                .iter()
                .map(|(n, s)| {
                    // The first line is enough to find it.
                    let s: String = s.trim_start_matches('\\').trim().chars().take(70).collect();
                    let s = s.lines().next().unwrap_or_default();
                    format!("{rel}:{n}: \"{s}\"")
                })
                .collect();
            more.push(format!(
                "{rel}: {} inline, {allowed} allowed. One of these is new:\n  {}",
                literals.len(),
                at.join("\n  ")
            ));
        }
    }
    for (rel, &allowed) in &baseline {
        let now = found.get(rel).map_or(0, Vec::len);
        if now < allowed {
            fewer.push(format!("{rel}: {now}, was {allowed}"));
        }
    }
    assert!(
        more.is_empty(),
        "Interface text written inline. Add a key with a comment to \
         locales/en/<area>.ftl and show it with `t!(\"<key>\")`. If the text \
         stays English (a prompt, a log, a git word), say why in an \
         `// l10n: …` comment on its line.\n{}",
        more.join("\n")
    );
    assert!(
        fewer.is_empty(),
        "Less inline interface text than {BASELINE} allows. Lower it with \
         `ARAKUN_BLESS=1 cargo test --no-default-features --features extras --bin \
         arakun l10n_lint`:\n{}",
        fewer.join("\n")
    );
}

#[test]
fn the_l10n_lint_catches_inline_text() {
    let lines =
        |src: &str| -> Vec<usize> { inline_text(src).into_iter().map(|(n, _)| n).collect() };
    assert_eq!(lines("fn v() { div().child(\"No sessions yet\"); }"), [1]);
    assert_eq!(
        lines("fn v() {\n label(format!(\"{n} sessions open\"));\n}"),
        [2]
    );
    assert_eq!(lines("const ROWS: &[&str] = &[\"Open the palette\"];"), [1]);
    assert_eq!(lines("fn v() { x(r#\"Say \"hi\" now\"#); }"), [1]);
    assert_eq!(
        lines("fn v() { x(\"Two words \\\n    over two lines\"); y(\"And more\"); }"),
        [1, 2]
    );
    // A `t!` inside a closure does not hide the text beside it.
    assert_eq!(lines("fn v() { a(t!(\"k\"), \"Plain text\"); }"), [1]);
}

#[test]
fn the_l10n_lint_passes_what_stays_english() {
    for src in [
        "fn v() { div().child(t!(\"sessions-empty\")); }",
        "fn v() { div().child(\"Settings\"); }",
        "fn v() { x(\"{} {}\"); x(\"{name} ({count})\"); x(\"--no-verify -m\"); }",
        "fn v() { eprintln!(\"arakun: could not read {path}\"); }",
        "fn v() { log::warn!(\"could not save it\"); }",
        "fn v() { tracing::info!(\n    \"started the server\",\n); }",
        "fn v() { eprintln!(\"{}\", format!(\"nested in a log\")); }",
        "fn v() { bail!(\"no such thing\"); x.context(\"read the file\")?; }",
        "fn v() { x.with_context(|| format!(\"read {p} again\"))?; }",
        "fn v() { Command::new(\"git\").args([\"commit\", \"-m\", \"a message here\"]); }",
        "fn v() { if line.starts_with(\"fatal: not a\") {} }",
        "fn v() { x.expect(\"the lock is poisoned\"); }",
        "#[allow(dead_code, reason = \"used on macOS only\")]\nfn v() {}",
        "#[derive(Debug, thiserror::Error)]\n#[error(\"could not parse it\")]\nstruct E;",
        "fn v() { x(\"ab\"); } // \"in a comment\"",
        "fn v() {\n    // l10n: git's own words\n    x(\"Merge branch main\");\n}",
        "fn v() { x(\"git's own words\"); // l10n: git writes this\n}",
        "#[cfg(test)]\nfn helper() { x(\"a fixture here\"); }",
        "#[test]\nfn t() { x(\"a fixture here\"); }",
        "#[cfg(test)]\nmod tests { fn t() { x(\"a fixture here\"); } }",
        "fn v() { let c = '\"'; x(c); }",
    ] {
        assert!(inline_text(src).is_empty(), "{src}: {:?}", inline_text(src));
    }
}
