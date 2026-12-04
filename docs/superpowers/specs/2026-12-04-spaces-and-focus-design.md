# Spaces and focus: sessions for work that is not code

## Why

Arakun only runs sessions in git projects, and every agent is told it is coding.
People also use the same agents for research, writing, planning and plain
conversation: they then have to `git init` a folder, get a git worktree per session,
and see a Changes panel, branch names and pull request watch that mean nothing there.
The Workers AI loop opens its system prompt with "You are a coding agent".

## What

Two parts, and one built-in place that uses both.

- **Space**: a plain folder Arakun keeps like a project, without git. It has one
  environment, the folder itself, and every session runs there. No git worktrees,
  Changes panel, branch naming, pull request or CI watch, base branch or check
  command. Sandbox, secrets, notes, memory and automations work as in a project.
- **Focus**: what a session is for: Code (today's behavior), Talk, Research, Write or
  Plan. It picks the text Arakun adds to the agent's instructions and the default
  permission level. A project defaults to Code, a space to Talk; the new session
  composer lets you change it before the first prompt.
- **Chats**: a built-in space in the data folder (`paths::CHATS`), shown as "Chats" in
  the sidebar, so a conversation is one click away, even with no project added.

### Focus in detail

| Focus | Added to the agent's instructions | Default permissions |
| --- | --- | --- |
| Code | Today's hint, unchanged | Unchanged |
| Talk | Talk with the user; answer directly; use tools only when asked or clearly needed | Ask before edits |
| Research | Search and read sources, cite them, write findings to a file in the folder when long | Ask before edits |
| Write | Draft and revise documents in the folder; keep the user's voice | Edits allowed in the folder |
| Plan | Break work down, weigh options, write the plan to a file | Read-only (plan mode where the agent has one) |

The Arakun CLI hint, memory and secrets hint still go in for every focus. The
artifacts note writes to `artifacts/` in the space as it does in a project.

## Approaches

- **Spaces + focus** (chosen): fits work that has files of its own (a folder of
  notes, a manuscript) as well as quick chats, and keeps today's coding flow as the
  Code focus.
- **Quick chats only**: smallest, but a chat can't work in your own folder of
  documents.
- **Focus inside git projects only**: still needs a repository and makes a git
  worktree per session, which is noise for anything that isn't code.

## Constraints

- **Where code lives**: `Focus` and its hint text in `core/src/agent/focus.rs`, used by
  `launch::agent_hint`, `thread.rs` (Claude's appended system prompt) and
  `workers_ai::system_prompt`. `ProjectKind` and the git-free paths in `src/`.
- **Storage**: `ProjectState.kind` and `SessionState.focus`, both `#[serde(default)]`
  so old `state.json` files load as Repo and Code. `paths::CHATS` for the Chats folder;
  regenerate the storage tables.
- **Interface**: new words "space" and "focus" go in GLOSSARY.md and the interface
  words table in CONTRIBUTING.md; every string through `t!`; the focus picker is a
  chip in the composer like the model and effort chips.
- **Platforms**: nothing platform-specific; the sandbox already works on a plain folder.
- **Optional parts**: in every build; no new cargo feature (the change is small and
  touches the session model all builds share).
- **Server and phone**: `arakun-server` keeps git projects only for now; the phone
  shows a space's sessions like any other.
- **Privacy**: no new network calls; chats are stored like other sessions (private
  files), noted in `docs/privacy.md` and `docs/storage-and-env.md`.

## Not in scope

- Spaces on `arakun-server` and cloud environments.
- Custom focuses written by the user (a later step: a focus as a file of instructions).
- Turning a space into a git project or back.

## Decided while building

- **Talk, not Chat.** The words table retires "chat" for "session"; a focus named Chat
  would blur the two, and `words_lint` refuses it.
- **Chats keeps its name.** The built-in space is called Chats, as asked: a proper name,
  on the words lint's allow-list and in the glossary. Its action is New chat.
- **Chats can be removed** like any project; the next New chat makes it again, with
  its folder as it was. Simpler than a project that can't be removed.
- **Default permissions wait.** Each agent names its permission levels its own way;
  mapping a focus onto them (Plan to Claude's plan mode, for one) is its own change.
  The focus text alone steers the agent for now.
- **Where the agent hears it.** Claude in its appended system prompt; Workers AI in
  `session/new`'s `_meta`, which words its own prompt; the others in the hidden
  first-prompt hint, next to the drawing note. No launch command changes.

## Decisions left to the builder

- Whether a space shows under Projects with its own icon or in a section of its own;
  start under Projects.
- The exact wording of each focus hint, tuned with `bench` agent runs.
