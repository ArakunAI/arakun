#!/bin/sh
# Starts this worktree's target/ with the third-party crates another worktree of this
# repository has compiled, so its first build compiles only Arakun's own. macOS only:
# the copies are APFS clones, which take seconds and no disk space until a file changes.
#
#   tools/warm-target.sh [--check]
#
#   --check  only say which worktree it would copy from; exit 1 if there is none
#
# It can be the project's setup script in Arakun. When there is nothing to copy it says
# why and exits 0, and the first build compiles everything, as it does without this.
set -eu

here=$(cd "$(dirname "$0")/.." && pwd -P)
check=0
case ${1:-} in
  '') ;;
  --check) check=1 ;;
  -h|--help) sed -n '2,11p' "$0"; exit 0 ;;
  *) echo "warm-target: unknown option $1" >&2; exit 2 ;;
esac

# nothing WHY: says why there is nothing to copy, and ends the script.
nothing() {
  echo "warm-target: $*"
  exit $check
}

[ "$(uname)" = Darwin ] || nothing "only on macOS"
[ -z "${CARGO_TARGET_DIR:-}${CARGO_BUILD_TARGET_DIR:-}" ] ||
  nothing "cargo builds outside this worktree (CARGO_TARGET_DIR)"
to=$here/target/debug/build
[ ! -e "$to" ] || nothing "target/ already has a build"

# locked FILE CMD...: runs CMD while holding cargo's lock on a target folder, so no build
# changes it meanwhile. Exits 75 when a build has it now. macOS has no flock command.
locked() {
  /usr/bin/perl -e '
    use Fcntl ":flock";
    open(my $lock, "<", shift) or exit 75;
    flock($lock, LOCK_SH | LOCK_NB) or exit 75;
    exit(system(@ARGV) ? 1 : 0);' "$@"
}

# The worktree with the most compiled crates that has the same dependencies and Rust,
# is not building and is on this volume (a clone cannot leave it).
volume=$(stat -f %d "$here")
from='' most=0 busy=0
while IFS= read -r tree; do
  build=$tree/target/debug/build
  if [ "$tree" = "$here" ] || [ ! -d "$build" ]; then continue; fi
  [ "$(stat -f %d "$build")" = "$volume" ] || continue
  cmp -s "$tree/Cargo.lock" "$here/Cargo.lock" || continue
  cmp -s "$tree/rust-toolchain.toml" "$here/rust-toolchain.toml" || continue
  count=$(find "$build" -mindepth 2 -maxdepth 2 | wc -l)
  [ "$count" -gt "$most" ] || continue
  if locked "$tree/target/debug/.cargo-build-lock" true; then
    from=$tree most=$count
  else
    busy=1
  fi
done <<EOF
$(git -C "$here" worktree list --porcelain | sed -n 's/^worktree //p')
EOF
if [ -z "$from" ]; then
  [ $busy = 0 ] || nothing "the worktrees with the same Cargo.lock are building now"
  nothing "no other worktree has a build with the same Cargo.lock"
fi
if [ $check = 1 ]; then
  echo "warm-target: can copy from $from"
  exit 0
fi

# Leave out Arakun's own crates. Cargo gives them the same names in every worktree and
# goes by file dates, so it could take another branch's code for this one's. Leave out
# CEF too: its build script links the .cef-sdk of the worktree it ran in.
skip=$(cd "$here" && git ls-files 'Cargo.toml' '*/Cargo.toml' |
  while IFS= read -r manifest; do sed -n 's/^name = "\(.*\)"$/\1/p' "$manifest" | head -n 1; done)
skip="$skip
cef
cef-dll-sys"

# Copied next to target/ and moved in when complete, so a copy that stops halfway leaves
# nothing for cargo to trust. .gitignore has /target-*.
tmp=$here/target-warm-$$
trap 'rm -rf "$tmp"' EXIT
trap 'exit 130' INT TERM
mkdir "$tmp"
# /bin/cp: a cp from Homebrew's coreutils has no -c.
# shellcheck disable=SC2016 # the inner sh expands these
locked "$from/target/debug/.cargo-build-lock" sh -c '
  cd "$1" && ls | grep -vxF "$3" | tr "\n" "\0" |
    xargs -0 -n 40 -P 4 sh -c '\''to=$0; exec /bin/cp -Rpc "$@" "$to"'\'' "$2"
' sh "$from/target/debug/build" "$tmp" "$skip" || {
  echo "warm-target: could not copy from $from; the first build compiles everything" >&2
  exit 1
}

# Cargo marks a target/ it makes itself as a cache that backups skip; do the same.
if [ ! -d "$here/target" ]; then
  mkdir "$here/target"
  tmutil addexclusion "$here/target" 2>/dev/null || true
  cp "$from/target/CACHEDIR.TAG" "$here/target/" 2>/dev/null || true
fi
mkdir -p "$here/target/debug"
# A build may have started since the check at the top; mv would put the copy inside it.
[ ! -e "$to" ] || nothing "a build started in target/ meanwhile"
mv "$tmp" "$to"
echo "warm-target: copied the compiled dependencies of $from"
