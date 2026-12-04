#!/bin/sh
# shellcheck disable=SC2016 # the messages quote names in Markdown backticks
# Routes a task to one of the repository's work modes, so nobody has to name a skill.
#
#   route-mode.sh            Claude Code's UserPromptSubmit hook: reads the hook's JSON
#                            on stdin and prints one route line when the message matches
#   route-mode.sh --table    the SessionStart hook: prints every route, for messages
#                            that match no rule
#   route-mode.sh --names    the route names, one per line (for the test)
#
# The rules are in routes.tsv next to this file. What this prints on stdout goes into
# the agent's context; a message that matches nothing gets nothing, so it costs nothing.
# It never blocks a message: every path exits 0.

routes="$(dirname "$0")/routes.tsv"
[ -r "$routes" ] || exit 0

rules() { grep -v '^#' "$routes" | grep -v '^[[:space:]]*$'; }

case "${1:-}" in
--names)
  rules | cut -f1
  exit 0
  ;;
--table)
  echo '# Arakun work modes'
  echo
  echo 'This repository has a skill for each way of working, in `.claude/skills`. A router'
  echo 'hook adds a `Route:` line to messages it recognizes; follow it. When a task has no'
  echo 'route line, pick the mode from this table yourself and invoke its skill before you'
  echo 'start; a quick question needs none. A message that starts with `mode: <name>` forces'
  echo 'a mode, and `mode: none` turns routing off for that message.'
  echo
  echo '| Skill | When |'
  echo '| --- | --- |'
  rules | awk -F'\t' '{ printf "| `%s` | %s |\n", $1, $2 }'
  echo
  echo 'A skill pack of your own (Superpowers and the like) still applies for the general'
  echo 'practice; for the steps that are specific to this repository, these skills win.'
  exit 0
  ;;
esac

input=$(cat)
if command -v jq >/dev/null 2>&1; then
  prompt=$(printf '%s' "$input" | jq -r '.prompt // empty')
elif command -v python3 >/dev/null 2>&1; then
  prompt=$(printf '%s' "$input" | python3 -I -c 'import json, sys; print(json.load(sys.stdin).get("prompt", ""))')
else
  exit 0
fi

# A slash command has already chosen its skill. Messages from agents and background
# tasks (a subagent's report, a task notification) come through this hook too, wrapped
# in a tag; they are not the user's request, so they get no route.
case "$prompt" in /* | '<'* | '[SYSTEM NOTIFICATION'*) exit 0 ;; esac
case "$prompt" in *'<agent-message '* | *'<task-notification>'*) exit 0 ;; esac

# Curly apostrophes, as phones and some editors type them, become straight ones.
prompt=$(printf '%s' "$prompt" | sed "s/’/'/g")

# `mode: <name>` at the start forces a route; `mode: none` turns routing off.
forced=$(printf '%s\n' "$prompt" | head -n 1 | sed -n 's/^[[:space:]]*[Mm][Oo][Dd][Ee]:[[:space:]]*\([A-Za-z0-9_-]*\).*/\1/p' | tr '[:upper:]' '[:lower:]')
if [ -n "$forced" ]; then
  [ "$forced" = none ] && exit 0
  if rules | cut -f1 | grep -qx "$forced"; then
    echo "Route: the \`$forced\` skill (the user chose it with \`mode: $forced\`). Invoke it with the Skill tool before anything else."
  else
    names=$(rules | cut -f1 | tr '\n' ' ')
    echo "Route: the user asked for \`mode: $forced\`, which is not a mode here. Tell them, and name the modes: $names"
  fi
  exit 0
fi

# Every route whose phrases match, in the file's order. A phrase only matches a whole
# word, so "bug" does not match "debug".
matched=$(rules | while IFS="$(printf '\t')" read -r name _ phrases; do
  hit=$(printf '%s\n' "$prompt" | grep -Eio -m1 "(^|[^[:alnum:]_])($phrases)([^[:alnum:]_]|\$)" | head -n 1 |
    sed 's/^[^[:alnum:]_#]*//; s/[^[:alnum:]_/.]*$//')
  [ -n "$hit" ] && printf '%s\t%s\n' "$name" "$hit"
done)
[ -n "$matched" ] || exit 0

first=$(printf '%s\n' "$matched" | head -n 1)
name=$(printf '%s' "$first" | cut -f1)
hit=$(printf '%s' "$first" | cut -f2)
also=$(printf '%s\n' "$matched" | sed -n '2,3p' | cut -f1 | sed 's/.*/`&`/' | paste -sd, - | sed 's/,/, /g')

line="Route: the \`$name\` skill (matched \"$hit\")."
[ -n "$also" ] && line="$line Also relevant: $also."
echo "$line Invoke it with the Skill tool before you start, unless the user named another skill. If it does not fit the task, use the mode that does and say which in one line."
exit 0
