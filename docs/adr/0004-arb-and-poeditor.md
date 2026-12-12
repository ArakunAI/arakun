# The desktop app is translated with ARB files and POEditor

We are moving the translations from Crowdin to POEditor. POEditor does not read
Project Fluent, the format `0003-localization.md` chose, so the interface text moves to
a format it does read: ARB files with ICU messages (ARAKUN-774, ARAKUN-775).

This replaces the format, the crates, the service and the pipeline of
`0003-localization.md`. The rest of it still holds: English is the source, the keys are
readable with the area first, the same things stay English, only the desktop app is in
scope, a language ships at 90%, and right to left waits.

- **Format:** ARB, a JSON file of messages. `"key": "text"` is a message, and
  `"@key": {"description": "…"}` beside it says where it shows. POEditor shows the
  description to translators as the comment. Every English key has one.
- **Files:** one per language: `locales/en.arb` is the source, and a translation is
  `locales/<language>.arb`. POEditor links a language to one file, so the areas that
  were ten `.ftl` files are one file, in the same order.
- **Messages:** ICU MessageFormat, and only three parts of it: `{name}`,
  `{count, plural, one {…} other {…}}` with `=0` and `#`, and
  `{kind, select, a {…} other {…}}`. Plurals, arguments and word order still live in
  the translation, not in `format!`. Anything else, such as `{n, number}`, fails a test.
- **Crates:** `intl_pluralrules` for CLDR's plural rules and `unic-langid` for language
  tags, both already in the build with Fluent. `fluent-bundle` goes. The messages are
  read by `core/src/l10n/message.rs`, and `t!` is called as before.
- **Translators:** on POEditor. Only proofread strings ship. A string with no
  translation is left out or empty in the file, and shows in English.

## The POEditor pipeline

POEditor's GitHub integration connects the repository to the project, not a GitHub
Actions workflow. A person with write access connects it, and it acts as that person.
Nothing in the repository configures it; the settings live in POEditor:

- English is linked to `locales/en.arb` on `main`. POEditor imports the terms from it,
  by hand or with its webhook after a push.
- Each language that ships is linked to `locales/<language>.arb` on the `l10n` branch,
  and exported with the proofread filter. Each export is one commit there, named
  `Update locales/<language>.arb (POEditor.com)`.
- A ruleset named `l10n` keeps the branch: nobody can delete it, though the
  repository deletes merged branches, and nobody can force-push it. After its pull
  request is squashed into `main`, merge `main` back into `l10n`; a rebase would need
  a force push.
- A person opens the pull request from `l10n` to `main`, titled
  `chore(l10n): update translations`, and another merges it after CI, as with every
  other one. It is squashed, so only the title has to pass
  `tools/conventional-commits.sh`. POEditor can open the pull request itself with a
  pull request preset, on its Premium plan.

Which languages ship is decided twice: by who exports a language in POEditor, and by a
test in `core/src/l10n.rs` that fails on a file with under 90% of the English messages.

## Considered options

- **Keep Fluent and convert in CI.** A workflow would turn `.ftl` into a format
  POEditor reads, upload it, and turn the translations back. Fluent's selectors do not
  survive the round trip unless they become ICU text anyway, and the workflow needs a
  POEditor token and write access to pull requests.
- **Gettext (`.po`).** POEditor's first format. Its plurals are numbered forms from a
  C expression, and it has no select.
- **POEditor's own plurals.** In ARB it reads them from the key: `usersOne`,
  `usersOther`. That is one count per message and no select. ICU text carries both,
  and POEditor has an editor for it.
- **A crate for all of ICU MessageFormat.** The interface uses three parts of it. We
  read those and fail on the rest, so a translation cannot bring in a format the
  English never used.
- **A GitHub Actions workflow on POEditor's API.** It would put the 90% rule, the pull
  request title and the schedule in the repository. It needs a token in our secrets
  and a workflow that can push. The test covers the 90% rule without either.

## Consequences

- A test compared every English message in both formats before Fluent went. Crowdin's
  only translation, a Dutch one by machine that nobody proofread, was converted the
  same way and waits on `l10n` as `locales/nl.arb`, to be imported and proofread in
  POEditor.
- ARB comes from Flutter, whose tools want `camelCase` keys. Ours keep
  `settings-language-title`: POEditor takes any key, and no Flutter tool reads them.
- JSON has no comments. What a `.ftl` comment said is in the description, and the
  headings between groups of messages are gone.
- An apostrophe in a message is text, as in "don't". It quotes only before a brace:
  `'{'`. Other ICU tools read it the same way by default.
- POEditor commits as the person who connected it. That person has signed the CLA, so
  the CLA check needs no exception for a bot. Translators agree to `CLA.md` on
  POEditor, where the project's description says so.
- The export to `l10n` and the pull request are steps a person takes. Nothing ships
  until someone does.
