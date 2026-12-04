#!/usr/bin/env bash
# Tests for review-gate.sh in throwaway repositories (needs git and jq; no Docker). Never touches the
# real repository's review state.   Usage: .claude/hooks/test-review-gate.sh
set -uo pipefail
GATE="$(cd "$(dirname "$0")" && pwd)/review-gate.sh"
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
unset CLAUDE_PROJECT_DIR
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
pass=0 fail=0

check() { # check <description> <expected> <actual>
  if [ "$2" = "$3" ]; then pass=$((pass + 1)); else fail=$((fail + 1)); echo "FAIL: $1 — expected $2, got $3"; fi
}
# Decision of the PreToolUse hook for a command run in directory $2 (default: the test repo)
decision() {
  local out
  out=$(jq -n --arg c "$1" --arg d "${2:-$R}" '{tool_input: {command: $c}, cwd: $d}' | "$GATE" hook-pre-commit)
  [ $? -eq 2 ] && { echo deny; return; }
  jq -r '.hookSpecificOutput.permissionDecision // "allow"' <<<"${out:-{\}}"
}
stop() {
  local out
  out=$(jq -n --arg d "$R" --argjson a "${1:-false}" '{session_id: "s1", cwd: $d, stop_hook_active: $a}' | "$GATE" hook-stop)
  jq -r '.decision // "allow"' <<<"${out:-{\}}"
}
dirty() { jq -n --arg f "$1" --arg d "$R" '{session_id: "s1", cwd: $d, tool_input: {file_path: $f}}' | "$GATE" hook-mark-dirty; }
approve() { # approve the pending tree with the given verdict lines (default: all four APPROVE)
  local t; t=$(cd "$R" && "$GATE" tree)
  { echo "Tree: $t"; if [ $# -gt 0 ]; then printf '%s\n' "$@"; else printf '%s: APPROVE\n' UX Developer Security QA; fi; } > "$WORK/report.md"
  (cd "$R" && "$GATE" approve "$WORK/report.md" >/dev/null 2>&1)
}
new_repo() {
  R="$WORK/repo$RANDOM"; git init -q "$R"; cd "$R" || exit 1
  printf '.env\n' > .gitignore; echo one > a.txt; echo one > b.txt
  git add -A && git commit -qm init
}

# --- Commit detection --------------------------------------------------------
new_repo; echo change >> a.txt
for c in 'git commit -m x' 'git commit -am x' 'git commit -a -m x' 'git commit --all -m x' \
         'git add -A && git commit -m x' 'git -C . commit -m x' 'git -c user.name=x commit -m x' \
         'git --no-pager commit -m x' 'cd . && git commit -m x' '(git commit -m x)' '/usr/bin/git commit -m x' \
         "bash -c 'git commit -m x'" 'sh -c "git commit -m x"' 'git commit -m x a.txt' \
         'git commit -m x -- a.txt' 'git commit -i a.txt -m x' 'git commit --amend --no-edit'; do
  check "unreviewed: $c" deny "$(decision "$c")"
done
for c in 'git commit-tree abc' 'grep commit file' 'git log --grep commit' 'git status' 'ls'; do
  check "not a commit: $c" allow "$(decision "$c")"
done

for c in 'git commit; echo' 'git add -A && git commit&& git push' "bash -c 'git add -A; git commit'" \
         'git commit>log' '(git commit)' 'git -c user.name="A B" commit -am x' $'git \\\ncommit -am x' \
         'git commit -C HEAD' 'git status | grep -C 2 x; git commit -am x'; do
  check "unreviewed: $c" deny "$(decision "$c")"
done
mkdir -p "$WORK/r r"; git clone -q "$R" "$WORK/r r/c"; echo y >> "$WORK/r r/c/a.txt"
check "-C path with a space" deny "$(decision "git -C \"$WORK/r r/c\" commit -am x" "$WORK")"

# --- Staged content that differs from the work tree ---------------------------
new_repo; echo UNREVIEWED > a.txt; git add a.txt; echo one > a.txt
check "staged only, work tree restored" deny "$(decision 'git commit -m x')"
echo other > a.txt; approve
check "staged differs from approved work tree" deny "$(decision 'git commit -m x')"

# --- Snapshot failure ---------------------------------------------------------
new_repo; echo change >> a.txt; echo secret > locked.txt; chmod 000 locked.txt
if [ ! -r locked.txt ]; then check "git add fails: deny" deny "$(decision 'git commit -am x' 2>/dev/null)"; fi

# --- Nothing to commit -------------------------------------------------------
new_repo
check "clean tree, amend message" allow "$(decision 'git commit --amend -m new')"
check "clean tree, ignored .env" allow "$(echo SECRET=1 > .env; decision 'git commit -am x')"

# --- Approval lifecycle ------------------------------------------------------
new_repo; echo change >> a.txt; echo new > c.txt
check "status before approval" 1 "$("$GATE" status >/dev/null; echo $?)"
approve 'UX: APPROVE' 'Developer: APPROVE' 'Security: APPROVE'
check "approve refused without QA" 1 "$("$GATE" status >/dev/null; echo $?)"
approve 'UX: APPROVE' 'Developer: APPROVE' 'Security: APPROVE' 'QA: APPROVE' 'QA: CHANGES REQUESTED'
check "approve refused with conflicting verdict" 1 "$("$GATE" status >/dev/null; echo $?)"
approve 'UX: APPROVE ' 'Developer: APPROVE' 'Security: APPROVE' 'QA: APPROVE'
check "approve refused with trailing space" 1 "$("$GATE" status >/dev/null; echo $?)"
printf 'Tree: 0000\nUX: APPROVE\nDeveloper: APPROVE\nSecurity: APPROVE\nQA: APPROVE\n' > "$WORK/bad.md"
check "approve refused with wrong tree" 1 "$("$GATE" approve "$WORK/bad.md" >/dev/null 2>&1; echo $?)"
approve
check "status after approval" 0 "$("$GATE" status >/dev/null; echo $?)"
for c in 'git commit -am x' 'git add -A && git commit -m x' 'git commit -m x a.txt'; do
  check "approved: $c" allow "$(decision "$c")"
done
# Commit part of the approved change, then the rest
git add a.txt && git commit -qm part1
check "rest of approved change after partial commit" allow "$(decision 'git add -A && git commit -m part2')"
git add -A && git commit -qm part2
# Regression: HEAD's tree is in the approved list; new unreviewed work must still be denied
echo later >> b.txt; echo newer > d.txt
for c in 'git commit -am x' 'git add -A && git commit -m x' 'git commit -m x b.txt' 'git commit -i b.txt -m x'; do
  check "after approved commit, new work: $c" deny "$(decision "$c")"
done
# Regression: approved tree staged, then edited again
new_repo; echo change >> a.txt; approve; git add -A; echo fixup >> a.txt
check "approved tree staged, then edited: commit -am" deny "$(decision 'git commit -am x')"
check "approved tree staged, then edited: plain commit" deny "$(decision 'git commit -m x')"

# --- Target repository -------------------------------------------------------
new_repo; OTHER=$R; echo change >> a.txt
new_repo
check "-C points at an unreviewed repo" deny "$(decision "git -C $OTHER commit -am x" "$R")"
check "-C quoted path" deny "$(decision "git -C \"$OTHER\" commit -am x" "$R")"
check "commit in a repo outside the project" allow "$(decision 'git commit -m x' "$WORK")"
mkdir -p "$WORK/plain"
check "cwd outside any repo" allow "$(decision 'git commit -m x' "$WORK/plain")"

