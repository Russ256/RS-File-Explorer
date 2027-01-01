#!/usr/bin/env bash
# Decides which machines the Windows UI workflow starts, and writes them to its output as JSON:
# all of them, one with the parts that were asked for (PARTS), or none if nothing that the tests
# could notice has changed. windows-ui-plan-test.sh tests it.
set -euo pipefail

# Each machine builds the app and runs some of the parts of the tests, chosen so that all take
# about as long.
all='[
  {"name": "files", "parts": "files,shortcuts,linux,cloud,menus,tree,replace,tabs,window"},
  {"name": "search", "parts": "search,home,drives,folders"},
  {"name": "settings", "parts": "extensions,taskbar,settings,clicks,network,share,details"}
]'

# Whether none of the files in a comparison matters to the tests. GitHub lists 300 files at most.
# shellcheck disable=SC2016
harmless='(.files | length) < 300 and ([.files[] | .filename, .previous_filename // empty] | all(
  endswith(".md") or . == "LICENSE" or . == ".gitignore" or . == ".mcp.json" or
  . == "assets/screenshot.png" or
  (startswith(".github/") and . != ".github/workflows/windows-ui.yml" and
    . != ".github/windows-ui-plan.sh")))'

plan() {
  echo "machines=$(jq -c . <<< "$1")" >> "$GITHUB_OUTPUT"
  echo "$2" | tee -a "$GITHUB_STEP_SUMMARY"
}

if [ "$EVENT" != pull_request ]; then
  parts=${PARTS//[[:space:]]/}
  if [ -z "$parts" ]; then
    plan "$all" 'All parts were asked for.'
    exit
  fi
  # A wrong name would otherwise only be noticed on Windows, after building the app.
  if ! jq -e --arg parts "$parts" \
    '([.[].parts | split(",")[]]) as $known | $parts | split(",") | all(IN($known[]))' \
    <<< "$all" > /dev/null; then
    echo "::error::Not all of these are parts of the tests: $parts"
    exit 1
  fi
  plan "$(jq -n --arg parts "$parts" '[{name: "chosen", parts: $parts}]')" "Only these parts were asked for: $parts."
  exit
fi

# Comparing with the commit that last passed, not the last push, means a run that failed or was
# cancelled is not passed over. Runs that were started by hand don't count, as they can leave out
# parts. If anything here fails, the app is tested.
passed=$(gh api -X GET "repos/$REPO/actions/workflows/windows-ui.yml/runs" \
  -f branch="$BRANCH" -f event=pull_request -f status=success -f per_page=1 \
  --jq '.workflow_runs[0].head_sha // empty') || passed=
if [ -n "$passed" ]; then
  # "ahead" rules out rewritten history.
  skip=$(gh api "repos/$REPO/compare/$passed...$HEAD" \
    --jq "(.status == \"identical\" or .status == \"ahead\") and $harmless") || skip=false
else
  skip=$(gh api "repos/$REPO/compare/$BASE...$HEAD" --jq "$harmless") || skip=false
fi
if [ "$skip" = true ]; then
  plan '[]' "Nothing that the tests could notice has changed since ${passed:-the base branch}."
else
  plan "$all" "All parts are tested. Last passed: ${passed:-none}."
fi
