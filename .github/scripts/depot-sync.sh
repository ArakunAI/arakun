#!/usr/bin/env bash
# Copies GitHub secrets and variables to Depot CI, for depot-sync.yml:
#
#   depot-sync.sh [--workflow <file>]...
#
# SECRETS and VARS hold the names to copy, separated by spaces. Each name's value
# is in the environment variable of the same name, which the workflow sets from
# `secrets.<name>` or `vars.<name>`. Every copy is limited to REPO, and to the
# given workflow files when there are any.
#
# A secret's value goes through stdin, never the command line. A name without a
# value is skipped with a warning, never written empty: a secret nobody has set
# yet, one renamed or deleted on GitHub, or one the job can't see.
#
# Needs the depot CLI, and DEPOT_TOKEN, an organization token that can write
# Depot CI secrets.
set -euo pipefail

: "${REPO:?}" "${DEPOT_TOKEN:?}"

scope=(--repo "$REPO")
while [ $# -gt 0 ]; do
  case $1 in
    --workflow) scope+=(--workflow "${2:?--workflow needs a file}"); shift 2 ;;
    *) echo "depot-sync: unknown argument $1" >&2; exit 2 ;;
  esac
done

for name in ${SECRETS:-}; do
  if [ -z "${!name:-}" ]; then
    echo "::warning::secret $name is empty or missing on GitHub; not copied"
    continue
  fi
  printf '%s' "${!name}" | depot ci secrets set "$name" --from-stdin "${scope[@]}" >/dev/null
  echo "copied secret $name"
done

for name in ${VARS:-}; do
  if [ -z "${!name:-}" ]; then
    echo "::warning::variable $name is empty or missing on GitHub; not copied"
    continue
  fi
  depot ci vars set "$name" --value "${!name}" "${scope[@]}" >/dev/null
  echo "copied variable $name"
done
