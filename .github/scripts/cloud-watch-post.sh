#!/usr/bin/env bash
# Sends the result of a cloud watch (cloud-health.yml, cloud-check.yml) to the
# staff's phones through Pushover, as the Worker's own alerts go
# (cloud/src/pushover.ts), when the staff need to hear it:
#
#   cloud-watch-post.sh <success|failure> <subject> [<detail>] [--every-failure]
#
# such as `failure "The cloud Worker's health check" "It answered 503."`.
#
# What was last sent comes from the workflow's last finished run: the outcome
# of its CHECK_STEP, and whether its STEP (this one) succeeded. This step fails
# when Pushover does not take the notice, so the next run sends it again.
#
# - A failure is sent unless the last run failed too and its notice went out,
#   or every time with --every-failure, at high priority: it also sounds in
#   the phone's quiet hours.
# - A success is sent only when the last run's failure notice went out, or
#   when the last run's "works again" did not: "works again".
#
# Reads PUSHOVER_TOKEN and PUSHOVER_USER (either unset: the result goes to the
# log only), WORKFLOW (its file name), CHECK_STEP, STEP, GH_TOKEN, GH_REPO,
# RUN_URL and RUN_ID. The detail comes from what was checked, so it is cut to
# letters, digits and a few marks.
set -euo pipefail

outcome=$1 subject=$2 detail=${3:-} every=${4:-}

# "<check outcome> <notice outcome>" of the newest finished run before this
# one that ran the check, or empty when there is none. Each workflow runs one
# check, so the few newest runs are enough.
previous() {
  local ids id found
  ids=$(gh api "repos/$GH_REPO/actions/workflows/$WORKFLOW/runs?status=completed&per_page=10" \
    --jq '.workflow_runs[] | select(.conclusion != "cancelled" and .conclusion != "skipped") | .id') || return 0
  for id in $ids; do
    [ "$id" = "$RUN_ID" ] && continue
    found=$(gh api "repos/$GH_REPO/actions/runs/$id/jobs" --jq "
      [.jobs[].steps[]] as \$s
      | (\$s | map(select(.name == \"$CHECK_STEP\")) | first | .conclusion) as \$check
      | (\$s | map(select(.name == \"$STEP\")) | first | .conclusion) as \$sent
      | if \$check == \"success\" or \$check == \"failure\" then \"\(\$check) \(\$sent)\" else empty end" 2>/dev/null) || continue
    if [ -n "$found" ]; then
      echo "$found"
      return 0
    fi
  done
}

before='' sent=''
read -r before sent <<<"$(previous)" || true
echo "now $outcome; before ${before:-nothing}, its notice ${sent:-none}"

case "$outcome" in
  failure)
    [ "$before" = failure ] && [ "$sent" = success ] && [ "$every" != --every-failure ] && exit 0
    clean=$(printf '%s' "$detail" | tr -cd 'A-Za-z0-9 :;,._()-' | cut -c1-200)
    title="$subject failed"
    message="${clean:-See the run.}"
    priority=1
    ;;
  success)
    # The last failure was told, or the last "works again" was not.
    { [ "$before" = failure ] && [ "$sent" = success ]; } ||
      { [ "$before" = success ] && [ "$sent" = failure ]; } || exit 0
    title="$subject works again"
    message="It passed."
    priority=0
    ;;
  *)
    echo "unknown outcome $outcome" >&2
    exit 2
    ;;
esac

echo "$title: $message"
if [ -z "${PUSHOVER_TOKEN:-}" ] || [ -z "${PUSHOVER_USER:-}" ]; then
  echo "::warning::PUSHOVER_TOKEN or PUSHOVER_USER is not set in the cloud-watch environment, so no notice was sent"
  exit 0
fi
# curl's errors are dropped, so they cannot print the token or the key.
if ! curl -fsS --max-time 20 -o /dev/null \
  --form-string "token=$PUSHOVER_TOKEN" --form-string "user=$PUSHOVER_USER" \
  --form-string "title=$title" --form-string "message=$message" \
  --form-string "priority=$priority" --form-string "url=$RUN_URL" \
  https://api.pushover.net/1/messages.json 2>/dev/null; then
  echo "::error::Pushover did not take the notice; the next run sends it again"
  exit 1
fi
