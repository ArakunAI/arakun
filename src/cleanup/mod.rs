//! Removing what is no longer needed. Old environments by themselves: once an
//! environment's work is in a finished pull request or in another branch, and
//! nobody used it for a while, its worktree goes. Off until the user picks a
//! number of days in Settings > Branches; the shell (`shell::cleanup`) watches
//! and removes. `rules` says what may go and why; nothing goes that could be
//! lost.

pub mod build_output;
pub mod cli;
pub mod report;
mod rules;
pub mod size;
pub mod strays;

use std::path::Path;
use std::time::Duration;

pub use rules::{
    Goes, Kept, Seen, Survey, Verdict, candidate, checked_out_branches, removable,
    remove_clean_worktree, survey,
};

/// The choices Settings and the setup offer, in days; 0 is off.
pub const CHOICES: [u8; 5] = [0, 1, 7, 14, 30];
/// What the one-time suggestion counts with, before the user picked.
pub const SUGGEST_DAYS: u8 = 14;

pub use crate::settings::Cleanup as Choice;

pub fn choice() -> Choice {
    crate::settings::read(|s| s.branches.remove_old_environments)
}

/// Days an environment must sit unused before it goes; None when off.
pub fn days() -> Option<u8> {
    choice().days()
}

/// Turns the cleanup on after `days`, or off with 0.
pub fn set_days(days: u8) {
    set(if days == 0 {
        Choice::Off
    } else {
        Choice::Days(days)
    });
}

/// Notes that the suggestion was shown, so it is shown once.
pub fn set_suggested() {
    if choice() == Choice::Unset {
        set(Choice::Suggested);
    }
}

/// Whether removing a merged environment deletes its branch too.
pub fn delete_branches() -> bool {
    crate::settings::read(|s| s.branches.delete_merged_branches)
}

pub fn set_delete_branches(on: bool) -> crate::settings::Saving {
    crate::settings::change(|s| s.branches.delete_merged_branches = on)
}

fn set(c: Choice) {
    crate::settings::change(|s| s.branches.remove_old_environments = c);
}

/// "Off", "7 days"…
pub fn label(days: u8) -> String {
    match days {
        0 => "Off".into(),
        1 => "1 day".into(),
        d => format!("{d} days"),
    }
}

// ---------------------------------------------------------------------------
// Archived sessions

/// The choices Settings offers for archived sessions, in days; 0 is off.
pub const SESSION_CHOICES: [u16; 4] = [0, 30, 90, 365];

/// Days an archived session is kept; `None` keeps it until removed by hand.
pub fn session_days() -> Option<u16> {
    crate::settings::read(|s| s.branches.remove_archived_sessions)
}

/// Removes archived sessions after `days`, or keeps them with 0.
pub fn set_session_days(days: u16) {
    crate::settings::change(|s| s.branches.remove_archived_sessions = (days > 0).then_some(days));
}

/// "Off", "30 days", "1 year".
pub fn session_label(days: u16) -> String {
    match days {
        365 => "1 year".into(),
        d => label(d.min(u16::from(u8::MAX)) as u8),
    }
}

/// What the shell knows about a session, for the archived session cleanup.
#[derive(Clone, Copy, Debug)]
pub struct SeenSession {
    pub settled: bool,
    /// Unix seconds it was archived; 0 when that is not known.
    pub settled_at: u64,
    /// Unix seconds of its last activity.
    pub updated: u64,
    /// An agent is working or waiting for an answer.
    pub busy: bool,
    /// It has a tab, pinned or not.
    pub open: bool,
}

/// Whether an archived session sat `days` since it was archived or last
/// used, whichever is later, and may go with its files.
pub fn session_expired(s: SeenSession, days: u16, now: u64) -> bool {
    let since = s.settled_at.max(s.updated);
    s.settled
        && !s.busy
        && !s.open
        && days > 0
        && now.saturating_sub(since) >= u64::from(days) * 86_400
}

// ---------------------------------------------------------------------------
// Files left behind

/// How long a copy of a server's image stays in the temp folder. It is
/// fetched again when shown after a restart, so the age only spares a copy
/// another Arakun on this machine shows right now.
const SERVER_IMAGE_AGE: Duration = Duration::from_secs(7 * 86_400);

