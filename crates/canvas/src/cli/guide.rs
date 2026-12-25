//! `guide`: how to write frames that render, in short sections.

use super::{Ctx, Fail, Res};

/// This group's line in `arakun canvas --help`, under "Help".
pub(super) const HELP: &str =
    "  guide [topic]                       how to write frames that render\n";

/// Each command's help: its usage lines, then what it prints.
pub(super) const COMMAND_HELP: &[(&str, &str)] = &[(
    "guide",
    "arakun canvas guide [overview|html|edit|ops|comp|assets|scene|all]\n  Short guidance for writing frames that render. Default: overview and html.\n",
)];

const GUIDE: &str = include_str!("../guide.txt");

pub(super) fn guide<W: std::io::Write>(ctx: &mut Ctx<W>, args: &[String]) -> Res {
    let topic = match args {
        [] => None,
        [t] => Some(t.as_str()),
        _ => return Err(Fail::Usage("guide", String::new())),
    };
    let text = guide_text(topic)
        .ok_or_else(|| Fail::Usage("guide", format!("no topic {}", topic.unwrap_or_default())))?;
    ctx.print(&text)
}

/// The guide's sections: none → overview and html, `all` → every one.
fn guide_text(topic: Option<&str>) -> Option<String> {
    let sections: Vec<(&str, &str)> = GUIDE
        .split("## ")
        .filter(|s| !s.trim().is_empty())
        .filter_map(|s| s.split_once('\n'))
        .map(|(name, body)| (name.trim(), body))
        .collect();
    let pick = |names: &[&str]| {
        names
            .iter()
            .filter_map(|n| sections.iter().find(|(s, _)| s == n))
            .map(|(_, b)| b.trim_end().to_string() + "\n")
            .collect::<Vec<_>>()
            .join("\n")
    };
    match topic {
        None => Some(pick(&["overview", "html"])),
        Some("all") => Some(
            sections
                .iter()
                .map(|(_, b)| b.trim_end().to_string() + "\n")
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        Some(t) if sections.iter().any(|(s, _)| *s == t) => Some(pick(&[t])),
        Some(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn guide_topics_stay_short() {
        let default = guide_text(None).unwrap();
        assert!(default.contains("Workflow") && default.contains("no JavaScript"));
        for t in ["html", "edit", "ops", "comp", "assets", "scene"] {
            assert!(guide_text(Some(t)).is_some(), "{t}");
        }
        assert!(guide_text(Some("nope")).is_none());
        // About 4 bytes a token: the whole guide stays under ~1.6k tokens.
        assert!(guide_text(Some("all")).unwrap().len() < 6400);
    }

    #[test]
    fn every_op_in_the_guide_is_json() {
        for (at, _) in GUIDE.match_indices("{\"op\"") {
            let mut one = serde_json::Deserializer::from_str(&GUIDE[at..]).into_iter::<Value>();
            assert!(
                matches!(one.next(), Some(Ok(_))),
                "{}",
                GUIDE[at..].lines().next().unwrap_or_default()
            );
        }
    }
}
