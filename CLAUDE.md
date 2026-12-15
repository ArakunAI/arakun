@AGENTS.md

## Claude Code

- **Skills** in `.claude/skills` carry the steps for each kind of task: the work modes
  (`lfg`, `tdd`, `debug`, `plan` and the rest in AGENTS.md "Work modes"), the
  design skills (`design-ui`, `design-system`, `design-review`), `anti-slop` and the
  domain skills `release-notes`, `ui-change`, `ui-copy`, `bench`, `arakun-artifacts`
  and `arakun-brand`.
- **A router hook** (`.claude/hooks/route-mode.sh`) adds a `Route:` line to messages it
  recognizes, and the session starts with the table of modes; invoke the routed skill
  before you start. Its rules are in `.claude/hooks/routes.tsv`; after changing them or
  adding a skill, run `.claude/hooks/route-mode.test.sh` (CI's Agent hooks workflow
  runs it too).
- **On the web**, a new session runs `.claude/hooks/setup-remote.sh`, which runs
  `tools/setup-dev.sh --yes --relay` when `CLAUDE_CODE_REMOTE=true` (a resumed session
  does not); its log is in `$TMPDIR/arakun-setup-dev.log` (`/tmp` if `TMPDIR` is unset).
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
