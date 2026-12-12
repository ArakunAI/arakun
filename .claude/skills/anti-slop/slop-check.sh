#!/bin/sh
# shellcheck disable=SC2016 # backticks in the patterns are Markdown, not commands
# Lists lines that look like slop, for a person or agent to judge: filler words in
# prose, comments that narrate the code, and leftovers such as debug prints. Each hit
# is a question ("does this line earn its place?"), not a verdict.
#
#   sh .claude/skills/anti-slop/slop-check.sh            # lines this branch adds
#   sh .claude/skills/anti-slop/slop-check.sh --commits  # this branch's commit messages
#   sh .claude/skills/anti-slop/slop-check.sh --text F   # a file, or - for stdin (a PR body)
#
# Exits 1 when it found something, 0 when not.

# Words the project's plain voice does without. Measured on AGENTS.md, CONTRIBUTING.md,
# the README and docs/: these barely occur there. Whole words, any case.
prose='comprehensive|robust|seamless(ly)?|leverag(e|es|ed|ing)|utili[sz](e|es|ed|ing)|delv(e|es|ing)|streamlin(e|es|ed|ing)|cutting-edge|state-of-the-art|powerful|elegant(ly)?|effortless(ly)?|enhanc(e|es|ed|ing|ement)|ensur(e|es|ed|ing)|crucial|vital|pivotal|paramount|best practices|under the hood|game-?changer|in order to|a variety of|it is worth noting|it.s worth noting|note that|needless to say|in summary|in conclusion|overall,|furthermore|moreover|additionally|simply|basically|essentially|actually|very|really|properly|various|various improvements|this (pr|pull request|commit|change) (introduces|adds|implements)|i have|i.ve|let.s|we.ve|happy to|hope this helps|great question'
# Emoji and decoration that the voice rules out.
# (Not ✅ or 🤖: the pull request template uses them.)
deco='🚀|✨|🎉|💡|🔥|👉|📝|⚡'
# Comments that say what the next line does instead of why.
narrate='(//|#) *(increment|decrement|set|get|create|return|call|loop (over|through)|iterate|check if|initiali[sz]e|import|define|declare|add|update) (the |a |an )?[a-z_]+( [a-z_]+)?\.?$'
# Leftovers in code.
leftover='dbg!\(|println!\("debug|console\.log\(|eprintln!\("(here|debug|xxx)|todo!\(|unimplemented!\(|// *(todo|fixme|xxx)( |:|$)|as any\b|@ts-ignore|eslint-disable'

report() { # file line text kind
  printf '%s:%s: %s: %s\n' "$1" "$2" "$4" "$(printf '%s' "$3" | cut -c1-140)"
}

scan() { # name < lines as "<line>\t<text>"
  while IFS="$(printf '\t')" read -r n text; do
    lower=$(printf '%s' "$text" | tr '[:upper:]' '[:lower:]')
    # Code spans name things (a label, a flag); they are not prose.
    words=$(printf '%s' "$lower" | sed 's/`[^`]*`//g')
    if printf '%s' "$words" | grep -Eq "(^|[^a-z])($prose)([^a-z]|\$)"; then
      # Every filler word on the line, not only the first.
      found=$(printf '%s' "$words" | grep -Eow "($prose)" | sort -u | paste -sd, - | sed 's/,/, /g')
      report "$1" "$n" "$text" "filler: $found"
    fi
    printf '%s' "$text" | grep -Eq "$deco" && report "$1" "$n" "$text" "emoji"
    case $1 in
    *.md | *.txt | -* | commit*) ;;
    *)
      printf '%s' "$lower" | grep -Eq "$narrate" && report "$1" "$n" "$text" "comment says what, not why"
      printf '%s' "$text" | grep -Eq "$leftover" && report "$1" "$n" "$text" "leftover"
      ;;
    esac
  done
}

run() {
case "${1:-}" in
--text)
  src=${2:--}
  name=$src
  [ "$src" = - ] && name=-text
  if [ "$src" = - ]; then cat; else cat "$src"; fi | awk '{ printf "%d\t%s\n", NR, $0 }' | scan "$name"
  ;;
--commits)
  for c in $(git rev-list origin/main..HEAD); do
    git log -1 --format=%B "$c" | awk '{ printf "%d\t%s\n", NR, $0 }' | scan "commit $(git rev-parse --short "$c")"
  done
  ;;
*)
  base=$(git merge-base origin/main HEAD 2>/dev/null) || base=HEAD
  # Added lines only, with their new line numbers; skip generated and vendored files,
  # translations (POEditor writes them) and this skill, which lists the words.
  git diff -U0 "$base" -- . ':!Cargo.lock' ':!**/package-lock.json' ':!**/dist/**' \
    ':!.claude/skills/anti-slop/**' |
    awk '
      /^\+\+\+ / { file = substr($0, 7); skip = (file ~ /^locales\// && file != "locales/en.arb"); next }
      skip { next }
      /^@@/ { split($3, a, ","); n = substr(a[1], 2); next }
      /^\+/ { printf "%s\t%d\t%s\n", file, n, substr($0, 2); n++ }
    ' | while IFS="$(printf '\t')" read -r file n text; do
    printf '%s\t%s\n' "$n" "$text" | scan "$file"
  done
  # New files not yet added are all new lines.
  git ls-files --others --exclude-standard -- . ':!.claude/skills/anti-slop/**' ':!**/dist/**' |
    while IFS= read -r file; do
      if [ ! -f "$file" ] || [ -L "$file" ]; then continue; fi
      awk '{ printf "%d\t%s\n", NR, $0 }' "$file" | scan "$file"
    done
  ;;
esac
}

# The scans run in pipelines, so the result is whether they printed anything.
out=$(run "$@")
[ -z "$out" ] && exit 0
printf '%s\n' "$out"
exit 1
