//! `arakun bot give` and `arakun bot group`.

use std::path::Path;

use super::cli::{Args, Fail, error, number, only_person, usage};
use super::group::Groups;
use super::item::By;
use super::record::Bot;
use super::store;

/// Changes the groups under their lock, and saves when `f` worked.
fn edit<R>(root: &Path, f: impl FnOnce(&mut Groups) -> Result<R, String>) -> Result<R, Fail> {
    store::groups(root)
        .edit(|g| {
            let out = f(g);
            (out.is_ok(), out)
        })
        .map_err(|e| error(format!("could not save the groups: {e}")))?
        .map_err(error)
}

fn named(root: &Path) -> impl Fn(&str) -> String + use<> {
    let bots = store::list(root);
    move |id| {
        let bot = bots.iter().find(|b| b.id == id);
        bot.map_or_else(|| id.to_string(), |b| b.name.clone())
    }
}

fn bot(root: &Path, who: &str) -> Result<Bot, Fail> {
    store::find(root, who).ok_or_else(|| error(format!("no bot named {who}")))
}

/// `arakun bot give`: `leader` gives a member work.
pub(super) fn give(
    root: &Path,
    leader: &Bot,
    words: &[&str],
    a: &Args,
    now: u64,
) -> Result<String, Fail> {
    let groups = store::groups(root).load();
    let id = match (groups.led_by(&leader.id), groups.of(&leader.id)) {
        (Some(g), _) => g.id,
        (None, Some(g)) => {
            let who = named(root)(&g.leader);
            return Err(error(format!(
                "only {who} gives work in {}; tell it in your last message",
                g.name
            )));
        }
        (None, None) => return Err(error(format!("{} leads no group", leader.name))),
    };
    if let Some(n) = a.get("--task") {
        let n = number(n)?;
        let text = words.join(" ");
        edit(root, |all| {
            let g = all.get_mut(id).ok_or("the group is gone")?;
            g.go_on(n, &text, now)
        })?;
        return Ok(format!("task {n} goes on; what comes of it comes to you"));
    }
    let [who, text @ ..] = words else {
        return Err(usage("give takes a member and what to do"));
    };
    let member = bot(root, who)?;
    if !member.active {
        return Err(error(format!("{} is off; tell the person", member.name)));
    }
    let item = a.get("--item").map(number).transpose()?;
    if let Some(n) = item
        && store::items(root, &leader.id).load().get(n).is_none()
    {
        return Err(error(format!("you have no item #{n}")));
    }
    let text = text.join(" ");
    let n = edit(root, |all| {
        let g = all.get_mut(id).ok_or("the group is gone")?;
        g.give(&member.id, &text, a.get("--title"), item, now)
    })?;
    Ok(format!(
        "task {n}: {} has it. What it says at the end comes to you by itself: tell the person who does what, and end your turn",
        member.name
    ))
}

/// `arakun bot group …`.
pub(super) fn run(
    root: &Path,
    env_bot: Option<&str>,
    words: &[&str],
    a: &Args,
    now: u64,
) -> Result<String, Fail> {
    let by = if env_bot.is_some() {
        By::Bot
    } else {
        By::Person
    };
    let groups = store::groups(root).load();
    let find = |name: &str| {
        let g = groups
            .list
            .iter()
            .find(|g| g.name.eq_ignore_ascii_case(name));
        g.cloned()
            .ok_or_else(|| error(format!("no group named {name}")))
    };
    let ids = |names: Vec<String>| -> Result<Vec<String>, Fail> {
        names.iter().map(|n| Ok(bot(root, n)?.id)).collect()
    };
    match words {
        [] | ["ls" | "list"] => {
            let name = named(root);
            let shown: Vec<String> = match env_bot.and_then(|b| groups.of(b)) {
                Some(own) => vec![own.show(&name)],
                None => groups.list.iter().map(|g| g.show(&name)).collect(),
            };
            Ok(if shown.is_empty() {
                "no groups yet".into()
            } else {
                shown.join("\n")
            })
        }
        ["new", name @ ..] if !name.is_empty() => {
            only_person(by, "makes a group")?;
            let leader = a
                .get("--leader")
                .ok_or_else(|| usage("group new needs --leader <bot>"))?;
            let leader = bot(root, leader)?.id;
            let members = ids(a.all_of("--member"))?;
            let name = name.join(" ");
            edit(root, |all| {
                all.put(None, &name, &leader, &members, &store::list(root), now)
            })?;
            Ok(format!("made the group {name}"))
        }
        ["set", name @ ..] if !name.is_empty() => {
            only_person(by, "changes a group")?;
            let g = find(&name.join(" "))?;
            let leader = match a.get("--leader") {
                Some(who) => bot(root, who)?.id,
                None => g.leader.clone(),
            };
            let members = match a.all_of("--member") {
                // Who led it stays in it.
                m if m.is_empty() => g.members.iter().chain([&g.leader]).cloned().collect(),
                m => ids(m)?,
            };
            let max = a
                .get("--max-work")
                .map(|n| {
                    let n = n.parse::<u16>().ok().filter(|n| *n > 0);
                    n.ok_or_else(|| usage("--max-work takes a number from 1"))
                })
                .transpose()?;
            let to = a.get("--name").unwrap_or(&g.name);
            edit(root, |all| {
                all.put(Some(g.id), to, &leader, &members, &store::list(root), now)?;
                if let (Some(max), Some(g)) = (max, all.get_mut(g.id)) {
                    g.max_work = max;
                }
                Ok(())
            })?;
            Ok(String::new())
        }
        ["delete", name @ ..] if !name.is_empty() => {
            only_person(by, "deletes a group")?;
            let g = find(&name.join(" "))?;
            edit(root, |all| {
                all.list.retain(|x| x.id != g.id);
                Ok(())
            })?;
            Ok(format!("deleted the group {}", g.name))
        }
        ["stop", n] => {
            let n = number(n)?;
            let who = a.get("--bot").or(env_bot);
            let g = match who.map(|w| bot(root, w)).transpose()? {
                Some(b) => groups.led_by(&b.id),
                None if groups.list.len() == 1 => groups.list.first(),
                None => return Err(usage("which group? add --bot <its leader>")),
            };
            let id = g
                .ok_or_else(|| error("only who leads a group stops its work"))?
                .id;
            edit(root, |all| {
                all.get_mut(id).ok_or("the group is gone")?.stop(n, by, now)
            })?;
            Ok(String::new())
        }
        [w, ..] => Err(usage(format!("unknown group command {w}"))),
    }
}

