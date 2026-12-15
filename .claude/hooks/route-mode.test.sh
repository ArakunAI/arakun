#!/bin/sh
# shellcheck disable=SC2016 # the cases are messages as text, for the hook to read
# Checks route-mode.sh and routes.tsv: run it after changing either, or a skill.
dir=$(dirname "$0")
hook="$dir/route-mode.sh"
root=$(cd "$dir/../.." && pwd)
fail=0

# route <want> <message>: want is the route name, or - for no route line.
route() {
  got=$(jq -n --arg p "$2" '{prompt: $p}' | "$hook" | sed -n 's/^Route: the `\([a-z-]*\)` skill.*/\1/p')
  [ -n "$got" ] || got=-
  if [ "$got" != "$1" ]; then
    printf 'want %s, got %s: %s\n' "$1" "$got" "$2"
    fail=1
  fi
}

# Each mode, from the way people ask.
route lfg 'lfg: the terminal tab name resets when the window is resized'
route lfg 'Fix the crash end to end'
route lfg 'just do it'
route ci-red 'CI is failing on my PR'
route ci-red 'my pull request has a red check'
route ci-red 'the checks are failing'
route pr-feedback 'the reviewer left three comments'
route pr-feedback 'address the review comments on #2400'
route stack "This needs PR #2401, which isn't merged yet"
route stack 'build it on top of #2401'
route handoff 'I need to stop for today, the feature is half done'
route handoff 'hand this off to Sam'
route release-notes 'bump the version to 0.38.0'
route release-notes 'write the changelog'
route tdd 'add a byte count formatter, test-first'
route tdd 'use TDD for this'
route debug 'the sidebar crashes when I close the last tab'
route debug 'it does not work after the update'
route debug "this doesn't work anymore"
route debug 'the window freezes on resize'
route refactor 'refactor the terminal model'
route refactor 'move size_label to core'
route review 'review PR #2400'
route review 'can you review my changes'
route deps 'add the foo-parser crate'
route deps 'update the dependencies'
route platform 'show the pairing code bigger in the iOS app'
route platform 'change cloud/src/relay.ts'
route platform 'change mobile/app.config.ts'
route platform 'set up the Expo config plugin'
route - 'export the numbers to a file'
route triage 'triage the new issues'
route triage 'label these issues'
route ui-copy 'reword the tooltip on the share button'
route ui-copy 'edit locales/en.arb'
route ui-change 'make the sidebar wider'
route ui-change 'the padding in the dialog is off'
route bench 'is this slower than main?'
route bench 'measure the frame times'
route arakun-artifacts 'draw a diagram of the relay'
route arakun-brand 'a new logo for the site'
route docs 'update the README'
route spike 'spike a WebGPU renderer'
route plan 'how should we design offline mode?'
route explore 'how does pairing work?'
route explore 'where is the tab name set?'

route anti-slop 'this PR description is slop'
route anti-slop 'it sounds like AI, tighten the wording'
route design-review 'the settings dialog looks off'
route design-review 'do a visual QA pass on the sidebar'
route design-system 'add a color token for warnings'
route design-system 'make it a reusable component in the ui kit'
route design-ui 'design a new onboarding screen'
route design-ui 'make a mockup of the share dialog'
route design-ui 'redesign the Computers tab'

# Narrow routes win over broad ones.
route lfg 'lfg: the iOS app crashes'
route tdd 'fix this crash test-first'
route pr-feedback 'the reviewer said this is wrong'
route ui-change 'make the sidebar wider'
route design-ui 'how should we design the new settings page?'

# Whole words only.
route - 'the debug panel'
route - 'open the uikit sample'

# Nothing to route.
route - 'thanks'
route - 'ok'
route - ''
route - '/simplify'
route - '/lfg do it'
route - '<agent-message from="a1">Report: then hand off to design-system</agent-message>'
route - '<task-notification><summary>Agent "lfg run" finished</summary></task-notification>'
route - '[SYSTEM NOTIFICATION - NOT USER INPUT] the build failed'

# mode: forces a route, or turns routing off.
route tdd 'mode: tdd fix the crash'
route explore 'MODE: explore what is this'
route - 'mode: none the sidebar crashes'
got=$(jq -n '{prompt: "mode: banana"}' | "$hook")
case $got in
*'not a mode here'*) ;;
*)
  echo "want an unknown-mode line for mode: banana, got: $got"
  fail=1
  ;;
esac

# Curly apostrophes, as phones type them.
# shellcheck disable=SC1112 # the curly quote is the case under test
route debug 'it doesn’t work'

# Never blocks: bad input still exits 0.
printf 'not json' | "$hook" >/dev/null 2>&1 || {
  echo 'exits non-zero on bad input'
  fail=1
}

# Every route is a skill whose name matches its folder, and the table lists it.
table=$("$hook" --table)
for name in $("$hook" --names); do
  skill="$root/.claude/skills/$name/SKILL.md"
  if [ ! -f "$skill" ]; then
    echo "route $name has no skill at .claude/skills/$name/SKILL.md"
    fail=1
  elif ! sed -n '2p' "$skill" | grep -qx "name: $name"; then
    echo "$skill: line 2 is not 'name: $name'"
    fail=1
  fi
  case $table in *"\`$name\`"*) ;; *)
    echo "the --table output misses $name"
    fail=1
    ;;
  esac
  grep -q "\`$name\`" "$root/AGENTS.md" || {
    echo "AGENTS.md does not name the $name mode"
    fail=1
  }
done

# Every skill is reachable: each one has a route.
for skill in "$root"/.claude/skills/*/SKILL.md; do
  name=$(basename "$(dirname "$skill")")
  "$hook" --names | grep -qx "$name" || {
    echo "the $name skill has no route in routes.tsv"
    fail=1
  }
done

[ "$fail" = 0 ] && echo "route-mode: all checks passed"
exit "$fail"
