#!/bin/sh
# Fails when dist/ is not what `npm run build:web` writes now, so a change to
# the app cannot ship to the page without its built copy. The desktop app
# embeds dist/ and the Worker in cloud/ serves it.
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
npx expo export --platform web --clear --output-dir "$tmp/dist" >"$tmp/log" 2>&1 || { cat "$tmp/log" >&2; exit 1; }
if ! diff -r dist "$tmp/dist"; then
  echo "mobile/dist is out of date: run 'npm run build:web' in mobile/ and commit it." >&2
  exit 1
fi