/// Removes files earlier runs left behind: voice clips a quit cut off, old
/// copies of servers' images in `images`, review drafts nobody touched for 90
/// days, the temp files of writes that died, and the sandbox and
/// exit code folders of an Arakun that crashed. The server cleans its own folder
/// (`server::store::Housekeeping`).
/// Slow on a big folder: call it off the UI thread.
pub fn sweep_leftovers(images: &Path) {
    use crate::housekeep::{DAY, remove_old, remove_old_dirs, remove_write_leftovers};
    // Secret files and handles agents never used, now and every hour.
    crate::agent::secret::start_sweeper();
    let mut removed = remove_old(&std::env::temp_dir(), DAY, is_voice_clip);
    // The folder is in the shared temp folder: another user could put a link
    // there that points at the user's own files.
    if std::fs::symlink_metadata(images).is_ok_and(|m| m.is_dir()) {
        removed += remove_old_dirs(images, SERVER_IMAGE_AGE, is_server_image_dir);
        // Copies from before they were kept in folders.
        removed += remove_old(images, SERVER_IMAGE_AGE, is_server_image);
    }
    for dir in [
        crate::platform::app_dir(),
        crate::state::data_dir(),
        crate::paths::store(crate::paths::SESSIONS),
        crate::paths::store(crate::paths::LINKED),
        crate::paths::shared(crate::paths::CACHE),
    ] {
        removed += remove_write_leftovers(&dir);
    }
    removed += crate::agent::sandbox::remove_leftovers();
    removed += crate::automation::exit_file::remove_leftovers();
    removed += crate::agent::attach::remove_old_copies();
    removed += crate::github::pr::sweep_drafts();
    if removed > 0 {
        eprintln!("arakun: removed {removed} files earlier runs left behind");
    }
}

/// `voice::temp_path`: `arakun-voice-<pid>-<n>.<ext>`.
fn is_voice_clip(name: &str) -> bool {
    name.strip_prefix("arakun-voice-")
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(stamp, ext)| {
            matches!(ext, "wav" | "pcm")
                && stamp
                    .split_once('-')
                    .is_some_and(|(pid, n)| is_number(pid) && is_number(n))
        })
}

/// What `servers::keep_image` wrote before copies were kept in folders: 32
/// hex digits and an image extension.
fn is_server_image(name: &str) -> bool {
    name.split_once('.').is_some_and(|(hash, ext)| {
        hash.len() == 32
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && matches!(ext, "png" | "jpg" | "gif" | "webp")
    })
}

/// `servers::keep_image`: a folder named by 32 hex digits, with the copy
/// inside named after the server's file.
fn is_server_image_dir(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 86_400;

    #[test]
    fn an_archived_session_goes_after_the_days_picked() {
        let now = 400 * DAY;
        let old = SeenSession {
            settled: true,
            settled_at: now - 31 * DAY,
            updated: now - 40 * DAY,
            busy: false,
            open: false,
        };
        assert!(session_expired(old, 30, now));
        assert!(!session_expired(old, 90, now));
        assert!(!session_expired(old, 0, now), "off");
        // Counted from the later of archived and last used.
        let used_since = SeenSession {
            updated: now - 10 * DAY,
            ..old
        };
        assert!(!session_expired(used_since, 30, now));
        let archived_lately = SeenSession {
            settled_at: now - 5 * DAY,
            ..old
        };
        assert!(!session_expired(archived_lately, 30, now));
        // Archived before the time was kept: last use counts.
        let unknown = SeenSession {
            settled_at: 0,
            ..old
        };
        assert!(session_expired(unknown, 30, now));
        for kept in [
            SeenSession {
                settled: false,
                ..old
            },
            SeenSession { busy: true, ..old },
            SeenSession { open: true, ..old },
        ] {
            assert!(!session_expired(kept, 30, now), "{kept:?}");
        }
        assert_eq!(session_label(0), "Off");
        assert_eq!(session_label(90), "90 days");
        assert_eq!(session_label(365), "1 year");
    }

    #[test]
    fn only_a_number_of_days_turns_it_on() {
        assert_eq!(Choice::Unset.days(), None);
        assert_eq!(Choice::Suggested.days(), None);
        assert_eq!(Choice::Off.days(), None);
        assert_eq!(Choice::Days(14).days(), Some(14));
    }

    #[test]
    fn only_voice_clips_are_taken_from_the_temp_folder() {
        assert!(is_voice_clip("arakun-voice-123-0.wav"));
        assert!(is_voice_clip("arakun-voice-1-42.pcm"));
        assert!(!is_voice_clip("arakun-voice-123-0.mp3"));
        assert!(!is_voice_clip("arakun-voice-x-0.wav"));
        assert!(!is_voice_clip("arakun-voice-123.wav"));
        assert!(!is_voice_clip("arakun-cleanup-123"));
    }

    #[test]
    fn only_server_image_copies_are_taken() {
        assert!(is_server_image("0123456789abcdef0123456789abcdef.png"));
        assert!(!is_server_image("0123456789abcdef0123456789abcdef.txt"));
        assert!(!is_server_image("notes.png"));
        assert!(!is_server_image(
            ".0123456789abcdef0123456789abcdef.png.1-0.tmp"
        ));
    }

    #[test]
    fn only_server_image_folders_are_taken() {
        assert!(is_server_image_dir("0123456789abcdef0123456789abcdef"));
        assert!(!is_server_image_dir("abc"));
        assert!(!is_server_image_dir("arakun-voice-1-2.wav"));
        assert!(!is_server_image_dir("0123456789abcdef0123456789abcdef.png"));
        assert!(!is_server_image_dir("0123456789abcdef0123456789abcdeg"));
    }
}
