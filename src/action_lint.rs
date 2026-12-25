//! Keeps buttons on the action list: a test that reads the sources and fails
//! on a click that runs its own code instead of an action. What a button does
//! should be something a key, the palette and `arakun action` can do too.
//!
//! A click passes when its handler calls the executor (`run_action(`). One
//! that only acts inside its own view, such as opening a local menu, says why
//! in an `// action: none, <reason>` comment on its chain or the line above.
//!
//! The app had many such clicks when this lint came in. `action_baseline.txt`
//! counts them per file. A file may not get more, and when one gets fewer, the
//! test asks for the lower count: `ARAKUN_BLESS=1 cargo test
//! --no-default-features --bin arakun action_lint` writes it.

use std::collections::BTreeMap;
use std::path::Path;

use crate::a11y_lint::{blank, chain, code_end, sources};

const BASELINE: &str = "src/action_baseline.txt";
const CLICK: &str = ".on_click(";
const EXECUTOR: &str = "run_action(";
const OPT_OUT: &str = "// action: none,";

/// The line of each click in `text` that neither runs an action nor says why.
fn unrouted(text: &str) -> Vec<usize> {
    let text = &text[..code_end(text)];
    let code = blank(text);
    let s = String::from_utf8_lossy(&code);
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = s[at..].find(CLICK) {
        let pos = at + i;
        at = pos + 1;
        // The handler: everything up to the paren that closes `on_click(`.
        let open = pos + CLICK.len();
        let mut depth = 0i32;
        let mut close = code.len();
        for (j, &c) in code.iter().enumerate().skip(open) {
            match c {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' if depth == 0 => {
                    close = j;
                    break;
                }
                b')' | b']' | b'}' => depth -= 1,
                _ => {}
            }
        }
        if s[open..close].contains(EXECUTOR) {
            continue;
        }
        // The reason comment, where an `// a11y:` one may sit.
        let (from, to, _) = chain(&code, pos);
        let line_start = text[..from].rfind('\n').map_or(0, |n| n + 1);
        let above = text[..line_start.saturating_sub(1)]
            .rfind('\n')
            .map_or(0, |n| n + 1);
        if text[above..to.min(text.len())].contains(OPT_OUT) {
            continue;
        }
        out.push(text[..pos].matches('\n').count() + 1);
    }
    out
}

fn render_baseline(found: &BTreeMap<String, Vec<usize>>) -> String {
    let mut out = String::from(
        "# Clicks that run no action of the list, per file (see src/action_lint.rs).\n\
         # Only ever lower these: run an action, or say why not.\n",
    );
    for (rel, lines) in found {
        out.push_str(&format!("{rel} {}\n", lines.len()));
    }
    out
}

fn parse_baseline(text: &str) -> BTreeMap<String, usize> {
    text.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| {
            let (file, n) = l.rsplit_once(' ')?;
            Some((file.to_string(), n.parse().ok()?))
        })
        .collect()
}

/// The files over their count, with the line of each click, and the files
/// under it.
fn compare(
    found: &BTreeMap<String, Vec<usize>>,
    baseline: &BTreeMap<String, usize>,
) -> (Vec<String>, Vec<String>) {
    let mut more = Vec::new();
    let mut fewer = Vec::new();
    for (rel, lines) in found {
        let allowed = baseline.get(rel).copied().unwrap_or(0);
        if lines.len() > allowed {
            let at: Vec<String> = lines.iter().map(|n| format!("{rel}:{n}")).collect();
            more.push(format!(
                "{rel}: {} without an action, {allowed} allowed. One of these is new:\n  {}",
                lines.len(),
                at.join("\n  ")
            ));
        }
    }
    for (rel, &allowed) in baseline {
        let now = found.get(rel).map_or(0, Vec::len);
        if now < allowed {
            fewer.push(format!("{rel}: {now}, was {allowed}"));
        }
    }
    (more, fewer)
}