# --- Fail closed -------------------------------------------------------------
check "unparsable input mentioning commit" deny "$(out=$(echo 'not json git commit' | "$GATE" hook-pre-commit 2>/dev/null); rc=$?; { [ $rc -eq 2 ] || grep -q '"deny"' <<<"$out"; } && echo deny || echo allow)"
check "unparsable input without commit" allow "$(echo 'not json' | "$GATE" hook-pre-commit >/dev/null 2>&1; [ $? -eq 0 ] && echo allow || echo deny)"

# --- Stop hook ---------------------------------------------------------------
new_repo
check "stop: no edits this session" allow "$(stop)"
echo change >> a.txt; dirty "$R/a.txt"
check "stop: unreviewed edits" block "$(stop)"
check "stop: already continued once" allow "$(stop true)"
"$GATE" reviewing >/dev/null
check "stop: review of this tree running" allow "$(stop)"
echo more >> a.txt
check "stop: edited after review started" block "$(stop)"
approve
check "stop: approved" allow "$(stop)"
dirty "$R/.git/config"; dirty "$WORK/elsewhere.txt"; dirty "$R-sibling/x"
git checkout -q -- a.txt
check "stop: changes reverted, marker cleared" allow "$(stop)"
echo x >> a.txt; dirty "$WORK/elsewhere.txt"
check "stop: edits outside the repo don't count" allow "$(stop)"

# --- Empty repository --------------------------------------------------------
R="$WORK/empty"; git init -q "$R"; cd "$R" || exit 1
check "empty repo, nothing to commit" allow "$(decision 'git commit -m x')"
echo a > a.txt
check "empty repo, new file" deny "$(decision 'git add -A && git commit -m x')"

echo "review-gate tests: $pass passed, $fail failed"
[ "$fail" -eq 0 ]
