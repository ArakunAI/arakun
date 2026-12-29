//! Completion in the composer: files after `@`, agent commands and skills
//! after `/`, saved prompts after `!`.

use super::*;
use crate::t;

/// Rows the notes' list shows before it scrolls.
pub(super) const COMPLETION_ROWS: usize = 8;
/// Matches the `@` and `!` lists keep; the rest are only counted. The `/`
/// list keeps every command: a skill past the cut could not be reached.
const COMPLETION_MAX: usize = 50;
/// The share of the pane's or window's height the completion list's rows may take.
const ROWS_SHARE: f32 = 0.4;

/// Rows the completion list shows before it scrolls, in a pane or window
/// `room` pixels high: more where there is room, so a long list of skills
/// can be read without scrolling much.
pub(super) fn rows_for(room: f32) -> usize {
    ((room * ROWS_SHARE / ui::MENU_ROW_H) as usize).clamp(4, 14)
}
/// `git ls-files` is re-read at most this often while completing.
const FILE_INDEX_TTL: Duration = Duration::from_secs(30);

/// What a completion list holds, which names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::shell) enum Kind {
    /// The environment's files, after `@`.
    Files,
    /// The agent's commands and the skills it reads, after `/`.
    Commands,
    /// Saved prompts, after `!`, which can be pinned and deleted from the list.
    Prompts,
}

/// The composer's completion list.
#[derive(Clone)]
pub(in crate::shell) struct Completion {
    /// Byte range in the draft of the token being completed (from the `@`/`/`
    /// to the caret); accepting an item replaces it.
    token_start: usize,
    token_end: usize,
    pub(super) kind: Kind,
    /// Shared, as the list is copied every frame it is drawn.
    pub(super) items: Arc<[CompletionItem]>,
    /// Every match; the `@` and `!` lists keep the first `COMPLETION_MAX`.
    pub(super) total: usize,
    pub(super) selected: usize,
    /// What the list says when it has no rows: still reading, no match, or an
    /// agent that has not listed its commands yet.
    pub(super) note: Option<SharedString>,
}

#[derive(Clone)]
pub(in crate::shell) struct CompletionItem {
    /// A file's name, `/command` or `!prompt`.
    pub(super) label: SharedString,
    /// A file's folder, a command's description, a prompt's first words.
    pub(super) detail: Option<SharedString>,
    /// The bytes of `label` that the typed letters matched, in order.
    pub(super) matched: Vec<std::ops::Range<usize>>,
    /// Where a command comes from, at the end of its row.
    pub(super) source: Option<SharedString>,
    pub(super) icon: Option<&'static str>,
    /// Replaces the token, trailing space included.
    insert: String,
    /// The saved prompt this inserts.
    prompt: Option<usize>,
}

impl CompletionItem {
    /// What a screen reader says for the row.
    pub(super) fn spoken(&self) -> SharedString {
        match &self.detail {
            Some(detail) => format!("{}, {detail}", self.label).into(),
            None => self.label.clone(),
        }
    }
}

impl Completion {
    /// The saved prompt the selected row inserts, in the `!` list.
    pub(super) fn selected_prompt(&self) -> Option<usize> {
        (self.kind == Kind::Prompts)
            .then(|| self.items.get(self.selected)?.prompt)
            .flatten()
    }

    /// Whether Up, Down, Tab and Enter are the list's. A list with no rows
    /// only says something, so Enter still sends; but `!name` with no such
    /// prompt is not a message for the agent.
    pub(super) fn takes_keys(&self) -> bool {
        !self.items.is_empty() || self.kind == Kind::Prompts
    }

    pub(super) fn selected_item(&self) -> Option<&CompletionItem> {
        self.items.get(self.selected)
    }

    /// Down (`forward`) or up a row, round the ends.
    pub(super) fn step(&mut self, forward: bool) {
        let n = self.items.len().max(1);
        self.selected = if forward {
            (self.selected + 1) % n
        } else {
            self.selected.checked_sub(1).unwrap_or(n - 1)
        };
    }

    pub(super) fn select(&mut self, i: usize) {
        self.selected = i.min(self.items.len().saturating_sub(1));
    }
}

