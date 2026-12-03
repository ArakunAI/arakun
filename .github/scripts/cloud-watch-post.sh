#!/usr/bin/env bash
# Sends the result of a cloud watch (cloud-health.yml, cloud-check.yml) to the
# staff's phones through Arakun's ntfy server (cloud/ntfy), when the staff need
# to hear it:
#
#   cloud-watch-post.sh <success|failure> <subject> [<detail>] [--every-failure]
#
# such as `failure "The cloud Worker's health check" "It answered 503."`.
#
# What was last sent comes from the workflow's last finished run: the outcome
# of its CHECK_STEP, and whether its STEP (this one) succeeded. This step fails
# when ntfy does not take the notice, so the next run sends it again.
#
# - A failure is sent unless the last run failed too and its notice went out,
#   or every time with --every-failure, at priority FAILURE_PRIORITY (default
#   4, high: the phone buzzes).
# - A success is sent only when the last run's failure notice went out, or
#   when the last run's "works again" did not: "works again".
#
# Reads NTFY_TOKEN (unset: the result goes to the log only), NTFY_URL,
# NTFY_TOPIC, WORKFLOW (its file name), CHECK_STEP, STEP, GH_TOKEN, GH_REPO,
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
    priority=${FAILURE_PRIORITY:-4}
    tags=rotating_light
    ;;
  success)
    # The last failure was told, or the last "works again" was not.
    { [ "$before" = failure ] && [ "$sent" = success ]; } ||
      { [ "$before" = success ] && [ "$sent" = failure ]; } || exit 0
    title="$subject works again"
    message="It passed."
    priority=3
    tags=white_check_mark
    ;;
  *)
    echo "unknown outcome $outcome" >&2
    exit 2
    ;;
esac

echo "$title: $message"
if [ -z "${NTFY_TOKEN:-}" ]; then
  echo "::warning::NTFY_TOKEN is not set in the cloud-watch environment, so no notice was sent"
  exit 0
fi
body=$(TITLE=$title MESSAGE=$message PRIORITY=$priority TAGS=$tags python3 -I -c '
import json, os
e = os.environ
print(json.dumps({"topic": e.get("NTFY_TOPIC") or "arakun-alerts", "title": e["TITLE"], "message": e["MESSAGE"],
                  "priority": int(e["PRIORITY"]), "tags": [e["TAGS"]], "click": e["RUN_URL"]}))')
# The header holds the token: curl's errors could print it, so they are replaced.
if ! curl -fsS --max-time 20 -o /dev/null -H "Authorization: Bearer $NTFY_TOKEN" -H "Content-Type: application/json" \
  -d "$body" "${NTFY_URL:-https://ntfy.arakun.dev}/" 2>/dev/null; then
  echo "::error::ntfy did not take the notice; the next run sends it again"
  exit 1
fi
