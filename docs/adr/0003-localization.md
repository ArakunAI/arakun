# The desktop app is translated with Fluent and Crowdin

> `0004-arb-and-poeditor.md` replaces the format, the crates, the service and the
> pipeline below. The other rules here still hold.

The desktop app shows its interface in English only. Its strings are inline in the
code, and `format!` builds sentences, so word order and plurals are fixed to English.
We will translate the interface with Project Fluent files and volunteers on Crowdin.
English stays the source, in the repository. These rules hold for every pull request
that moves a string (ARAKUN-747).

- **Source:** English, in `locales/en/*.ftl`. A translation lives in
  `locales/<locale>/*.ftl`. Only the repository changes English. Crowdin changes only
  the translations.
- **Format:** Project Fluent. Crowdin reads it natively. Plurals, variables and word
  order live in the translation, not in `format!`.
- **Crates:** `fluent-bundle` and `unic-langid` from Project Fluent, behind a small
  layer in `core/src/l10n.rs`. They and the crates they bring are MIT or Apache-2.0
  (`self_cell` is Apache-2.0 or GPL-2.0, and `tinystr` is Unicode-3.0), so
  `deny.toml` already allows them.
- **Translation keys:** readable, with the area first: `settings-telemetry-title`.
  Translators see where a string is from. Keep the key when only the English wording
  changes a little, so the translations stay. Give it a new key when the meaning
  changes. A comment above each key in the `.ftl` file says where it shows.
- **Stays English:** agent prompts, logs, service errors, CLI output, git words, and
  brand and product names. Agents and tools read these, or they quote other apps.
  Crowdin's glossary marks the names "do not translate".
- **Scope:** the desktop app only. The phone web app, iOS, Android, `cloud/`, the
  docs and the code behind the private `team` and `coderlabs` features stay English.
- **Translators:** volunteers on Crowdin's open-source plan. Machine translation
  suggests, a volunteer proofreads, and only approved strings ship. A string with no
  approved translation shows in English.
- **Which languages ship:** a locale ships once it is 90% translated and proofread.
  Half-translated screens read worse than English.
- **Language choice:** the app follows the system locale. A Language setting
  overrides it, and lets someone go back to English.
- **Right to left:** out of scope for now. Arabic and Hebrew need a mirrored layout
  that GPUI does not give us yet.

## The Crowdin pipeline

Crowdin's GitHub integration connects the repository to the project, not a GitHub
Actions workflow. It reads English from `main`, and puts approved translations on its
own service branch, `l10n_main`, with a pull request to `main`. A person merges that
pull request after CI, as with every other one. `crowdin.yml` at the root maps the
files and sets:

- `pull_request_title` and `commit_message` (with `append_commit_message: false`) to
  `chore(l10n): update translations`, so `tools/conventional-commits.sh` passes.
- `export_languages` to the locales that ship, so a locale below 90% stays out of the
  repository.

"Export only approved" and "Skip untranslated strings" are set in the Crowdin project.

## Considered options

- **GitHub Actions with `crowdin/github-action`.** It keeps the sync in a workflow we
  can read. But it needs a Crowdin token in our secrets, a pinned action for zizmor,
  and a workflow with write access to contents and pull requests. The integration
  needs none of these in the repository. Its cost is that a GitHub App outside the
  repository can push a branch and open pull requests, and its settings live in
  Crowdin.
- **gettext (`.po`).** Crowdin reads it too, but its plurals follow C's rules and it
  keys strings by their English text. Every copy edit would then become a new string
  for translators.
- **Keep `format!` and translate whole strings.** Word order and plurals would stay
  English.

## Consequences

- About 6,800 literals with a space in them sit in 394 files in `src/` and
  `core/src`. Some of them stay English. They move one area at a time. A lint in the
  style of `words_lint` stops new ones in UI code, with a baseline that only goes down.
- Every copy change becomes work for translators, so a small wording fix keeps its key.
- Only Geist is bundled, and it has no CJK. Chinese, Japanese and Korean fall back to
  system fonts and look different.
- Translations of AGPL code are contributions, so the CLA (`CLA.md`) applies to them.
  The plan: translators agree to it on Crowdin, where the project's description will
  say so. `crowdin-bot` commits their translations, so the CLA check skips it on
  Crowdin's `l10n_main` branch only. This holds once the description is in place.
