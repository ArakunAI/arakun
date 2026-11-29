//! `arakun artifact`: what an agent needs to write an artifact and check it
//! without the window.

use std::path::{Path, PathBuf};

use super::{DIR, export, list, starters};

const USAGE: &str = "\
arakun artifact list
    the artifacts of this project: file, title and description
arakun artifact check <file.html>
    what is wrong with a page as an artifact: no title, files it names that
    are missing, and what it loads from the network; prints ok when nothing is
arakun artifact url <file.html>
    its address in the running Arakun, to look at it:
    arakun page open \"$(arakun artifact url artifacts/x.html)\"
arakun artifact export <file.html> [--out FILE.html]
    the page as one self-contained file: the scripts, style sheets and
    pictures it loads from its folder written into it
arakun artifact docs
    the guide to writing artifacts, for agents without the skill
arakun artifact example [name]
    a page that ships with Arakun; without a name, lists them
";

/// The guide to writing artifacts, for agents in projects that don't have
/// the skill: the arakun-artifacts skill with its guide to scenes and their
/// reference, then the kit's own README.
pub fn docs() -> String {
    [
        include_str!("../../.claude/skills/arakun-artifacts/SKILL.md"),
        include_str!("../../.claude/skills/arakun-artifacts/scenes.md"),
        include_str!("../../.claude/skills/arakun-artifacts/reference.md"),
        include_str!("../../artifacts-kit/README.md"),
    ]
    .join("\n\n")
}

/// A starter's source by file stem (`hello`), or the list of them.
pub fn example(name: Option<&str>) -> Result<String, String> {
    let Some(name) = name else {
        let names: Vec<&str> = starters::ALL
            .iter()
            .map(|s| s.file.trim_end_matches(".html"))
            .collect();
        return Ok(names.join("\n"));
    };
    starters::find(name)
        .map(|s| s.source.to_string())
        .ok_or_else(|| format!("no example {name}; `arakun artifact example` lists them"))
}

/// The project folder `cwd` is in: the nearest one up that has `artifacts/`,
/// else `cwd` itself.
fn project(cwd: &Path) -> PathBuf {
    cwd.ancestors()
        .find(|d| d.join(DIR).is_dir())
        .unwrap_or(cwd)
        .to_path_buf()
}

fn list_all(cwd: &Path) -> Result<String, String> {
    let root = project(cwd);
    let found = list::read(&root.join(DIR));
    if found.is_empty() {
        return Ok(format!("no artifacts in {}", root.join(DIR).display()));
    }
    let lines: Vec<String> = found
        .iter()
        .map(|a| {
            let file = a.path.strip_prefix(&root).unwrap_or(&a.path).display();
            if a.about.is_empty() {
                format!("{file}\t{}", a.title)
            } else {
                format!("{file}\t{}\t{}", a.title, a.about)
            }
        })
        .collect();
    Ok(lines.join("\n"))
}

/// The page at `file` and the folder it is in.
fn page(file: &str, cwd: &Path) -> Result<(PathBuf, String), String> {
    let path = cwd.join(file);
    if !list::is_page(&path) {
        return Err(format!("{}: not an HTML file", path.display()));
    }
    let html = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((path, html))
}

fn check(file: &str, cwd: &Path) -> Result<String, String> {
    let (path, html) = page(file, cwd)?;
    let dir = path.parent().unwrap_or(cwd);
    let mut problems = export::check(&html, dir);
    if dir.file_name().is_none_or(|n| n != DIR) {
        problems.push(format!(
            "it is not in an {DIR}/ folder, so the Artifacts tab does not list it"
        ));
    }
    if problems.is_empty() {
        Ok("ok".into())
    } else {
        Err(problems.join("\n"))
    }
}

fn export_to(file: &str, out: Option<&str>, cwd: &Path) -> Result<String, String> {
    let (path, html) = page(file, cwd)?;
    let done = export::standalone(&html, path.parent().unwrap_or(cwd));
    let out = match out {
        Some(out) => cwd.join(out),
        None => {
            let dir = std::env::temp_dir().join("arakun-artifacts");
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            dir.join(path.file_name().unwrap_or_default())
        }
    };
    if out == path {
        return Err("--out is the artifact itself; pick another file".into());
    }
    std::fs::write(&out, done.html).map_err(|e| format!("{}: {e}", out.display()))?;
    let mut said = out.display().to_string();
    for url in done.left {
        said.push_str(&format!("\nnot in the file: {url}"));
    }
    Ok(said)
}

/// Asks the running app: only it serves pages.
fn url(file: &str, cwd: &Path) -> Result<String, String> {
    let (path, _) = page(file, cwd)?;
    let req = crate::control::Request {
        cmd: "artifact".into(),
        args: vec!["url".into(), path.display().to_string()],
        cwd: cwd.to_path_buf(),
        side: false,
    };
    match crate::control::send(&req) {
        Ok(reply) if reply.ok => Ok(reply.message),
        Ok(reply) => Err(reply.message),
        Err(_) => Err("Arakun is not running; start it and open this project".into()),
    }
}