impl Composer {
    /// The files of the visible environment for `@` completion, loaded in the
    /// background on the first ask (or once stale).
    fn file_index(&mut self, cx: &mut Context<Self>) -> Option<Arc<Vec<String>>> {
        let env_path = self.frame.env.clone();
        if let Some((path, at, files)) = &self.file_index
            && *path == env_path
            && at.elapsed() < FILE_INDEX_TTL
        {
            return Some(files.clone());
        }
        if self.file_index_loading.as_ref() == Some(&env_path) {
            return None;
        }
        self.file_index_loading = Some(env_path.clone());
        // A server's environment: its files are listed over there, and
        // the answer fills the index (`server_files_message`).
        if crate::model::Remote::is_path(&env_path) {
            cx.emit(ComposerEvent::ListFiles(env_path));
            return None;
        }
        cx.spawn(async move |this, cx| {
            let p = env_path.clone();
            let files = cx
                .background_spawn(crate::guard::task(async move {
                    git::ls_files(&p).unwrap_or_default()
                }))
                .await;
            let _ = this.update(cx, |this, cx| this.set_file_index(env_path, files, cx));
        })
        .detach();
        None
    }

    /// The files of `env` arrived.
    pub fn set_file_index(&mut self, env: PathBuf, files: Vec<String>, cx: &mut Context<Self>) {
        if self.file_index_loading.as_ref() == Some(&env) {
            self.file_index_loading = None;
        }
        self.file_index = Some((env, Instant::now(), Arc::new(files)));
        // The popup may have been waiting for them.
        self.update_completion(cx);
    }

    /// The files of `env` could not be listed; the next `@` asks again.
    pub fn file_index_failed(&mut self, env: &Path, cx: &mut Context<Self>) {
        if self.file_index_loading.as_deref() != Some(env) {
            return;
        }
        self.file_index_loading = None;
        // A list that waits for them would say "Reading…" until the next key.
        if let Some(list) = self
            .completion
            .as_mut()
            .filter(|c| c.kind == Kind::Files && c.items.is_empty())
        {
            list.note = Some(t!("composer-files-failed"));
            cx.notify();
        }
    }

    /// The skills of the visible environment for `/` completion, read in the
    /// background (or by its server) on the first ask, or once stale. Claude
    /// Code and Workers AI read them, so they show before a session has said
    /// what it offers.
    fn skill_index(&mut self, source: SkillSource, cx: &mut Context<Self>) -> Option<SkillIndex> {
        let env_path = self.frame.env.clone();
        let cached = self
            .skill_index
            .as_ref()
            .filter(|i| i.env == env_path)
            .cloned();
        if cached
            .as_ref()
            .is_some_and(|i| i.at.elapsed() < FILE_INDEX_TTL)
        {
            return cached;
        }
        // An answer that never came (the connection went) is asked again.
        let asked = self
            .skill_index_loading
            .as_ref()
            .is_some_and(|(p, at)| *p == env_path && at.elapsed() < FILE_INDEX_TTL);
        if !asked {
            self.skill_index_loading = Some((env_path.clone(), Instant::now()));
            match source {
                SkillSource::Server => cx.emit(ComposerEvent::ListSkills(env_path)),
                SkillSource::Here => {
                    cx.spawn(async move |this, cx| {
                        let p = env_path.clone();
                        let skills = cx
                            .background_spawn(crate::guard::task(async move {
                                crate::agent::claude_ext::skill_choices(&p)
                            }))
                            .await;
                        let _ = this.update(cx, |this, cx| {
                            this.set_skill_index(env_path, skills, false, cx)
                        });
                    })
                    .detach();
                }
            }
        }
        // While they are read again, the last ones read for this environment.
        cached
    }

    /// The skills of `env` arrived. `mirrored`: only what this computer
    /// mirrors to servers, as the server could not say.
    pub fn set_skill_index(
        &mut self,
        env: PathBuf,
        skills: Vec<crate::agent::Choice>,
        mirrored: bool,
        cx: &mut Context<Self>,
    ) {
        if self
            .skill_index_loading
            .as_ref()
            .is_some_and(|(p, _)| *p == env)
        {
            self.skill_index_loading = None;
        }
        self.skill_index = Some(SkillIndex {
            env,
            at: Instant::now(),
            skills: Arc::new(skills),
            mirrored,
        });
        // The popup may have been waiting for them.
        self.update_completion(cx);
    }

    /// The server of `env` can't list its skills (too old, or away): what
    /// this computer mirrors there stands in, as before servers could.
    pub fn skill_index_failed(&mut self, env: &Path, cx: &mut Context<Self>) {
        if !self
            .skill_index_loading
            .as_ref()
            .is_some_and(|(p, _)| p == env)
        {
            return;
        }
        let env = env.to_path_buf();
        cx.spawn(async move |this, cx| {
            let skills = cx
                .background_spawn(crate::guard::task(async move {
                    crate::agent::mirror::mirrored_commands()
                }))
                .await;
            let _ = this.update(cx, |this, cx| this.set_skill_index(env, skills, true, cx));
        })
        .detach();
    }

