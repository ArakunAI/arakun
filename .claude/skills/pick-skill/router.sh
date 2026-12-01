#!/usr/bin/env bash
# Print SuperMatt's ask-supermatt router at the ref pinned in .claude/settings.json,
# then which skills an agent may run itself. The router upstream is user-only, so an
# agent reads it through this script instead of invoking it.
set -euo pipefail

root="$(cd "$(dirname "$0")/../../.." && pwd)"
ref="$(sed -n 's/.*"ref": *"\([^"]*\)".*/\1/p' "$root/.claude/settings.json" | head -n1)"
[ -n "$ref" ] || { echo "no SuperMatt ref in .claude/settings.json" >&2; exit 1; }

# The marketplace clone has every tag; a missing one means the clone is older than
# the pin, so fall back to a shallow clone of the pinned ref.
repo="$HOME/.claude/plugins/marketplaces/supermatt"
if ! git -C "$repo" rev-parse -q --verify "$ref^{commit}" >/dev/null 2>&1; then
  repo="${TMPDIR:-/tmp}/supermatt-$ref"
  if ! git -C "$repo" rev-parse -q --verify "$ref^{commit}" >/dev/null 2>&1; then
    rm -rf "$repo"
    git -c advice.detachedHead=false clone -q --depth 1 --branch "$ref" https://github.com/svyatov/supermatt "$repo"
  fi
fi

show() { git -C "$repo" show "$ref:$1"; }

echo "# SuperMatt $ref"
echo
show skills/ask-supermatt/SKILL.md | awk 'f; /^---$/ && ++n == 2 { f = 1 }'

agent=() user=()
for name in $(git -C "$repo" ls-tree --name-only "$ref" skills/ | sed 's|^skills/||'); do
  if show "skills/$name/SKILL.md" | grep -q '^disable-model-invocation: *true'; then
    user+=("/supermatt:$name")
  else
    agent+=("supermatt:$name")
  fi
done

echo
echo "## Who can run each skill"
echo
echo "Run these with the Skill tool: ${agent[*]}"
echo
echo "Only the user can run these; give them the command: ${user[*]}"