/// Runs `arakun artifact …`; the exit code.
pub fn run(args: &[String], cwd: &Path) -> i32 {
    let Some((cmd, rest)) = args.split_first() else {
        print!("{USAGE}");
        return 2;
    };
    let help = |a: &String| crate::control::is_help(a);
    if cmd == "help" || help(cmd) || rest.iter().any(help) {
        print!("{USAGE}");
        return 0;
    }
    let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
    let result = match (cmd.as_str(), rest.as_slice()) {
        ("docs", []) => Ok(docs()),
        ("example", []) => example(None),
        ("example", [name]) => example(Some(name)),
        ("list" | "ls", []) => list_all(cwd),
        ("check", [file]) => check(file, cwd),
        ("url", [file]) => url(file, cwd),
        ("export", [file]) => export_to(file, None, cwd),
        ("export", [file, "--out", out]) | ("export", ["--out", out, file]) => {
            export_to(file, Some(out), cwd)
        }
        _ => Err(format!("usage:\n{USAGE}")),
    };
    match result {
        Ok(out) => {
            println!("{}", out.trim_end());
            0
        }
        Err(e) => {
            eprintln!("arakun artifact: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project_dir() -> crate::artifacts::Scratch {
        let tmp = crate::artifacts::scratch();
        let dir = tmp.path().join(DIR);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("flow.html"),
            "<title>Flow</title><meta name=description content='How it flows.'>\
             <script src=flow.js></script>",
        )
        .unwrap();
        std::fs::write(dir.join("flow.js"), "go()").unwrap();
        std::fs::write(dir.join("bare.html"), "<img src=https://x.example/y.png>").unwrap();
        tmp
    }

    #[test]
    fn docs_and_examples() {
        let docs = docs();
        for part in [
            "# Artifacts in Arakun",
            "# Scenes: animated illustrations",
            "# Scene reference",
            "# The artifact kit",
        ] {
            assert!(docs.contains(part), "{part}");
        }
        // The engine it replaced is gone: nothing may send an agent there.
        assert!(!docs.contains("arakun iso"));
        assert!(!docs.contains(".rhai"));
        assert!(example(None).unwrap().contains("orrery"));
        assert!(example(None).unwrap().contains("pipeline"));
        assert!(
            example(Some("architecture"))
                .unwrap()
                .contains("flowchart TD")
        );
        assert!(example(None).unwrap().contains("hello"));
        assert!(example(Some("hello")).unwrap().contains("<title>"));
        assert!(example(Some("nope")).is_err());
    }

    #[test]
    fn list_from_anywhere_in_the_project() {
        let tmp = project_dir();
        let deep = tmp.path().join("src/deep");
        std::fs::create_dir_all(&deep).unwrap();
        let out = list_all(&deep).unwrap();
        assert!(out.contains("artifacts/bare.html\tbare\n"), "{out}");
        assert!(
            out.contains("artifacts/flow.html\tFlow\tHow it flows."),
            "{out}"
        );
        let empty = crate::artifacts::scratch();
        assert!(
            list_all(empty.path())
                .unwrap()
                .starts_with("no artifacts in ")
        );
    }

    #[test]
    fn check_passes_or_names_the_problems() {
        let tmp = project_dir();
        assert_eq!(check("artifacts/flow.html", tmp.path()).unwrap(), "ok");
        let problems = check("artifacts/bare.html", tmp.path()).unwrap_err();
        assert!(problems.contains("no <title>"));
        assert!(problems.contains("https://x.example/y.png"));
        assert!(check("artifacts/flow.js", tmp.path()).is_err());
        std::fs::write(tmp.path().join("loose.html"), "<title>L</title>").unwrap();
        assert!(
            check("loose.html", tmp.path())
                .unwrap_err()
                .contains("artifacts/ folder")
        );
    }

    #[test]
    fn export_writes_one_file() {
        let tmp = project_dir();
        let said = export_to("artifacts/flow.html", Some("out.html"), tmp.path()).unwrap();
        assert_eq!(said, tmp.path().join("out.html").display().to_string());
        let html = std::fs::read_to_string(tmp.path().join("out.html")).unwrap();
        assert!(html.contains("<script>go()</script>"), "{html}");
        // Never over the artifact itself.
        assert!(
            export_to(
                "artifacts/flow.html",
                Some("artifacts/flow.html"),
                tmp.path()
            )
            .is_err()
        );
        let said = export_to("artifacts/bare.html", Some("bare.html"), tmp.path()).unwrap();
        assert!(
            said.ends_with("\nnot in the file: https://x.example/y.png"),
            "{said}"
        );
    }
}
