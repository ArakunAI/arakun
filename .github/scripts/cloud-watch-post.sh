#!/usr/bin/env bash
# Posts the result of a cloud-watch.yml job to the staff channel in Discord,
# when the staff need to hear it:
#
#   cloud-watch-post.sh <job name> <success|failure> <subject> [<detail>] [--every-failure]
#
# such as `Health failure "the cloud Worker's health check" "it answered 503"`.
#
# A failure is posted when the job's last finished run did not fail, or every
# time with --every-failure (the machine check, which runs once a day and after
# a deploy). A success is posted only after a failure: "works again".
#
# Reads STAFF_WEBHOOK (unset: the result goes to the log only), GH_TOKEN,
# GH_REPO, RUN_URL and RUN_ID. The detail comes from what was checked, so it
# is cut to letters, digits and a few marks: nothing in it can format, link or
# ping.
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
    clean=$(printf '%s' "$detail" | tr -cd 'A-Za-z0-9 :,._()-' | cut -c1-200)
    content="**Alert:** $subject failed${clean:+ ($clean)}. <$RUN_URL>"
    ;;
  success)
    [ "$before" = failure ] || exit 0
    content="**Over:** $subject works again. <$RUN_URL>"
    ;;
  *)
    echo "unknown outcome $outcome" >&2
    exit 2
    ;;
esac

echo "$content"
if [ -z "${STAFF_WEBHOOK:-}" ]; then
  echo "::warning::STAFF_WEBHOOK is not set in the cloud-watch environment, so Discord heard nothing"
  exit 0
fi
body=$(CONTENT=$content python3 -I -c 'import json, os; print(json.dumps({"content": os.environ["CONTENT"], "allowed_mentions": {"parse": []}}))')
# The URL is a secret: curl's errors would print it, so they are replaced.
curl -fsS --max-time 20 -o /dev/null -H "Content-Type: application/json" -d "$body" "$STAFF_WEBHOOK" 2>/dev/null ||
  echo "::warning::the staff webhook did not take the post"