    /// Closes the list until what is typed after its `@`, `/` or `!` changes.
    pub(super) fn dismiss_completion(&mut self) {
        let Some(list) = self.completion.take() else {
            return;
        };
        let draft = self.here().text.bare();
        self.dismissed = draft
            .get(list.token_start..list.token_end)
            .map(|token| (list.token_start, token.to_string()));
    }

    pub fn update_completion(&mut self, cx: &mut Context<Self>) {
        let was_open = self.completion.is_some();
        let said = self.completion.as_ref().and_then(|c| c.note.clone());
        self.completion = self.compute_completion(cx);
        // Closed with Escape, it stays closed while its token is as it was:
        // a caret move or a second Escape must not bring it back.
        let token = self.completion.as_ref().and_then(|c| {
            let draft = self.here().text.bare();
            Some((
                c.token_start,
                draft.get(c.token_start..c.token_end)?.to_string(),
            ))
        });
        if stays_closed(self.dismissed.as_ref(), token.as_ref()) {
            self.completion = None;
        } else {
            self.dismissed = None;
        }
        if let Some(c) = &self.completion {
            // It takes the place of the notes' list, which would stay open
            // unseen under it.
            self.notes_open = None;
            // A new list starts at its first row.
            self.completion_scroll
                .scroll_to_item(0, gpui::ScrollStrategy::Top);
            // Why it has no rows, once: the list never takes the focus.
            if let Some(note) = c.note.clone().filter(|n| said.as_ref() != Some(n)) {
                cx.emit(ComposerEvent::Announce(note));
            }
        }
        if was_open || self.completion.is_some() {
            cx.notify();
        }
    }

    fn compute_completion(&mut self, cx: &mut Context<Self>) -> Option<Completion> {
        if !self.frame.has_projects {
            return None;
        }
        let draft = self.here().text.bare();
        let token_end = draft.head();
        // `!` starting the draft: saved prompts, the rest of the line filtering them.
        if let Some(query) = draft.strip_prefix('!')
            && !query.contains('\n')
        {
            return Some(self.prompt_completion(query, &draft));
        }
        let (token_start, token) = draft.token()?;
        if token.is_empty() {
            return None;
        }
        // `/cmd` as the only token: the agent's own reported commands.
        if token_start == 0
            && let Some(name) = token.strip_prefix('/')
        {
            if name.contains(char::is_whitespace) {
                return None;
            }
            let items = self.command_items(&name.to_lowercase(), cx);
            let total = items.len();
            let note = items
                .is_empty()
                .then(|| self.no_commands(name.is_empty(), cx));
            return Some(Completion {
                token_start,
                token_end,
                kind: Kind::Commands,
                items: items.into(),
                total,
                selected: 0,
                note,
            });
        }
        // `@path` in any token: the environment's files.
        if let Some(prefix) = token.strip_prefix('@') {
            let files = self.file_index(cx);
            let (items, total) = match &files {
                Some(files) => file_items(files, &prefix.to_lowercase()),
                None => (Vec::new(), 0),
            };
            let note = items.is_empty().then(|| match &files {
                None => t!("composer-files-reading"),
                Some(files) if files.is_empty() => t!("composer-files-none"),
                Some(_) => t!("composer-files-no-match"),
            });
            return Some(Completion {
                token_start,
                token_end,
                kind: Kind::Files,
                items: items.into(),
                total,
                selected: 0,
                note,
            });
        }
        None
    }

    /// What the `/` list says when it has no rows. `bare`: only the slash is
    /// typed.
    fn no_commands(&self, bare: bool, cx: &App) -> SharedString {
        let known = self
            .frame
            .thread
            .as_ref()
            .is_some_and(|t| t.read(cx).commands_known());
        let read = self
            .skill_index
            .as_ref()
            .is_some_and(|i| i.env == self.frame.env);
        if self.frame.skills.is_some() && !read {
            t!("composer-commands-reading")
        } else if bare && !known {
            // Codex, Droid and the like say what they offer once they run.
            t!("composer-commands-later", agent = self.frame.agent.label())
        } else {
            t!("composer-commands-no-match")
        }
    }

