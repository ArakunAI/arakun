#!/bin/sh
# Prints the quick checks from "Before you commit" in AGENTS.md that apply to what this
# branch changed, so every mode runs the same ones. With --run it also runs them, in
# order, and stops at the first that fails.
#
#   sh .claude/skills/lfg/checks.sh          # print them
#   sh .claude/skills/lfg/checks.sh --run    # run them
#
# "Changed" is everything since the branch left origin/main, committed or not, plus
# untracked files. CI runs the full suite on the draft; these are the quick ones.
root=$(git rev-parse --show-toplevel) || exit 1
cd "$root" || exit 1

base=$(git merge-base origin/main HEAD 2>/dev/null) || base=HEAD
files=$({
  git diff --name-only "$base"
  git ls-files --others --exclude-standard
} | sort -u)
[ -n "$files" ] || {
  echo "Nothing changed since origin/main."
  exit 0
}

has() { printf '%s\n' "$files" | grep -Eq "$1"; }
cmds=""
add() { cmds="$cmds$1
"; }
note() { echo "note: $1"; }

ext='--no-default-features --features extras'

# Rust. A test filter is the first folder or file under src/ or core/src/, which is
# the module name for `cargo test`.
if has '\.rs$|(^|/)Cargo\.(toml|lock)$|^build\.rs$'; then
  add "tools/rustfmt.sh --check"
  add "cargo clippy --locked --all-targets $ext -- -D warnings"
  app=$(printf '%s\n' "$files" | sed -n 's#^src/\([A-Za-z0-9_]*\).*#\1#p' | grep -vx 'main' | sort -u | tr '\n' ' ')
  core=$(printf '%s\n' "$files" | sed -n 's#^core/src/\([A-Za-z0-9_]*\).*#\1#p' | grep -vx 'lib' | sort -u | tr '\n' ' ')
  for m in $app; do add "cargo test --locked $ext --bin arakun $m"; done
  for m in $core; do add "cargo test --locked --no-default-features -p arakun-core $m"; done
fi
# The interface lints fail the tests for a UI or text change in the app.
if has '^src/.*\.rs$|^core/src/(ui|theme)|^locales/en\.arb$'; then
  for lint in design_lint a11y_lint words_lint l10n_lint; do
    add "cargo test --locked $ext --bin arakun $lint"
  done
fi
has '^(server|core)/' && add "cargo clippy --locked -p arakun-server -- -D warnings"
if has '^src/canvas|^crates/lienzo/'; then
  add "cargo clippy --locked --all-targets --no-default-features --features arakun/canvas -p arakun -p lienzo -- -D warnings"
  add "cargo test --locked -p lienzo"
  add "cargo test --locked --no-default-features --features canvas --bin arakun canvas"
fi
has '(^|/)Cargo\.(toml|lock)$|^deny\.toml$' && note "Cargo.toml, Cargo.lock or deny.toml changed: commit Cargo.lock with it; CI runs cargo deny check. A new license in deny.toml needs the user's yes first."

# Generated tables.
has '^core/src/paths\.rs$' && add "ARAKUN_BLESS=1 cargo test --no-default-features -p arakun-core paths"
has '^src/keymap\.rs$' && add "ARAKUN_BLESS=1 cargo test --no-default-features keymap"
has '^src/control\.rs$' && add "ARAKUN_BLESS=1 cargo test --no-default-features control"

# The web parts.
for dir in cloud/admin cloud/artifacts cloud/canvas; do
  if has "^$dir/"; then
    case $dir in
    cloud/canvas) add "(cd $dir && npm ci && npm run check && npm test)" ;;
    *) add "(cd $dir && npm ci && npm run check && npm test && npm run build)" ;;
    esac
  fi
done
if printf '%s\n' "$files" | grep '^cloud/' | grep -Eqv '^cloud/(admin|artifacts|canvas)/' || has '^phone/'; then
  add "(cd cloud && npm ci && npm run check)"
fi
if has '^phone/' || has '^mobile/src/lib/'; then
  add "(cd phone && npm ci && npm test && npm run build)"
  note "phone/ or mobile/src/lib/ changed: commit the rebuilt phone/dist with it."
fi
if has '^mobile/'; then
  add "(cd mobile && npm ci && npm run check && npm test && npm run build:web)"
  note "mobile/ changed: commit the rebuilt mobile/dist with it."
fi
if has '^artifacts-kit/'; then
  add "(cd artifacts-kit && npm ci && npm test && npm run build)"
  note "artifacts-kit/ changed: commit the rebuilt artifacts-kit/dist with it."
fi
has '^mobile/modules/push/ios/' && note "mobile/modules/push/ios changed: run swift test there (macOS only; elsewhere leave it to CI and say so in the pull request)."

# Rules, docs and agent setup.
has '(^|/)(AGENTS|CLAUDE|CONTRIBUTING)\.md$|^docs/agents/|^\.claude/' && add "python3 tools/check-doc-links.py"
has '^\.claude/hooks/(block-shared-hazards|routes|route-mode)' && {
  add "sh .claude/hooks/block-shared-hazards.test.sh"
  add "sh .claude/hooks/route-mode.test.sh"
}
has '^\.claude/skills/[^/]+/SKILL\.md$' && add "sh .claude/hooks/route-mode.test.sh"
has '^\.(github|depot)/' && note ".github/ or .depot/ changed: CI runs zizmor; pin every action to a full SHA."
if has '\.(sh|py|ya?ml)$|Dockerfile|^\.github/workflows/'; then
  if [ -x "$HOME/.qlty/bin/qlty" ]; then
    add "\"\$HOME/.qlty/bin/qlty\" check"
  elif command -v qlty >/dev/null 2>&1; then
    add "qlty check"
  else
    note "scripts or workflows changed: install Qlty (curl https://qlty.sh | bash) and run qlty check."
  fi
fi

# A version bump needs its changelog entry.
if git diff "$base" -- Cargo.toml 2>/dev/null | grep -q '^+version = '; then
  note "the version changed: add release-notes/v<version>.md (the release-notes skill)."
fi

if [ -z "$cmds" ]; then
  echo "No local checks for these files; CI covers them."
  exit 0
fi

if [ "${1:-}" != --run ]; then
  printf '%s' "$cmds"
  exit 0
fi

# One command per line; a for loop, not a pipe, so a failure ends the script.
IFS='
'
for c in $cmds; do
  echo "+ $c"
  sh -c "$c" || {
    echo "FAILED: $c"
    exit 1
  }
done
