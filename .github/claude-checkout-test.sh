#!/usr/bin/env bash
# Tests the steps of claude.yml that decide which pull requests Claude may check out. It runs
# their scripts as they are in that file, with stand-ins for gh and git.
set -euo pipefail
cd "$(dirname "$0")/.."

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cat > "$work/gh" <<'GH'
#!/usr/bin/env bash
case "$*" in
  "api repos/o/r/pulls/7") cat "$FAKE/pull" ;;
  "api -X GET repos/o/r/activity -f ref=refs/heads/fix/x -f per_page=1") cat "$FAKE/activity" ;;
  "pr checkout 7") ;;
  *) echo "Not expected: gh $*" >&2; exit 1 ;;
esac
GH
printf '#!/usr/bin/env bash\necho "$HEAD_NOW"\n' > "$work/git"
chmod +x "$work/gh" "$work/git"
export FAKE=$work PATH="$work:$PATH" GITHUB_REPOSITORY=o/r NUMBER=7 GITHUB_OUTPUT=$work/output

# script <name of the step>: what its "run: |" has.
script() {
  awk -v step="      - name: $1" '
    $0 == step { found = 1; next }
    found && /^      - / { exit }
    found && /^        run: \|$/ { inside = 1; next }
    inside { sub(/^          /, ""); print }' .github/workflows/claude.yml
}
script 'Refuse a fork, or a push after the comment' > "$work/refuse.sh"
script 'Check out the pull request' > "$work/checkout.sh"

failed=0
# check <what> <expected> <got>
check() {
  if [ "$3" = "$2" ]; then echo "ok: $1"; else echo "FAILED: $1: '$3', not '$2'"; failed=1; fi
}
# refuse <repository of the branch> <activity> <time of the comment>: what the step says.
refuse() {
  echo "{\"head\": {\"ref\": \"fix/x\", \"repo\": $1}, \"base\": {\"repo\": {\"full_name\": \"o/r\"}}}" > "$work/pull"
  echo "$2" > "$work/activity"
  : > "$GITHUB_OUTPUT"
  # As GitHub runs it.
  if COMMENTED_AT=$3 bash -e "$work/refuse.sh" > "$work/said" 2>&1; then
    cat "$GITHUB_OUTPUT"
  else
    sed -n 's/^::error:://p' "$work/said"
  fi
}
ours='{"full_name": "o/r"}'
push='[{"timestamp": "2026-12-27T16:44:17Z", "after": "abc"}]'
changed='The branch has changed since the comment. Comment again to use it as it is now.'
unknown="Can't tell whether the branch has changed since the comment."
fork="Claude doesn't work on pull requests from forks."

check 'pushed before the comment' 'commit=abc' "$(refuse "$ours" "$push" 2026-12-27T16:44:18Z)"
check 'pushed after the comment' "$changed" "$(refuse "$ours" "$push" 2026-12-27T16:44:16Z)"
check 'pushed in the same second' "$changed" "$(refuse "$ours" "$push" 2026-12-27T16:44:17Z)"
check 'no push is known' "$unknown" "$(refuse "$ours" '[]' 2026-12-27T16:44:18Z)"
check 'no time for the comment' "$unknown" "$(refuse "$ours" "$push" '')"
check 'a fork' "$fork" "$(refuse '{"full_name": "x/r"}' "$push" 2026-12-27T16:44:18Z)"
check 'a fork that is gone' "$fork" "$(refuse null "$push" 2026-12-27T16:44:18Z)"

# checkout <commit that is checked out>: whether the step goes on, if abc was looked at.
checkout() {
  if HEAD_NOW=$1 COMMIT=abc bash -e "$work/checkout.sh" > /dev/null 2>&1; then echo yes; else echo no; fi
}
check 'the commit that was looked at' yes "$(checkout abc)"
check 'a push while this was running' no "$(checkout def)"
exit $failed
