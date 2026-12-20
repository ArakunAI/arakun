//! Arguments of the `arakun canvas` commands: flags split from positionals, sizes,
//! points and stdin.

use std::io::{IsTerminal as _, Read as _};

use super::{Fail, Res};

/// Arguments split into positionals, flags with a value (in order, repeats kept) and
/// flags without one.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Args {
    pub(super) pos: Vec<String>,
    pub(super) vals: Vec<(&'static str, String)>,
    pub(super) flags: Vec<&'static str>,
}

impl Args {
    pub(super) fn val(&self, name: &str) -> Option<&str> {
        self.vals
            .iter()
            .rev()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.flags.contains(&name)
    }
}

fn alias(flag: &str) -> &str {
    match flag {
        "-o" => "--out",
        "-y" => "--yes",
        "-c" => "--canvas",
        "-p" => "--page",
        "-s" => "--size",
        "-n" => "--name",
        f => f,
    }
}

/// Parses `args` for a command that takes the flags `values` (with a value) and `bools`.
pub(super) fn parse(
    cmd: &'static str,
    args: &[String],
    values: &[&'static str],
    bools: &[&'static str],
) -> Res<Args> {
    let mut out = Args::default();
    let mut it = args.iter();
    let mut only_pos = false;
    while let Some(a) = it.next() {
        if only_pos || !a.starts_with('-') || a == "-" || a.parse::<f64>().is_ok() {
            out.pos.push(a.clone());
            continue;
        }
        if a == "--" {
            only_pos = true;
            continue;
        }
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (a.as_str(), None),
        };
        let flag = alias(flag);
        if let Some(&name) = values.iter().find(|v| **v == flag) {
            let v = match inline {
                Some(v) => v,
                None => it
                    .next()
                    .cloned()
                    .ok_or_else(|| Fail::Usage(cmd, format!("{name} needs a value")))?,
            };
            out.vals.push((name, v));
        } else if let Some(&name) = bools.iter().find(|b| **b == flag) {
            out.flags.push(name);
        } else {
            return Err(Fail::Usage(cmd, format!("unknown flag {a}")));
        }
    }
    Ok(out)
}

/// `1440x900` (or `1440×900`) as (w, h).
pub(super) fn parse_size(s: &str) -> Option<(f64, f64)> {
    let (w, h) = s.split_once(['x', 'X', '×'])?;
    let (w, h) = (w.trim().parse::<f64>().ok()?, h.trim().parse::<f64>().ok()?);
    (w.is_finite() && h.is_finite() && w > 0. && h > 0. && w <= 100_000. && h <= 100_000.)
        .then_some((w, h))
}

/// `120,-40` as (x, y).
pub(super) fn parse_point(s: &str) -> Option<(f64, f64)> {
    let (x, y) = s.split_once(',')?;
    let (x, y) = (x.trim().parse::<f64>().ok()?, y.trim().parse::<f64>().ok()?);
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

pub(super) fn need_size(cmd: &'static str, a: &Args) -> Res<Option<(f64, f64)>> {
    a.val("--size")
        .map(|s| parse_size(s).ok_or_else(|| Fail::Usage(cmd, format!("--size {s}: expected WxH"))))
        .transpose()
}

pub(super) fn need_point(cmd: &'static str, a: &Args) -> Res<Option<(f64, f64)>> {
    a.val("--at")
        .map(|s| parse_point(s).ok_or_else(|| Fail::Usage(cmd, format!("--at {s}: expected x,y"))))
        .transpose()
}

pub(super) fn need_seq(cmd: &'static str, a: &Args) -> Res<Option<u64>> {
    a.val("--base")
        .map(|s| {
            s.parse()
                .map_err(|_| Fail::Usage(cmd, format!("--base {s}: expected a seq number")))
        })
        .transpose()
}

pub(super) fn one_pos(cmd: &'static str, a: &Args, what: &str) -> Res<String> {
    match a.pos.as_slice() {
        [p] => Ok(p.clone()),
        [] => Err(Fail::Usage(cmd, format!("which {what}?"))),
        _ => Err(Fail::Usage(cmd, format!("one {what} only"))),
    }
}

/// Stdin as text, or None when it is a terminal (nothing was piped in).
pub(super) fn stdin_text() -> Res<Option<String>> {
    let mut stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Ok(None);
    }
    let mut s = String::new();
    stdin
        .read_to_string(&mut s)
        .map_err(|e| Fail::Msg(format!("could not read stdin: {e}")))?;
    Ok(Some(s))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::cli::tests::s;

    #[test]
    fn parses_flags_values_and_aliases() {
        let a = parse(
            "new",
            &s(&[
                "cv",
                "--name",
                "Hero",
                "-s",
                "1440x900",
                "--at=-10,20",
                "--page",
                "2",
            ]),
            &["--name", "--size", "--at", "--page"],
            &[],
        )
        .unwrap();
        assert_eq!(a.pos, s(&["cv"]));
        assert_eq!(a.val("--size"), Some("1440x900"));
        assert_eq!(a.val("--at"), Some("-10,20"));
        assert_eq!(a.val("--page"), Some("2"));
        assert!(matches!(
            parse("new", &s(&["--bogus"]), &["--name"], &[]),
            Err(Fail::Usage("new", _))
        ));
        assert!(matches!(
            parse("new", &s(&["--name"]), &["--name"], &[]),
            Err(Fail::Usage("new", _))
        ));
        let a = parse("rm", &s(&["f", "-y"]), &[], &["--yes"]).unwrap();
        assert!(a.has("--yes"));
        // A negative number is a value, and `--` ends the flags.
        let a = parse("x", &s(&["--", "--find"]), &[], &[]).unwrap();
        assert_eq!(a.pos, s(&["--find"]));
    }

    #[test]
    fn parses_sizes_and_points() {
        assert_eq!(parse_size("1440x900"), Some((1440., 900.)));
        assert_eq!(parse_size("390×844"), Some((390., 844.)));
        assert_eq!(parse_size("0x10"), None);
        assert_eq!(parse_size("10"), None);
        assert_eq!(parse_point("-40,12.5"), Some((-40., 12.5)));
        assert_eq!(parse_point("1;2"), None);
    }
}