    /// The saved prompts matching `query`, for a draft that starts with `!`.
    fn prompt_completion(&self, query: &str, draft: &str) -> Completion {
        let ranked = crate::prompts::ranked(&self.prompts, query);
        let total = ranked.len();
        let typed = query.trim().to_lowercase();
        let items: Vec<CompletionItem> = ranked
            .into_iter()
            .take(COMPLETION_MAX)
            .map(|i| {
                let p = &self.prompts[i];
                let first = p
                    .text
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .unwrap_or("")
                    .trim();
                CompletionItem {
                    label: format!("!{}", p.name).into(),
                    detail: Some(first.to_string().into()),
                    // Past the `!`.
                    matched: find_ignoring_case(&p.name, &typed)
                        .map(|r| r.start + 1..r.end + 1)
                        .into_iter()
                        .collect(),
                    source: None,
                    icon: p.pinned.then_some("pin"),
                    insert: p.text.clone(),
                    prompt: Some(i),
                }
            })
            .collect();
        let note = items.is_empty().then(|| {
            if self.prompts.is_empty() {
                t!("composer-prompts-none")
            } else {
                t!("composer-prompts-no-match")
            }
        });
        Completion {
            token_start: 0,
            token_end: draft.len(),
            kind: Kind::Prompts,
            items: items.into(),
            total,
            selected: 0,
            note,
        }
    }

    /// The commands matching `name` (lowercase), all of them: `/stage`, the
    /// session's own, and the skills where its agent reads them.
    fn command_items(&mut self, name: &str, cx: &mut Context<Self>) -> Vec<CompletionItem> {
        let agent = self.frame.agent.label();
        let thread = self.frame.thread.clone();
        let skills = self.frame.skills.and_then(|s| self.skill_index(s, cx));
        let (reported, known): (&[crate::agent::Choice], bool) = match &thread {
            Some(t) => (t.read(cx).commands(), t.read(cx).commands_known()),
            None => (&[], false),
        };
        // `/stage` needs a session to know its files; an agent's own `stage` wins.
        let stage = (thread.is_some() && !reported.iter().any(|c| c.name == "stage")).then(|| {
            crate::agent::Choice {
                id: "stage".into(),
                name: "stage".into(),
                description: Some(t!("composer-command-stage").into()),
            }
        });
        // What this computer mirrored to a server guesses at what a session
        // there has: once the session said, its own list counts.
        let skills = skills.filter(|s| !(s.mirrored && known));
        let skills = skills.as_ref().map_or(&[][..], |s| s.skills.as_slice());
        command_choices(stage.as_ref(), skills, reported, name)
            .into_iter()
            .map(|(c, source, matched)| CompletionItem {
                label: format!("/{}", c.name).into(),
                detail: c.description.clone().map(SharedString::from),
                // Past the slash.
                matched: matched
                    .into_iter()
                    .map(|r| r.start + 1..r.end + 1)
                    .collect(),
                source: Some(match source {
                    // l10n: the app's own name
                    Source::Arakun => "Arakun".into(),
                    Source::Skill => t!("composer-source-skill"),
                    Source::Agent => agent.into(),
                }),
                icon: None,
                insert: format!("/{} ", c.name),
                prompt: None,
            })
            .collect()
    }

    pub(super) fn accept_completion(&mut self, cx: &mut Context<Self>) {
        let Some(comp) = self.completion.take() else {
            return;
        };
        let Some(item) = comp.items.get(comp.selected) else {
            return;
        };
        if let Some(p) = item.prompt.and_then(|i| self.prompts.get_mut(i)) {
            p.uses += 1;
            p.last_used = model::unix_now();
            crate::prompts::store(&self.prompts);
        }
        let draft = &mut self.here_mut().text;
        // Completing in the middle of the text, before a space: no second space.
        let spaced = draft[comp.token_end.min(draft.len())..].starts_with(char::is_whitespace);
        let insert = if spaced {
            item.insert.trim_end_matches(' ')
        } else {
            item.insert.as_str()
        };
        draft.replace(comp.token_start..comp.token_end, insert);
        self.changed(cx);
        cx.notify();
    }
}

/// Whether a list closed with Escape stays closed: only while the token it
/// was for (`dismissed`) is still the one being typed (`token`).
fn stays_closed(dismissed: Option<&(usize, String)>, token: Option<&(usize, String)>) -> bool {
    dismissed.is_some() && dismissed == token
}

/// Where `needle` (lowercase) is in `text`, whatever its case. `None` when
/// lowering `text` moves its bytes, where the range would point elsewhere.
fn find_ignoring_case(text: &str, needle: &str) -> Option<std::ops::Range<usize>> {
    if needle.is_empty() {
        return None;
    }
    let lower = text.to_lowercase();
    let start = lower.find(needle)?;
    let range = start..start + needle.len();
    (lower.len() == text.len()
        && text.is_char_boundary(range.start)
        && text.is_char_boundary(range.end))
    .then_some(range)
}

