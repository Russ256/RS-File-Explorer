#!/usr/bin/env bash
# Tests windows-ui-plan.sh, with a stand-in for gh that answers from files.
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cat > "$work/gh" <<'GH'
#!/usr/bin/env bash
case "$*" in
  *"/runs"*event=pull_request*) answer=$FAKE/runs ;;
  *"/compare/"*) echo "$*" > "$FAKE/compared"; answer=$FAKE/compare ;;
  *) exit 1 ;;
esac
[ -e "$answer" ] || exit 1
while [ "$1" != --jq ]; do shift; done
jq -r "$2" "$answer"
GH
chmod +x "$work/gh"
export FAKE=$work PATH="$work:$PATH" REPO=o/r BRANCH=feature/x HEAD=head BASE=base
export GITHUB_OUTPUT=$work/output GITHUB_STEP_SUMMARY=$work/summary

failed=0
# check <what> <expected names of machines, or "error"> <event> [parts]
check() {
  local got
  : > "$GITHUB_OUTPUT"
  if EVENT=$3 PARTS=${4:-} bash .github/windows-ui-plan.sh > /dev/null 2>&1; then
    got=$(sed -n 's/^machines=//p' "$GITHUB_OUTPUT" | jq -r 'map(.name) | join(" ")')
  else
    got=error
  fi
  if [ "$got" = "$2" ]; then echo "ok: $1"; else echo "FAILED: $1: '$got', not '$2'"; failed=1; fi
}
passed() { echo "{\"workflow_runs\": [$1]}" > "$work/runs"; }
# changed <status> <file>...
changed() {
  local status=$1
  shift
  printf '%s\n' "$@" | jq -R . | jq -s --arg status "$status" \
    '{status: $status, files: map({filename: .})}' > "$work/compare"
}
everything='files search settings'

check 'by hand, everything' "$everything" workflow_dispatch
check 'by hand, some parts' chosen workflow_dispatch 'home, search'
grep -q '"parts":"home,search"' "$GITHUB_OUTPUT" || { echo 'FAILED: the parts asked for'; failed=1; }
check 'by hand, a wrong part' error workflow_dispatch 'home,hoem'
check 'GitHub does not answer' "$everything" pull_request

passed ''
changed diverged src/win.rs README.md
check 'new, with code' "$everything" pull_request
grep -q 'base\.\.\.head' "$work/compared" || { echo 'FAILED: compares with the base'; failed=1; }
changed diverged LICENSE assets/screenshot.png .github/workflows/ci.yml README.md
check 'new, without code' '' pull_request
changed ahead .mcp.json CLAUDE.md
check 'new, only for Claude' '' pull_request
changed ahead .github/workflows/windows-ui.yml
check 'new, this workflow' "$everything" pull_request

passed '{"head_sha": "good"}'
changed ahead CLAUDE.md
check 'only text since it passed' '' pull_request
grep -q 'good\.\.\.head' "$work/compared" || { echo 'FAILED: compares with what passed'; failed=1; }
changed ahead tests/ui/parts/home.ps1
check 'a test since it passed' "$everything" pull_request
changed diverged CLAUDE.md
check 'rewritten since it passed' "$everything" pull_request
echo '{"status": "identical", "files": []}' > "$work/compare"
check 'nothing since it passed' '' pull_request
echo '{"status": "ahead", "files": [{"filename": "a.md", "previous_filename": "src/a.rs"}]}' > "$work/compare"
check 'code renamed to text' "$everything" pull_request

# Every part must be on one of the machines, or it is never run.
: > "$GITHUB_OUTPUT"
EVENT=workflow_dispatch PARTS='' bash .github/windows-ui-plan.sh > /dev/null
if diff <(sed -n 's/^machines=//p' "$GITHUB_OUTPUT" | jq -r '.[].parts | split(",")[]' | sort) \
  <(basename -s .ps1 tests/ui/parts/*.ps1 | sort); then
  echo 'ok: every part is on one machine'
else
  echo 'FAILED: every part is on one machine'
  failed=1
fi
exit $failed
