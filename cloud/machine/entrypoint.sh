#!/bin/sh
# SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 (see cloud/LICENSE)
# The cloud machine's first process, as root. The machine's object
# (cloud/src/cloud_machine.ts) starts the container with:
#
#   ARAKUN_CLOUD_NAME            the machine's name on the account
#   ARAKUN_CLOUD_BASE            the account host, such as https://app.arakun.dev
#   ARAKUN_CLOUD_SESSION         a `cloud` session, good only at this label's door
#   ARAKUN_CLOUD_SESSION_ID      its public id
#   ARAKUN_CLOUD_GITHUB_ID       the owner
#   ARAKUN_CLOUD_LOGIN           the owner's login
#   ARAKUN_CLOUD_IDENTITY        the relay key (PKCS#8, base64url), on a start
#   ARAKUN_CLOUD_IDENTITY_PUBLIC from the image only, with its public half
#   ARAKUN_CLOUD_MODEL           the owner's model credentials, for model-env;
#   ARAKUN_CLOUD_VERTEX          empty when the owner gave none
#   ARAKUN_CLOUD_SIGNIN_KEY      opens the plan sign-ins sealed before the
#                                snapshot, on a start from one
#   ARAKUN_CLOUD_SERVER_VERSION  what machine/update brings the disk to,
#   ARAKUN_CLOUD_CLAUDE_ACP      when the Worker names them; the server
#   ARAKUN_CLOUD_CODEX_ACP       waits for it, ARAKUN_CLOUD_UPDATE_SECONDS
#   ARAKUN_CLOUD_UPDATE_SECONDS  at most, only on a disk with nothing to run
#
# It writes the sign-in where the server reads it (account.json), the relay key
# into phone.json on the first start, and starts `arakun-server serve` as
# `arakun` with none of these variables. A new session comes with every start;
# the object removes account.json before it snapshots the disk. The model
# credentials go to model-env, which keeps them for as-agent: the server never
# has them.
set -eu
umask 077

home=/home/arakun
dir=$home/.local/share/arakun/server

fail() {
  echo "cloud machine: $*" >&2
  exit 1
}

# Each value goes into JSON as it is, so each must have the shape it should.
matches() {
  printf '%s\n' "$1" | grep -Eqx "$2"
}
matches "${ARAKUN_CLOUD_BASE:-}" 'https?://[A-Za-z0-9.-]+(:[0-9]+)?' || fail "ARAKUN_CLOUD_BASE is not an origin"
matches "${ARAKUN_CLOUD_SESSION:-}" '[A-Za-z0-9_-]{43}' || fail "ARAKUN_CLOUD_SESSION is missing"
matches "${ARAKUN_CLOUD_SESSION_ID:-}" '[0-9a-f]{32}' || fail "ARAKUN_CLOUD_SESSION_ID is missing"
matches "${ARAKUN_CLOUD_GITHUB_ID:-}" '[1-9][0-9]{0,15}' || fail "ARAKUN_CLOUD_GITHUB_ID is missing"
matches "${ARAKUN_CLOUD_LOGIN:-}" '[A-Za-z0-9_-]{1,39}' || fail "ARAKUN_CLOUD_LOGIN is missing"
[ -n "${ARAKUN_CLOUD_NAME:-}" ] || fail "ARAKUN_CLOUD_NAME is missing"

# Writes stdin to $1 for `arakun` alone, in one rename.
write_private() {
  cat >"$1.new"
  chown arakun:arakun "$1.new"
  chmod 600 "$1.new"
  mv -f "$1.new" "$1"
}

for d in "$home/.local" "$home/.local/share" "$home/.local/share/arakun" "$dir"; do
  install -d -o arakun -g arakun -m 700 "$d"
done

# The first start from the image: the server takes the key from here into its
# own store and rewrites the file without it.
if [ ! -e "$dir/phone.json" ]; then
  matches "${ARAKUN_CLOUD_IDENTITY:-}" '[A-Za-z0-9_-]+' || fail "no phone.json and no ARAKUN_CLOUD_IDENTITY"
  matches "${ARAKUN_CLOUD_IDENTITY_PUBLIC:-}" '[A-Za-z0-9_-]+' || fail "ARAKUN_CLOUD_IDENTITY_PUBLIC is missing"
  write_private "$dir/phone.json" <<EOF
{"enabled":true,"port":7474,"reach":"relay","identity":"$ARAKUN_CLOUD_IDENTITY","identity_public":"$ARAKUN_CLOUD_IDENTITY_PUBLIC","relay_base":"$ARAKUN_CLOUD_BASE","devices":[]}
EOF
fi

write_private "$dir/account.json" <<EOF
{"base":"$ARAKUN_CLOUD_BASE","session":"$ARAKUN_CLOUD_SESSION","session_id":"$ARAKUN_CLOUD_SESSION_ID","github_id":$ARAKUN_CLOUD_GITHUB_ID,"login":"$ARAKUN_CLOUD_LOGIN"}
EOF

# Every start: with none given, this removes what an older disk may hold.
/opt/arakun/bin/model-env

# GitHub (cloud/src/cloud_github.ts). The object hands this start's HTTPS to
# github.com to the Worker, which adds the token git needs from outside the
# container. Cloudflare ends that TLS with a CA it makes for each start and
# writes here before this runs; trusting it is what lets git through. Without a
# GitHub App there is none, and one an older disk trusts goes.
ca=/etc/cloudflare/certs/cloudflare-containers-ca.crt
trusted=/usr/local/share/ca-certificates/cloudflare-containers-ca.crt
if [ -r "$ca" ]; then
  install -m 644 "$ca" "$trusted"