#[test]
fn clicks_run_actions() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut paths = Vec::new();
    sources(&root.join("src"), &mut paths);
    sources(&root.join("core/src"), &mut paths);
    sources(&root.join("crates/canvas/src"), &mut paths);
    paths.sort();
    let mut found: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for p in paths.iter().filter(|p| !p.ends_with("action_lint.rs")) {
        let Ok(text) = std::fs::read_to_string(p) else {
            continue;
        };
        let lines = unrouted(&text);
        if !lines.is_empty() {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(p)
                .to_string_lossy()
                .replace('\\', "/");
            found.insert(rel, lines);
        }
    }

    let path = root.join(BASELINE);
    if crate::env_flag::on("ARAKUN_BLESS") {
        std::fs::write(&path, render_baseline(&found)).expect("write the baseline");
        return;
    }
    let baseline = parse_baseline(&std::fs::read_to_string(&path).unwrap_or_default());
    let (more, fewer) = compare(&found, &baseline);
    assert!(
        more.is_empty(),
        "Clicks that run their own code instead of an action. Add the action to \
         src/actions.rs and call `run_action(…)` from the click. If the click only \
         acts inside its view, say why in an `// action: none, <reason>` comment on \
         it.\n{}",
        more.join("\n")
    );
    assert!(
        fewer.is_empty(),
        "Fewer clicks without an action than {BASELINE} allows. Lower it with \
         `ARAKUN_BLESS=1 cargo test --no-default-features --bin arakun action_lint`:\n{}",
        fewer.join("\n")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_that_calls_the_shell_fails() {
        let src = "fn v() {\nicon_button(\"a\")\n.on_click(cx.listener(|this, _, w, cx| this.new_session(w, cx)));\n}";
        assert_eq!(unrouted(src), vec![3]);
        // A call in a comment or a string is not one.
        let src = "fn v() { b.on_click(cx.listener(|this, _, w, cx| { \"run_action(\"; // run_action(\n this.new_session(w, cx) })); }";
        assert_eq!(unrouted(src), vec![1]);
    }

    #[test]
    fn a_click_that_runs_an_action_passes() {
        let ok = [
            "fn v() { b.on_click(cx.listener(|this, _, w, cx| { let _ = this.run_action(Act::NewSession, Caller::Person, None, w, cx); })); }",
            "fn v() {\n// action: none, opens a local menu\nb.on_click(cx.listener(|this, _, _, cx| this.open_menu(cx))); }",
            "fn v() { b.id(\"a\") // action: none, opens a local menu\n.on_click(f); }",
            "#[cfg(test)]\nmod tests { fn t() { b.on_click(f); } }",
        ];
        for src in ok {
            assert_eq!(unrouted(src), Vec::<usize>::new(), "{src}");
        }
        // A comment without a reason, or two lines up, does not count.
        assert_eq!(
            unrouted("fn v() { // action: none\nb.on_click(f); }"),
            vec![2]
        );
        assert_eq!(
            unrouted("// action: none, far\n\nfn v() {\nb.on_click(f); }"),
            vec![4]
        );
    }

    #[test]
    fn the_baseline_only_shrinks() {
        let found: BTreeMap<String, Vec<usize>> = [
            ("src/a.rs".to_string(), vec![3, 9]),
            ("src/b.rs".to_string(), vec![1]),
        ]
        .into();
        // What blessing writes reads back as exactly what was found.
        let blessed = render_baseline(&found);
        assert!(blessed.starts_with("# Clicks that run no action of the list"));
        let (more, fewer) = compare(&found, &parse_baseline(&blessed));
        assert!(more.is_empty() && fewer.is_empty(), "{more:?} {fewer:?}");

        // A new click names the file and every line.
        let (more, fewer) = compare(&found, &parse_baseline("src/a.rs 1\nsrc/b.rs 1\n"));
        assert_eq!(more.len(), 1);
        assert!(more[0].contains("src/a.rs:3") && more[0].contains("src/a.rs:9"));
        assert!(fewer.is_empty());

        // A file under its count, or gone, asks for the lower count.
        let (more, fewer) = compare(
            &found,
            &parse_baseline("src/a.rs 3\nsrc/b.rs 1\nsrc/c.rs 2\n"),
        );
        assert!(more.is_empty());
        assert_eq!(fewer, vec!["src/a.rs: 2, was 3", "src/c.rs: 0, was 2"]);
    }
}