/// The files matching `prefix` (lowercase): names that start with it first,
/// then paths that contain it, shorter ones first. With them, how many match
/// in all. A row shows the file's name before its folder, so a deep path
/// never hides which file it is.
fn file_items(files: &[String], prefix: &str) -> (Vec<CompletionItem>, usize) {
    let mut scored: Vec<(u8, usize, &String)> = files
        .iter()
        .filter_map(|f| {
            if prefix.is_empty() {
                return Some((2, f.len(), f));
            }
            let lower = f.to_lowercase();
            let name = f.rsplit('/').next().unwrap_or(f);
            if name.to_lowercase().starts_with(prefix) {
                Some((0, f.len(), f))
            } else if lower.contains(prefix) {
                Some((1, f.len(), f))
            } else {
                None
            }
        })
        .collect();
    scored.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then_with(|| a.2.cmp(b.2)));
    let total = scored.len();
    let items = scored
        .into_iter()
        .take(COMPLETION_MAX)
        .map(|(_, _, f)| {
            let (folder, name) = f.rsplit_once('/').unwrap_or(("", f));
            CompletionItem {
                label: name.to_string().into(),
                detail: (!folder.is_empty()).then(|| folder.to_string().into()),
                matched: find_ignoring_case(name, prefix).into_iter().collect(),
                source: None,
                icon: Some(super::paste::file_icon(Path::new(f))),
                insert: format!("@{f} "),
                prompt: None,
            }
        })
        .collect();
    (items, total)
}

/// The skills an environment's agents read, as `/` completion has them.
#[derive(Clone)]
pub(in crate::shell) struct SkillIndex {
    env: PathBuf,
    at: Instant,
    skills: Arc<Vec<crate::agent::Choice>>,
    /// Only what this computer mirrors to servers: the server could not say.
    mirrored: bool,
}

/// Where a `/` command comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    /// Arakun's own `/stage`.
    Arakun,
    /// A skill read from the environment's folders.
    Skill,
    /// What the session reported.
    Agent,
}

/// A description is searched from this many letters on: one or two are in
/// nearly every description.
const DESCRIPTION_FROM: usize = 3;

/// The `/` commands matching `name` (lowercase), each name once, with the
/// bytes of the name that matched. A bare `/` lists them as they come:
/// `stage`, then the skills read from the environment's folders, the
/// project's first, then what the session reported. The session's list is
/// long with plugins, and would show none of the project's skills first.
///
/// With letters typed the best match comes first, as in the palette: the
/// name itself, a name that starts with them, a word in it that does, any
/// other part of it, the first letters of its words (`dr` for
/// `design-review`), its letters in order, then the description. When
/// nothing matches, one typing slip is let through.
fn command_choices<'a>(
    stage: Option<&'a crate::agent::Choice>,
    skills: &'a [crate::agent::Choice],
    reported: &'a [crate::agent::Choice],
    name: &str,
) -> Vec<(
    &'a crate::agent::Choice,
    Source,
    Vec<std::ops::Range<usize>>,
)> {
    use crate::palette::rank;
    let mut seen = std::collections::HashSet::new();
    let all: Vec<_> = stage
        .into_iter()
        .map(|c| (c, Source::Arakun))
        .chain(skills.iter().map(|c| (c, Source::Skill)))
        .chain(reported.iter().map(|c| (c, Source::Agent)))
        .filter(|(c, _)| seen.insert(c.name.to_lowercase()))
        .collect();
    if name.is_empty() {
        return all.into_iter().map(|(c, s)| (c, s, Vec::new())).collect();
    }
    // A pasted path (`/usr/bin/env`) is a message, not a search: only a name
    // that starts with it is offered, so Enter still sends it.
    if name.contains('/') {
        return all
            .into_iter()
            .filter(|(c, _)| c.name.to_lowercase().starts_with(name))
            .map(|(c, s)| {
                (
                    c,
                    s,
                    find_ignoring_case(&c.name, name).into_iter().collect(),
                )
            })
            .collect();
    }
    let described = name.chars().count() >= DESCRIPTION_FROM;
    let detail = |c: &'a crate::agent::Choice| -> &'a str {
        match &c.description {
            Some(d) if described => d,
            _ => "",
        }
    };
    let mut hits: Vec<_> = all
        .iter()
        .filter_map(|&(c, s)| {
            let hit = rank::score_row(&c.name, detail(c), name);
            let short = initials(&c.name, name)
                .filter(|_| hit.as_ref().is_none_or(|h| h.score < INITIALS_SCORE));
            let (score, ranges) = match (short, hit) {
                (Some(ranges), _) => (INITIALS_SCORE, ranges),
                (None, Some(hit)) => (hit.score, hit.ranges),
                (None, None) => return None,
            };
            // `/review` is `review` before `review-pr`, whichever list had it first.
            let whole = if c.name.to_lowercase() == name {
                1000
            } else {
                0
            };
            Some((score + whole, c, s, ranges))
        })
        .collect();
    if hits.is_empty() {
        hits = all
            .iter()
            .filter_map(|&(c, s)| {
                let hit = rank::score_slips(&c.name, detail(c), name)?;
                Some((hit.score, c, s, hit.ranges))
            })
            .collect();
    }
    // Stable: equal matches stay in the order of a bare `/`.
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    hits.into_iter().map(|(_, c, s, r)| (c, s, r)).collect()
}

