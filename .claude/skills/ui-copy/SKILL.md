---
name: ui-copy
description: Write or review user-facing strings (labels, tooltips, errors, notices, settings, empty states) in Arakun's plain voice using glossary terms and `t!`.
---

# Write the words in the interface

The voice comes from page 03 of the brand book, the Doop canvas
[Brandbook](https://doop.arakun.dev/c/bnj8ZjYM5d?frame=HGDvd7_Fke):
"Say what happened. Then stop." If this file and the canvas disagree, the
canvas is right; read it with `get_frame` on frame `HGDvd7_Fke` and update
this file. For logos, colors and pages outside the app, use the `arakun-brand`
skill. For how a view looks, use `ui-change`.

## The four rules

1. **Plain words.** Write for someone who reads English as a third language,
   at 2 a.m. Drop jargon you can drop. No idioms, no puns, no slang.
2. **Short sentences.** One idea each. If a sentence needs a semicolon, make
   it two.
3. **Facts before feelings.** Who did what, where, and what the person can do
   now. No cheering, no vague apologies, no blame.
4. **Name the thing.** Use real names: `Opus 5.5`, `env/brave-otter`,
   `arakun open`, `#1601`. Never "your AI", "the agent" when you know which,
   or "something".

## One word per thing

Use the glossary under "Words in the interface" in CONTRIBUTING.md. The words
you will need most:

| Say | Not |
| --- | --- |
| environment | worktree (say "git worktree" only to explain what it is on disk) |
| session | chat, conversation |
| notice | notification, alert (a desktop notification keeps its name) |
| palette | Go to, Find anything |
| item | extension, tool (in the Marketplace) |
| place | target, host |
| checks | CI (GitHub's checks on a pull request) |

`src/words_lint.rs` fails the tests on a retired word in a string with a space
in it. Fix the word. Only add to its allow-list when the phrase names
something else, such as "git worktree".

When you add a new kind of thing to the app, choose its name once, use it
everywhere, and add it to the glossary in the same pull request.

## Where the words go

The desktop app's English lives in `locales/en.arb`, not in the Rust code.
The steps are under "Words in other languages" in CONTRIBUTING.md; in short:

- Write the string in `locales/en.arb` under a key that starts with its area
  (`settings-language-title`), next to that area's other keys. Add an
  `"@key"` whose `description` says where it shows and what a translator
  needs: what a `{name}` holds, whether a word is a button or a title.
- Show it with `t!("key")` or `t!("key", count = n, name = value)`. Counts
  and names go in the message as ICU (`{name}`,
  `{count, plural, one {# file} other {# files}}`), never through `format!`
  or by gluing strings together: other languages change the word order.
- When you reword a string, keep its key if the meaning is the same (a
  typo, a better word); the translations still fit. Give it a new key when
  the meaning changes, so no language keeps showing the old one.
- Never edit `locales/<language>.arb`. POEditor exports those files; fix a
  translation there.
- Text that stays English (a git word, a command) carries an
  `// l10n: …` comment saying why. `src/l10n_lint.rs` fails on other prose
  written inline.

## Recipes

### Buttons and menu items

- A verb and its object, in sentence case: `Open pull request`,
  `Delete environment`, `Run check`. Not `OK`, `Submit`, `Yes`, or `Let's go!`.
- The label says what happens on click. If it opens a dialog or picker that
  asks for more, end it with `…`: `Choose folder…`, `Add project…`.
- The confirm button repeats the verb of the question. `Delete environment?`
  gets `Delete` and `Cancel`, never `OK`.
- One primary button per view. The others are plain.

### Tooltips

- Name the action, then the shortcut in brackets: `Reset zoom (Ctrl+0)`.
- Say what an icon-only button does, not what it is: `Remove from the
  sidebar`, not `Trash icon`.
- A fragment is fine. No period at the end of a fragment. Keep it under about
  eight words.
- A tooltip adds a fact the label does not have, such as a side effect:
  `Stop @bot. Nothing is posted`.

### Placeholders

- Show what to type, or a real example: `Ask an agent…`, `main`,
  `https://github.com/owner/repo`.
- Never put the only instruction in a placeholder. It goes away when the
  person types. Use a label for what the field is.

### Empty states

- Say what is missing, then how to get it, in one or two sentences:
  `No folders yet. Add a folder to start sessions there.`
- `No … yet` when the person can add one; `No … in this project` when it
  comes from somewhere else.
- When a filter or search hides everything, say so and offer a way out:
  `No decision matches. Try a file, a word or a login.`
- No mascot jokes, no "Nothing to see here!".

### Errors

Say what failed, why if you know, and what to do now.

- Start with `Could not` + the action: `Could not archive the environment`.
  Use `Could not`, not `Couldn't`, `Failed to`, `Unable to` or `Cannot`.
  `Can't reach {host}` is fine for a connection.
- Then the cause in the person's terms, after a colon or as a new sentence:
  `Can't reach p.dev: timed out`.
- Then the next step, if there is one: `Sign in to GitHub again.`
- Pass on the real error text from git, gh or the OS when it helps, after the
  sentence: `Could not push: {e}`. Do not hide it behind "Something went
  wrong".
- No `Oops`, no `Sorry`, no `Please try again later`. If a retry helps, give a
  `Try again` button.
- Never blame the person: `The token has expired`, not `You entered a bad
  token`.

### Notices and phone notifications

- Agent, place, what happened or what it needs:
  `Opus 5.5 needs an answer in env/brave-otter.`
  `Droid finished in env/quiet-heron. 12 files changed.`
- Put the name people scan for first. Numbers as digits.
- A notice that needs action ends with what to do, or carries a button that
  does it.

### Confirm dialogs

- The title is the question with the real name: `Delete env/brave-otter?`
- The body says what is lost and what is kept, as facts:
  `Its 3 sessions and their terminals close. The branch stays on GitHub.`
- Ask only before something that cannot be undone. Prefer an Undo afterwards
  to a question before.

### Progress and status

- Progress is a verb in `-ing` with `…`: `Checking your sign-in…`,
  `Asking the MCP Registry…`. Name who is being asked.
- A state is a dot plus a word, never color alone: `Passed`, `Failed`,
  `Running`, `Merged`, `Draft`, `Needs you`.
- Done is a fact with a number: `3 files changed`, `Archived 4 sessions`.

### Settings

- The label is a noun or a short verb phrase: `Reduce motion`,
  `Check command`.
- The help line says what changes when it is on, not that it "allows" or
  "enables" something: `Agents start in this folder.`
- Say who it affects when it is not obvious: `Only on this device: the team
  is not told`.

## Form

- Sentence case everywhere: labels, titles, tabs, menus. Proper names keep
  their case (`GitHub`, `Opus 5.5`, `Marketplace`).
- Periods end full sentences. Labels, tooltips and titles that are fragments
  have none.
- No exclamation marks. No emoji or Unicode symbols as icons.
- Use `…` (one character), not `...`. Use `›` between menu levels:
  `Settings › Tabs`.
- Shortcuts follow the platform: `Ctrl+K` on Linux and Windows, `⌘K` on
  macOS. Build them with `keymap::key_labels`, not by hand.
- Code, paths, commands and branch names are written as they are, in mono
  where the view supports it: `env/brave-otter`, `arakun open`.
- Plurals: write both forms, don't use `(s)`. `1 file`, `3 files`.
- Address the person as "you" only when you need to. Arakun speaks of itself
  by name ("Arakun could not open its window"), never "we" or "I".

## Do and don't

| Do | Don't |
| --- | --- |
| Opus 5.5 finished in env/brave-otter. 3 files changed. | Awesome!! Your AI agent has successfully completed its amazing task! |
| The relay is offline. Your phone reconnects when it is back. | Oops! Something went wrong. Please try again later. |
| Open pull request | Let's ship it! |
| Could not push env/brave-otter: the remote rejected it. Pull first. | Push failed. |
| No branches yet | Looks like it's pretty empty in here 👀 |
| Delete 2 environments? | Are you sure? |
| Checks failed on #1601 | CI is red |

## The phone page and the Expo app

The same rules hold. The Expo app, on phones and as the phone page, uses the
same words as the desktop app for the same thing: if the desktop says
`environment`, so does the phone. Check the strings in `mobile/` by eye;
`words_lint` only reads the Rust sources.

## Check your work

Before you hand over, read every string you added or changed aloud and check:

1. It names the real thing (agent, environment, file, number), not "it".
2. Each sentence holds one idea. No semicolons, no exclamation marks.
3. Buttons are verbs that say what happens. Confirm buttons repeat the verb.
4. Errors say what failed and what to do next, without blame or apology.
5. The words match the glossary, and `cargo test --locked
   --no-default-features --features extras words_lint` passes (Rust strings only).
6. Every new string has a key and an `"@key"` description in `locales/en.arb`,
   and `cargo test --locked --no-default-features --features extras l10n`
   passes.
7. Sentence case, `…` not `...`, no period on fragments.

When you review someone else's copy, quote the string, say which rule it
breaks, and give the rewrite.
