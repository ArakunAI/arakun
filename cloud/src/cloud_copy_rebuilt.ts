// SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
// Apart from cloud_copy.ts so its test can run it in Node (test/machine/).

/// Prints, one a line, the folders under $1 that a package manager or a build
/// makes again, as .gitignore patterns from $1. One with files in git stays in
/// the copy: without them git would show them as deleted, and an agent could
/// commit that. Runs as `agent`, since a repository's own git config can name
/// programs to run. A path with a line break is left out, so its folder is
/// copied.
export const REBUILT = `cd "$1" || exit 1
find . -type d \\( -name node_modules -o -name .venv -o -name __pycache__ -o -path '*/target/debug' -o -path '*/target/release' -o -path '*/.next/cache' -o -path '*/.gradle/caches' \\) -prune ! -path '*
*' -exec sh -c 'for d; do
  [ -z "$(git -C "\${d%/*}" ls-files -- "\${d##*/}" 2>/dev/null | head -n 1)" ] && printf "%s/\\n" "\${d#.}"
done; :' sh {} + 2>/dev/null | sed 's/[][\\\\*?]/\\\\&/g'
:`;
