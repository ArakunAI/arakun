//! Runs `gh` for the bots' events: reads each place their automations listen
//! in and hands what happened to them (`core/src/bots/watch.rs` reads the
//! answers).

use std::collections::BTreeSet;
use std::path::Path;

use super::pr::ItemRef;
use crate::automation::worktree::can_push;
use crate::bots::event::Event;
use crate::bots::watch::{Source, interval, trust_who_can_push};
use crate::bots::{Automations, Bot, store};

/// Whether a session of the person's, watching one of `watched`, is told `e`
/// itself.
fn has_a_watcher(e: &Event, watched: &[ItemRef]) -> bool {
    e.is_for_its_watcher()
        && watched
            .iter()
            .any(|w| w.number == e.number && w.repo.eq_ignore_ascii_case(&e.repo))
}

/// The person's repositories on GitHub and those of their organizations, the
/// last pushed first. Blocking.
pub fn my_repos() -> Result<Vec<String>, String> {
    let out = super::gh_out(&[
        "api",
        "user/repos?per_page=100&sort=pushed",
        "--jq",
        ".[].full_name",
    ])
    .map_err(|e| e.text())?;
    let text = String::from_utf8_lossy(&out);
    Ok(text.lines().map(str::to_string).collect())
}

/// Where the automations of the bots that are on listen.
pub fn wanted<'a>(bots: impl IntoIterator<Item = (&'a Bot, &'a Automations)>) -> BTreeSet<Source> {
    bots.into_iter()
        .filter(|(b, _)| b.active)
        .flat_map(|(b, a)| Source::wanted(&a.list, &b.repo_names()))
        .collect()
}

/// Reads every source in `wanted` and delivers what happened, except what the
/// sessions watching the pull requests `watched` fix. Seconds until the next
/// look. Blocking.
pub fn look(root: &Path, wanted: &BTreeSet<Source>, watched: &[ItemRef]) -> u64 {
    let file = store::github(root);
    let mut seen = file.load();
    let before = seen.clone();
    seen.keep_only(wanted);
    let (mut events, mut points, mut left, mut problem) = (Vec::new(), 0, None, None);
    for source in wanted {
        let args = source.gh_args();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let got = super::gh_out(&args)
            .map_err(|e| e.text())
            .and_then(|out| seen.take(source, &out, crate::model::unix_now()));
        match got {
            Ok((new, cost)) => {
                events.extend(new);
                points += cost.points;
                left = cost.left.or(left);
            }
            // The others may still answer; this one is read from where it
            // was next time.
            Err(e) => problem = Some(format!("{}: {e}", source.key())),
        }
    }
    let failed = problem.is_some();
    seen.problem = problem;
    // The same thing may be seen in two places.
    let mut keys = BTreeSet::new();
    events.retain(|e| keys.insert(e.key.clone()) && !has_a_watcher(e, watched));
    trust_who_can_push(&mut events, |repo, who| {
        can_push(repo, who, |path| {
            let out = super::gh_out(&["api", path]).map_err(|e| e.text())?;
            serde_json::from_slice(&out).map_err(|e| e.to_string())
        })
    });
    // Before what was seen is saved: a crash between the two tells an event
    // twice, never not at all.
    if !events.is_empty() {
        for bot in store::list(root).into_iter().filter(|b| b.active) {
            let file = store::automations(root, &bot.id);
            let done = file.edit(|all| {
                let now = crate::model::unix_now();
                (all.deliver(&events, &bot.repo_names(), now), ())
            });
            if let Err(e) = done {
                eprintln!("arakun: could not tell bot {} what happened: {e}", bot.id);
            }
        }
    }
    if seen != before
        && let Err(e) = file.save(&seen)
    {
        eprintln!("arakun: could not save what was seen on GitHub: {e}");
    }
    let next = interval(points, left);
    // Without a connection there is no hurry.
    if failed { next.max(3 * 60) } else { next }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bots::event::Kind;

    #[test]
    fn a_bot_leaves_alone_what_a_session_is_fixing() {
        let mut e = Event {
            kind: Kind::CiFailed,
            key: "k".into(),
            repo: "ArakunAI/arakun".into(),
            number: 41,
            title: "Fix the tab name".into(),
            url: "https://github.com/ArakunAI/arakun/pull/41".into(),
            author: None,
            mine: true,
            actor: None,
            own: false,
            text: Some("failed: test".into()),
            labels: Vec::new(),
            strangers_fork: false,
            at: 100,
        };
        let watched: Vec<_> = ItemRef::from_url("https://github.com/arakunai/arakun/pull/41")
            .into_iter()
            .collect();
        assert_eq!(watched.len(), 1);
        assert!(has_a_watcher(&e, &watched));
        assert!(!has_a_watcher(&e, &[]), "nobody watches it");
        e.kind = Kind::PrMerged;
        assert!(!has_a_watcher(&e, &watched), "nothing to fix");
        (e.kind, e.number) = (Kind::CiFailed, 42);
        assert!(!has_a_watcher(&e, &watched), "another pull request");
    }
}