/// What a match by initials scores: under the typed letters in one piece
/// near the start of a name (`rank::score_row` gives those 100 and more),
/// over its scattered letters and the description.
const INITIALS_SCORE: i32 = 95;

/// The first letters of words of `name` next to each other that spell
/// `typed` (lowercase, two letters or more), as their bytes in `name`: `dr`
/// in `design-review`, `cc` in `next-cache-components`.
fn initials(name: &str, typed: &str) -> Option<Vec<std::ops::Range<usize>>> {
    let want: Vec<char> = typed.chars().collect();
    if want.len() < 2 {
        return None;
    }
    let mut before = None;
    let firsts: Vec<(usize, char)> = name
        .char_indices()
        .filter(|&(_, c)| {
            let first = c.is_alphanumeric() && !before.is_some_and(char::is_alphanumeric);
            before = Some(c);
            first
        })
        .collect();
    firsts.windows(want.len()).find_map(|run| {
        run.iter()
            .zip(&want)
            .all(|((_, c), w)| c.to_lowercase().eq(std::iter::once(*w)))
            .then(|| run.iter().map(|&(at, c)| at..at + c.len_utf8()).collect())
    })
}

/// Whether the agent of `session` in `env` sees the skills on this computer,
/// so `/` completion may offer them. A server's environment or project, a
/// sandbox and a headless session each see other files: there only the
/// commands the session reports count. `sandboxed` is the running session's
/// own state: the project's switch applies only to sessions started after it.
pub(in crate::shell) fn host_skills_reach(
    project: &Project,
    env: &Environment,
    session: Option<&str>,
    sandboxed: Option<bool>,
) -> bool {
    env.remote.is_none()
        && !project.is_remote()
        && !sandboxed.unwrap_or(project.sandbox)
        && !session.is_some_and(crate::headless::shown)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Remote;

    #[test]
    fn a_bare_slash_shows_the_folder_skills_before_the_long_session_list() {
        let choice = |name: &str| crate::agent::Choice {
            id: name.into(),
            name: name.into(),
            description: None,
        };
        let stage = choice("stage");
        let skills = [choice("lfg"), choice("tdd")];
        // A session with plugins reports many, the project's skills among them.
        let mut reported: Vec<_> = (0..20).map(|i| choice(&format!("plugin:{i}"))).collect();
        reported.push(choice("LFG"));
        let names = |name: &str| -> Vec<String> {
            command_choices(Some(&stage), &skills, &reported, name)
                .into_iter()
                .map(|(c, _, _)| c.name.clone())
                .collect()
        };
        let bare = names("");
        // All of them, for the list to count and scroll: `LFG` is `lfg` again.
        assert_eq!(bare.len(), 1 + 2 + 20);
        assert_eq!(bare[..4], ["stage", "lfg", "tdd", "plugin:0"]);
        // Each name once, whichever list had it first.
        assert_eq!(names("lf"), ["lfg"]);
        assert_eq!(names("plugin:19"), ["plugin:19"]);
    }

    fn described(name: &str, description: &str) -> crate::agent::Choice {
        crate::agent::Choice {
            id: name.into(),
            name: name.into(),
            description: (!description.is_empty()).then(|| description.into()),
        }
    }

    /// The names `typed` finds among `skills`, best first.
    fn found(skills: &[crate::agent::Choice], typed: &str) -> Vec<String> {
        command_choices(None, skills, &[], typed)
            .into_iter()
            .map(|(c, _, _)| c.name.clone())
            .collect()
    }

    #[test]
    fn a_command_is_found_by_any_part_of_its_name() {
        let skills = [
            described("code-review", ""),
            described("plugin:review", ""),
            described("preview", ""),
            described("review-pr", ""),
            described("review", ""),
            described("deploy", ""),
        ];
        // The name itself, a name that starts with it, a word in a name that
        // does (the nearer the start the better), then inside a word.
        assert_eq!(
            found(&skills, "review"),
            [
                "review",
                "review-pr",
                "code-review",
                "plugin:review",
                "preview"
            ]
        );
        // The letters that matched are marked, in the name's own bytes.
        let marks = command_choices(None, &skills, &[], "review");
        assert_eq!(marks[2].2, [std::ops::Range { start: 5, end: 11 }]);
    }

    #[test]
    fn letters_in_order_and_initials_find_a_name() {
        let skills = [
            described("design-review", ""),
            described("next-cache-components", ""),
            described("deploy", ""),
        ];
        let hits = command_choices(None, &skills, &[], "desrev");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0.name, "design-review");
        assert_eq!(hits[0].2, [0..3, 7..10]);
        // The first letters of its words, also from a later word on.
        assert_eq!(found(&skills, "ncc"), ["next-cache-components"]);
        assert_eq!(found(&skills, "cc"), ["next-cache-components"]);
        let hits = command_choices(None, &skills, &[], "dr");
        assert_eq!(hits[0].0.name, "design-review");
        assert_eq!(hits[0].2, [0..1, 7..8]);
        // Letters spread too thin mean nothing.
        assert_eq!(found(&skills, "dgw"), Vec::<String>::new());
    }

    #[test]
    fn letters_in_one_piece_come_before_initials() {
        let skills = [described("design-review", ""), described("draft", "")];
        assert_eq!(found(&skills, "dr"), ["draft", "design-review"]);
    }

    #[test]
    fn a_description_finds_a_skill_after_the_names_from_three_letters() {
        let skills = [
            described("lfg", "Take a task to a ready pull request"),
            described("request-review", "Ask someone to look"),
            described("tdd", "Build or fix test-first"),
        ];
        assert_eq!(found(&skills, "request"), ["request-review", "lfg"]);
        // Found by its description, a row marks nothing in its name.
        assert!(
            command_choices(None, &skills, &[], "request")[1]
                .2
                .is_empty()
        );
        // Two letters are in nearly every description: names only.
        assert_eq!(found(&skills, "re"), ["request-review"]);
        assert_eq!(found(&skills, "to"), Vec::<String>::new());
    }

    #[test]
    fn one_typing_slip_still_finds_a_command_when_nothing_else_matches() {
        let skills = [described("review", ""), described("deploy", "")];
        assert_eq!(found(&skills, "reveiw"), ["review"]);
        assert_eq!(found(&skills, "zzzz"), Vec::<String>::new());
    }

    #[test]
    fn a_pasted_path_matches_only_the_start_of_a_name() {
        let skills = [
            described("bin", "Runs /usr/bin/env"),
            described("usr/bin", ""),
        ];
        // Enter must still send `/usr/local/bin`, so nothing loose matches it.
        assert_eq!(found(&skills, "usr/local"), Vec::<String>::new());
        assert_eq!(found(&skills, "usr/b"), ["usr/bin"]);
    }

    #[test]
    fn the_command_list_keeps_every_match() {
        let skills: Vec<_> = (0..300)
            .map(|i| described(&format!("skill-{i:03}"), ""))
            .collect();
        assert_eq!(found(&skills, "").len(), 300);
        assert_eq!(found(&skills, "skill").len(), 300);
        // Equal matches stay in the order they were read.
        assert_eq!(found(&skills, "skill")[..2], ["skill-000", "skill-001"]);
    }

    #[test]
    fn the_list_shows_more_rows_where_there_is_room() {
        assert_eq!(rows_for(240.), 4);
        assert_eq!(rows_for(600.), 8);
        assert_eq!(rows_for(900.), 12);
        assert_eq!(rows_for(2000.), 14);
    }

    #[test]
    fn a_command_says_where_it_comes_from() {
        let choice = |name: &str| crate::agent::Choice {
            id: name.into(),
            name: name.into(),
            description: None,
        };
        let stage = choice("stage");
        let (skills, reported) = ([choice("lfg")], [choice("lfg"), choice("resume")]);
        let from: Vec<_> = command_choices(Some(&stage), &skills, &reported, "")
            .into_iter()
            .map(|(c, source, _)| (c.name.as_str(), source))
            .collect();
        assert_eq!(
            from,
            [
                ("stage", Source::Arakun),
                // A skill the session also reports is the project's skill.
                ("lfg", Source::Skill),
                ("resume", Source::Agent),
            ]
        );
    }

    #[test]
    fn host_skills_stay_with_agents_on_this_computer() {
        let reach = |p: &Project, session: Option<&str>, sandboxed: Option<bool>| {
            host_skills_reach(p, &p.environments[0], session, sandboxed)
        };
        let mut project =
            crate::state::new_project(std::path::Path::new("/tmp/arakun-skills-test"));
        assert!(reach(&project, None, None));
        assert!(reach(&project, Some("s-local"), Some(false)));

        crate::headless::set_shown("s-headless", true);
        assert!(!reach(&project, Some("s-headless"), None));
        crate::headless::set_shown("s-headless", false);

        // A running session keeps the sandbox it started with.
        assert!(!reach(&project, Some("s-local"), Some(true)));
        project.sandbox = true;
        assert!(!reach(&project, None, None));
        assert!(reach(&project, Some("s-local"), Some(false)));
        project.sandbox = false;

        project.environments[0].remote = Some(Remote {
            server: "s1".into(),
            machine: "box".into(),
            place: "/srv/app".into(),
        });
        assert!(!reach(&project, None, None));

        let remote = crate::state::new_project(&Remote::project_path("s1/app"));
        assert!(!reach(&remote, None, None));
    }

    #[test]
    fn names_that_start_with_the_prefix_come_first() {
        let files = ["src/lib.rs", "src/shell/composer.rs", "composer.md"].map(String::from);
        let (items, total) = file_items(&files, "comp");
        let rows: Vec<_> = items
            .iter()
            .map(|i| (i.label.as_ref(), i.detail.as_deref(), i.insert.as_str()))
            .collect();
        // The name, then the folder; the whole path is what goes in the draft.
        assert_eq!(
            rows,
            [
                ("composer.md", None, "@composer.md "),
                ("composer.rs", Some("src/shell"), "@src/shell/composer.rs "),
            ]
        );
        assert_eq!(total, 2);
        // The typed letters are marked in the name.
        assert_eq!(items[0].matched, [std::ops::Range { start: 0, end: 4 }]);
    }

    #[test]
    fn a_match_in_the_folder_marks_nothing_in_the_name() {
        let files = ["src/shell/view.rs"].map(String::from);
        let (items, _) = file_items(&files, "shell");
        assert_eq!(items[0].label.as_ref(), "view.rs");
        assert!(items[0].matched.is_empty());
    }

    #[test]
    fn the_list_keeps_fifty_matches_and_counts_them_all() {
        let files: Vec<String> = (0..120).map(|i| format!("src/part{i:03}.rs")).collect();
        let (items, total) = file_items(&files, "part");
        assert_eq!((items.len(), total), (COMPLETION_MAX, 120));
    }

    #[test]
    fn the_mark_follows_the_letters_whatever_their_case() {
        assert_eq!(find_ignoring_case("Composer.rs", "comp"), Some(0..4));
        assert_eq!(find_ignoring_case("view.rs", "comp"), None);
        assert_eq!(find_ignoring_case("view.rs", ""), None);
        // Lowering "İ" changes its length: no mark rather than a wrong one.
        assert_eq!(find_ignoring_case("İcomp.rs", "comp"), None);
    }

    #[test]
    fn a_list_closed_with_escape_stays_closed_until_its_token_changes() {
        let at = |start: usize, text: &str| (start, text.to_string());
        let closed = at(8, "@zz");
        // The same token, after a second Escape or a caret move.
        assert!(stays_closed(Some(&closed), Some(&at(8, "@zz"))));
        // One more letter, another word, or no token at all.
        assert!(!stays_closed(Some(&closed), Some(&at(8, "@zzz"))));
        assert!(!stays_closed(Some(&closed), Some(&at(0, "@zz"))));
        assert!(!stays_closed(Some(&closed), None));
        // Nothing was closed.
        assert!(!stays_closed(None, Some(&at(8, "@zz"))));
        assert!(!stays_closed(None, None));
    }

    #[test]
    fn a_list_without_rows_leaves_enter_to_the_message_but_not_after_a_bang() {
        let list = |kind| Completion {
            token_start: 0,
            token_end: 1,
            kind,
            items: Vec::new().into(),
            total: 0,
            selected: 0,
            note: Some("…".into()),
        };
        assert!(!list(Kind::Files).takes_keys());
        assert!(!list(Kind::Commands).takes_keys());
        // `!name` with no such prompt is not a message for the agent.
        assert!(list(Kind::Prompts).takes_keys());
    }
}
