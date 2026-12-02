@AGENTS.md

## Claude Code

- **Skills** in `.claude/skills` carry the steps for the common tasks; use them:
  `ship-pr` (checks, draft, wait, ready), `stack-pr` (stacked pull requests),
  `triage-ci` (a red check), `release-notes` (a version bump), `ui-change` and
  `ui-copy` (the interface and its words), `bench`, `arakun-artifacts`, `arakun-brand`.
- **SuperMatt** (`svyatov/supermatt`, pinned in `.claude/settings.json`) adds the
  engineering skills as `/supermatt:<name>`. **Pick one with the `pick-skill` skill
  at the start of every task and at each phase boundary**: it reads the
  `ask-supermatt` router (which only a person can type) and runs the skill or gives
  the user its command. Accept the plugin when Claude Code offers it, and turn off the
  `mattpocock-skills` plugin it replaces. Update it by bumping the `ref` in a pull
  request. Where a SuperMatt skill and a skill in `.claude/skills` do the same job,
  such as `ship-pr`, use ours.
- **On the web**, `.claude/settings.json` runs `tools/setup-dev.sh` when the session
  starts; its log is in `$TMPDIR/arakun-setup-dev.log` (`/tmp` if `TMPDIR` is unset).
- **A hook** blocks the commands AGENTS.md bans for the shared checkout (bare
  `git stash` and `git stash pop`, `pkill -f`, `killall`, `gh pr merge`,
  `gh stack merge`) and says what to run instead. After changing
  `.claude/hooks/block-shared-hazards.sh`, run `.claude/hooks/block-shared-hazards.test.sh`.

## Agent skills

### Issue tracker

Issues live in Linear (Arakun team), synced both ways with GitHub issues. See `docs/agents/issue-tracker.md`.

### Triage labels

Seven roles mapped onto existing labels: `Bug` and `Feature` for the categories, and `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human` and `wontfix` for the states. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repository root. See `docs/agents/domain.md`.

### External peers

`auto`: `code-review` and `jury` call the Claude or Codex CLI when it is installed, at high effort with its default model. See `docs/agents/cross-model.json`.
