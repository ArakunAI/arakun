//! Asks Linear for the bots' events and hands what happened to their
//! automations (`core/src/bots/linear.rs` reads the answers).

use std::path::Path;

use crate::bots::linear::{INTERVAL, RETRY, wanted};
use crate::bots::store;

/// Reads the last changes in Linear and delivers them to the bots that listen
/// for them. Seconds until the next look. Blocking.
pub fn look(root: &Path) -> u64 {
    let file = store::linear(root);
    let mut seen = file.load();
    let before = seen.clone();
    let now = crate::model::unix_now();
    let answer = super::sessions()
        .into_iter()
        .next()
        .ok_or_else(|| crate::t!("bots-linear-signed-out").to_string())
        .and_then(|s| {
            let (query, vars) = seen.query(now);
            super::graphql(&s, query, vars).map_err(|e| e.message())
        })
        .and_then(|data| seen.take(&data, now));
    let events = match answer {
        Ok(events) => events,
        Err(why) => {
            seen.problem = Some(why);
            Vec::new()
        }
    };
    // Before what was seen is saved: a crash between the two tells an event
    // twice, never not at all.
    if !events.is_empty() {
        for bot in store::list(root) {
            let file = store::automations(root, &bot.id);
            if !wanted(&bot, &file.load().list) {
                continue;
            }
            if let Err(e) = file.edit(|all| {
                (
                    all.deliver(&events, &bot.repo_names(), crate::model::unix_now()),
                    (),
                )
            }) {
                eprintln!("arakun: could not tell bot {} what happened: {e}", bot.id);
            }
        }
    }
    let failed = seen.problem.is_some();
    if seen != before
        && let Err(e) = file.save(&seen)
    {
        eprintln!("arakun: could not save what was seen in Linear: {e}");
    }
    if failed { RETRY } else { INTERVAL }
}

/// Nobody listens any more: the next one starts from then. It asks the files,
/// because a window that just opened has not read its bots yet, and what
/// happened while Arakun was closed must still reach them.
pub fn stop(root: &Path) {
    let listens = |b: &crate::bots::Bot| {
        let all = store::automations(root, &b.id).load();
        wanted(b, &all.list)
    };
    if store::list(root).iter().any(listens) {
        return;
    }
    let file = store::linear(root);
    if let Err(e) = file.edit(|seen| {
        let before = seen.clone();
        seen.stop();
        (*seen != before, ())
    }) {
        eprintln!("arakun: could not save what was seen in Linear: {e}");
    }
}
