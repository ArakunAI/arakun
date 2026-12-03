#!/usr/bin/env bash
# Sends the result of a cloud-watch.yml job to the staff's phones through
# Arakun's ntfy server (cloud/ntfy), when the staff need to hear it:
#
#   cloud-watch-post.sh <job name> <success|failure> <subject> [<detail>] [--every-failure]
#
# such as `Health failure "The cloud Worker's health check" "It answered 503."`.
#
# A failure is sent when the job's last finished run did not fail, or every
# time with --every-failure (the machine check, which runs once a day and after
# a deploy), at priority FAILURE_PRIORITY (default 4, high: the phone buzzes).
# A success is sent only after a failure, at the default priority: "works again".
#
# Reads NTFY_TOKEN (unset: the result goes to the log only), NTFY_URL, NTFY_TOPIC,
# GH_TOKEN, GH_REPO, RUN_URL and RUN_ID. The detail comes from what was checked,
# so it is cut to letters, digits and a few marks.
set -euo pipefail

job=$1 outcome=$2 subject=$3 detail=${4:-} every=${5:-}

# The conclusion of this job in the newest finished run before this one, or
# empty when none ran it. Skipped and cancelled runs do not count.
previous() {
  local ids id conclusion
  ids=$(gh api "repos/$GH_REPO/actions/workflows/cloud-watch.yml/runs?status=completed&per_page=30" \
    --jq '.workflow_runs[].id') || return 0
  for id in $ids; do
    [ "$id" = "$RUN_ID" ] && continue
    conclusion=$(gh api "repos/$GH_REPO/actions/runs/$id/jobs" \
      --jq ".jobs[] | select(.name == \"$job\") | .conclusion" 2>/dev/null || true)
    case "$conclusion" in
      success | failure) echo "$conclusion"; return 0 ;;
    esac
  done
}

before=$(previous)
echo "$job: $outcome now, ${before:-nothing} before"

case "$outcome" in
  failure)
    [ "$before" = failure ] && [ "$every" != --every-failure ] && exit 0
    clean=$(printf '%s' "$detail" | tr -cd 'A-Za-z0-9 :;,._()-' | cut -c1-200)
    title="$subject failed"
    message="${clean:-See the run.}"
    priority=${FAILURE_PRIORITY:-4}
    tags=rotating_light
    ;;
  success)
    [ "$before" = failure ] || exit 0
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
curl -fsS --max-time 20 -o /dev/null -H "Authorization: Bearer $NTFY_TOKEN" -H "Content-Type: application/json" \
  -d "$body" "${NTFY_URL:-https://ntfy.arakun.dev}/" 2>/dev/null ||
  echo "::warning::ntfy did not take the notice"