/// What a member does for its group is in its leader's queue: `session`, when
/// it is one of those, writes nothing in its own.
pub(super) fn keeps_no_items(root: &Path, session: &str, words: &[&str]) -> Result<(), Fail> {
    if session.is_empty() || matches!(words, [] | ["list" | "ls" | "show", ..]) {
        return Ok(());
    }
    let groups = store::groups(root).load();
    match groups.task_of(session) {
        None => Ok(()),
        Some((g, _)) => {
            let leader = named(root)(&g.leader);
            Err(error(format!(
                "this is work for {leader}, who keeps the tasks: say it in your last message. A question goes there too, in a line that starts with \"Question:\""
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::cli;
    use super::*;

    fn go(root: &Path, bot: Option<&str>, args: &[&str]) -> Result<String, Fail> {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        cli::run(&args, root, bot, 10)
    }

    #[test]
    fn a_leader_gives_work_and_a_member_does_not() {
        let t = crate::stored::tests::scratch("bots-group-cli");
        let root = t.as_path();
        for name in ["Pip", "Fern", "Ivy"] {
            store::create(root, name, "", 1).unwrap();
        }
        let new = [
            "group", "new", "Shop", "--leader", "Pip", "--member", "fern",
        ];
        assert!(go(root, Some("pip"), &new).is_err(), "only the person");
        go(root, None, &new).unwrap();
        assert!(go(root, Some("fern"), &["give", "Pip", "x"]).is_err());
        assert!(go(root, Some("ivy"), &["give", "Fern", "x"]).is_err());
        assert!(go(root, Some("pip"), &["give", "Ivy", "x"]).is_err());
        let gave = go(root, Some("pip"), &["give", "Fern", "Review the shop"]).unwrap();
        assert!(gave.starts_with("task 1: Fern has it"), "{gave}");
        let missing = ["give", "Fern", "x", "--item", "4"];
        assert!(go(root, Some("pip"), &missing).is_err());
        let shown = go(root, Some("pip"), &["group"]).unwrap();
        assert!(shown.starts_with("Shop: led by Pip, with Fern"), "{shown}");
        assert!(shown.contains("waiting   Fern: Review the shop"), "{shown}");

        // Its session for that keeps no items of its own.
        let mut all = store::groups(root).load();
        all.list[0].sent(1, "s1", 11);
        store::groups(root).save(&all).unwrap();
        assert!(keeps_no_items(root, "s1", &["add", "x"]).is_err());
        assert!(keeps_no_items(root, "s1", &["ls"]).is_ok());
        assert!(keeps_no_items(root, "s2", &["add", "x"]).is_ok());

        go(root, None, &["group", "set", "Shop", "--leader", "Fern"]).unwrap();
        let g = store::groups(root).load().list[0].clone();
        assert_eq!((g.leader.as_str(), g.members), ("fern", vec!["pip".into()]));
        store::delete(root, "fern").unwrap();
        assert!(store::groups(root).load().list.is_empty());
    }
}
