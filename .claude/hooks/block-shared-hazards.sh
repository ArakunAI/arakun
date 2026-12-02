#!/bin/sh
# shellcheck disable=SC2016 # the messages quote commands in Markdown backticks
# Claude Code's PreToolUse hook for Bash. Environments on one machine share one .git and
# one set of processes, so some commands reach into other environments, and merging is a
# person's job. AGENTS.md bans these; this stops them and says what to do instead.
# Exit 2 blocks the command and hands what this prints on stderr to the agent.

input=$(cat)
if command -v jq >/dev/null 2>&1; then
  cmd=$(printf '%s' "$input" | jq -r '.tool_input.command // empty')
elif command -v python3 >/dev/null 2>&1; then
  cmd=$(printf '%s' "$input" | python3 -I -c 'import json, sys; print(json.load(sys.stdin).get("tool_input", {}).get("command", ""))')
else
  # Nothing to read JSON with: let the command through rather than block every one.
  exit 0
fi

# One simple command per line. Heredoc bodies and quoted strings are text, such as a pull
# request body that names `git stash pop`, so they go first. Then split at ; & | ( ) { }
# and backticks, which covers &&, || and $( ), and drop what may stand before the program
# name (VAR=value, sudo, env).
lines=$(printf '%s\n' "$cmd" | awk '
  heredoc != "" {
    line = $0
    if (strip) sub(/^\t+/, "", line)
    if (line == heredoc) heredoc = ""
    next
  }
  {
    out = ""
    for (i = 1; i <= length($0); i++) {
      c = substr($0, i, 1)
      if (quote != "") {
        if (c == "\\" && quote == "\"") i++
        else if (c == quote) quote = ""
        continue
      }
      if (c == "\\") { i++; continue }
      if (c == "'\''" || c == "\"") { quote = c; continue }
      if (c == "<" && substr($0, i, 2) == "<<" && substr($0, i, 3) != "<<<") {
        rest = substr($0, i + 2)
        skipped = length(rest)
        strip = sub(/^-/, "", rest)
        sub(/^[ \t]*/, "", rest)
        skipped -= length(rest)
        if (match(rest, /^["'\'']?[A-Za-z0-9_]+["'\'']?/)) {
          heredoc = substr(rest, 1, RLENGTH)
          gsub(/["'\'']/, "", heredoc)
          i += 1 + skipped + RLENGTH
        }
        continue
      }
      if (index(";&|(){}`", c)) c = "\n"
      out = out c
    }
    print out
  }' |
  sed -E -e 's/^[[:space:]]+//' \
    -e ':a' -e 's/^([A-Za-z_][A-Za-z0-9_]*=[^[:space:]]*|sudo|env|command|exec|nohup)[[:space:]]+//' -e 'ta')

has() { printf '%s\n' "$lines" | grep -Eq "$1"; }

# git and the options it takes before the subcommand, such as -C <dir>.
git='^git([[:space:]]+(-[Cc][[:space:]]+[^[:space:]]+|-[^[:space:]]+))*[[:space:]]+'
end='([[:space:]]*$|[[:space:]]+-)'

block() {
  printf 'Blocked: %s\n' "$1" >&2
  exit 2
}

# Bare `git stash` (and push without a message) puts an entry only a stash index can
# find; `pop` takes the top entry, which may be another environment's.
if has "${git}stash${end}" || has "${git}stash[[:space:]]+(save|pop)([[:space:]]|$)" ||
  { has "${git}stash[[:space:]]+push" && ! has "${git}stash[[:space:]]+push([[:space:]].*)?[[:space:]](-m|--message)"; }; then
  block 'the git stash is shared by every environment on this machine, so bare `git stash` and `git stash pop` can take or bury another environment'"'"'s changes.
Set work aside with a WIP commit. If you must stash:
  git stash push -u -m "<unique tag>"
  git stash list --format="%H %gs"    # note the SHA of your entry
  git stash apply <sha>               # not pop
then drop your entry, finding its stash@{n} by the tag again.'
fi

# pkill -f matches whole command lines, and killall every process with that name, so
# both reach other environments' servers.
if has '^pkill([[:space:]]+[^[:space:]]+)*[[:space:]]+(-[A-Za-z0-9]*f[A-Za-z0-9]*|--full)([[:space:]]|$)' ||
  has '^killall([[:space:]]|$)'; then
  block 'processes on this machine are shared, and `pkill -f` and `killall` also match other environments'"'"' processes.
Stop only the PIDs you started: note the PID when you start a process ($! in the shell, or the background task), or find it with `pgrep -af <pattern>` and check it is yours, then `kill <pid>`.'
fi

if has '^gh[[:space:]]+(pr|stack)[[:space:]]+merge([[:space:]]|$)'; then
  block 'merging is a person'"'"'s job. Make the required checks pass (tools/wait-checks.sh), mark the pull request ready with `gh pr ready`, and leave the merge to a person.'
fi

exit 0
