#!/bin/sh
# Checks block-shared-hazards.sh: run it after changing the hook.
hook="$(dirname "$0")/block-shared-hazards.sh"
fail=0
command -v jq >/dev/null || { echo "block-shared-hazards.test.sh needs jq to write the hook's input"; exit 1; }

check() {
  want=$1
  json=$(jq -n --arg c "$2" '{tool_name: "Bash", tool_input: {command: $c}}')
  printf '%s' "$json" | "$hook" 2>/dev/null
  got=$?
  if [ "$got" != "$want" ]; then
    printf 'want exit %s, got %s: %s\n' "$want" "$got" "$2"
    fail=1
  fi
}

# Blocked.
check 2 'git stash'
check 2 'git stash pop'
check 2 'git stash -u'
check 2 'git stash save wip'
check 2 'git stash push -u'
check 2 'git -C ../other stash pop'
check 2 'cargo test && git stash'
check 2 'git status; git stash pop'
check 2 'echo $(git stash pop)'
check 2 'pkill -f "arakun dev"'
check 2 'pkill -9f arakun'
check 2 'sudo pkill --full arakun'
check 2 'killall arakun'
check 2 'gh pr merge 12 --squash'
check 2 'gh stack merge'
check 2 'GH_PAGER= gh pr merge'
check 2 'cd x
git stash pop'
check 2 'cat <<EOF > notes.md
git stash pop
EOF
git stash pop'
check 2 'echo "a;b" && git stash'
check 2 '# don'"'"'t worry
git stash pop'
check 2 'echo hi # it'"'"'s done
pkill -f arakun'
check 2 '\git stash pop'
check 2 'git stash push -u; git stash push -m tag'
check 2 'git stash push -m'
check 2 'echo $((1<<2))
git stash pop'
check 2 'gh -R ArakunHQ/arakun pr merge 1'
check 2 'gh --repo ArakunHQ/arakun stack merge'
check 2 'timeout 5 gh pr merge 1'
check 2 'time git stash'
check 2 'xargs git stash pop'
check 2 'env -i git stash pop'
check 2 '/usr/bin/pkill -f arakun'
check 2 'sudo -E /usr/bin/git stash'

# Allowed.
check 0 'git stash push -u -m wip-eager-puffin'
check 0 'git stash push --message wip -u'
check 0 'git stash push -u -m "wip eager-puffin"'
check 0 'git stash -m tag'
check 0 'git stash -u -m tag'
check 0 'git stash push --message=wip'
check 0 'git stash list --format="%H %gs"'
check 0 'git stash apply 0123abc'
check 0 'git stash drop stash@{1}'
check 0 'git stash show -p'
check 0 'git commit -m "never git stash pop"'
check 0 'pkill arakun-dev-1234'
check 0 'kill 1234'
check 0 'pgrep -af arakun'
check 0 'gh pr ready'
check 0 'gh pr view 12 --json mergeable'
check 0 'grep -n "gh pr merge" AGENTS.md'
check 0 'gh pr create --body-file - <<'"'EOF'"'
Bare `git stash pop` and `pkill -f` reach other environments.
EOF'
check 0 'cat <<-EOF
	git stash pop
	EOF'
check 0 'git commit -m "fix: say so; git stash pop is shared"'
check 0 "echo 'run \`gh pr merge\` by hand'"

check 0 'ls # git stash pop'
check 0 './tools/wait-checks.sh 12'

[ "$fail" = 0 ] && echo ok
exit "$fail"