else
  rm -f "$trusted"
fi
update-ca-certificates --fresh >/dev/null 2>&1

# The server and the adapters, on this disk, at the versions the Worker
# names. Only those go to the update: no session, key or credential, so none
# can land in a file it writes. A disk that has a server and the adapters
# starts on them at once, after switching to what the last start's update
# staged, and this start's update runs beside the server: its versions wait
# for the next start, so nothing a running session uses changes under it.
# Only a disk with nothing to run waits, within the time limit; past it, or
# when a part fails, the server starts with what the disk has, and the status
# says so.
seconds=${ARAKUN_CLOUD_UPDATE_SECONDS:-}
matches "$seconds" '[1-9][0-9]{0,3}' || seconds=120
update() {
  env -i PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin HOME=/root \
    ARAKUN_CLOUD_SERVER_VERSION="${ARAKUN_CLOUD_SERVER_VERSION:-}" \
    ARAKUN_CLOUD_CLAUDE_ACP="${ARAKUN_CLOUD_CLAUDE_ACP:-}" \
    ARAKUN_CLOUD_CODEX_ACP="${ARAKUN_CLOUD_CODEX_ACP:-}" \
    "$@"
}
later=
if update timeout -k 5 "$seconds" /opt/arakun/bin/update promote; then
  later=1
elif ! update timeout -k 5 "$seconds" /opt/arakun/bin/update; then
  echo "cloud machine: the update stopped after ${seconds}s; starting what the disk has" >&2
fi
[ -x /usr/local/bin/arakun-server ] || fail "no arakun-server on the disk, and the update could not install one"
# Beside the server nobody waits for it, so it may take longer, at a lower
# CPU priority than the server's. One cut short starts over at the next start.
if [ -n "$later" ]; then
  update nice -n 10 timeout -k 5 600 /opt/arakun/bin/update later &
fi

base=$ARAKUN_CLOUD_BASE
name=$ARAKUN_CLOUD_NAME
unset ARAKUN_CLOUD_SERVER_VERSION ARAKUN_CLOUD_CLAUDE_ACP ARAKUN_CLOUD_CODEX_ACP ARAKUN_CLOUD_UPDATE_SECONDS
unset ARAKUN_CLOUD_MODEL ARAKUN_CLOUD_VERTEX ARAKUN_CLOUD_SIGNIN_KEY
unset ARAKUN_CLOUD_SESSION ARAKUN_CLOUD_SESSION_ID ARAKUN_CLOUD_IDENTITY ARAKUN_CLOUD_IDENTITY_PUBLIC

# As `arakun`, with an environment of its own: nothing of this one, the
# session above least of all. HOSTNAME is the name the relay shows. Terminals
# start through machine/run as `agent` (ARAKUN_SERVER_TERMINAL), in bash.
# The owner signs Claude Code and Codex in as `agent`, so the server looks for
# the sign-ins in that home (ARAKUN_AGENT_HOME), and reads the files only
# `agent` may open through the terminal program. New environments' worktrees
# go under /work (ARAKUN_WORKSPACES): `agent` cannot enter the server's home.
# Agents run sandboxed unless the owner turns it off for a project
# (ARAKUN_SERVER_SANDBOX): bubblewrap starts as `agent` through machine/run
# (ARAKUN_BWRAP), and each sandbox keeps its folder and its /tmp where both
# users may write (ARAKUN_SANDBOXES). A server that has no sandbox of its own
# yet ignores all three.
as_arakun() {
  setpriv --reuid=arakun --regid=arakun --init-groups -- env -i \
    PATH=/usr/local/bin:/usr/bin:/bin HOME="$home" USER=arakun LOGNAME=arakun LANG=C.UTF-8 SHELL=/bin/bash \
    HOSTNAME="$name" ARAKUN_TEAMS_URL="$base" ARAKUN_SERVER_DIR="$dir" \
    ARAKUN_CLAUDE_ACP=/opt/arakun/bin/claude-acp ARAKUN_CODEX_ACP=/opt/arakun/bin/codex-acp \
    ARAKUN_SERVER_TERMINAL=/opt/arakun/bin/terminal ARAKUN_AGENT_HOME=/home/agent \
    ARAKUN_WORKSPACES=/work/arakun-workspaces \
    ARAKUN_SERVER_SANDBOX=1 ARAKUN_BWRAP=/opt/arakun/bin/sandbox ARAKUN_SANDBOXES=/var/lib/arakun-sandboxes \
    sh -c 'umask 002 && exec "$@"' sh "$@"
}

# The server goes last when memory runs out (as-agent puts the agents first).
# Lowering the score takes a capability the container may not give; without it
# the server keeps the default, still below the agents.
echo -500 >/proc/self/oom_score_adj 2>/dev/null || true

as_arakun arakun-server serve --reach relay --relay "$base" --service &
server=$!
trap 'kill -TERM "$server" 2>/dev/null || true' TERM INT

# Sessions may start in /work. Once per disk: the server keeps the list.
if [ ! -e "$dir/.work-added" ]; then
  for _ in $(seq 60); do
    [ -S "$dir/server.sock" ] && break
    sleep 1
  done
  if as_arakun arakun-server add --agent claude /work; then
    touch "$dir/.work-added"
  fi
fi

# `wait` returns early when the trap runs; wait until the server is gone.
status=0
wait "$server" || status=$?
while kill -0 "$server" 2>/dev/null; do
  status=0
  wait "$server" || status=$?
done
exit "$status"
