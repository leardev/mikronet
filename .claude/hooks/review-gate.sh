#!/usr/bin/env bash
# Review gate: every change is reviewed by the four senior reviewers (UX, developer, security, QA)
# before it is committed. An approval is bound to the exact git tree that was reviewed (HEAD plus all
# uncommitted changes, ignored files excluded), so any later edit needs a new review. State lives in
# .git/claude-review/ (never committed). Requires git and jq. Tests: .claude/hooks/test-review-gate.sh
#
# This is a process guard for cooperating agents, not a security boundary: it catches `git commit`
# run through Claude's Bash tool. Merges, cherry-picks and commits made outside Claude are not gated.
#
# Commands for the review-change skill:
#   review-gate.sh tree               tree id of the pending change
#   review-gate.sh status             whether the pending change is approved (exit 1 if not)
#   review-gate.sh reviewing          mark the pending change as under review (quiets the Stop hook)
#   review-gate.sh approve <report>   record an approval; the report must name the current tree and
#                                     carry an APPROVE verdict, and no other verdict, from all four
# Claude Code hooks (JSON on stdin, see .claude/settings.json):
#   review-gate.sh hook-pre-commit    PreToolUse(Bash): deny `git commit` unless the pending change is
#                                     approved (fails closed: any error denies)
#   review-gate.sh hook-mark-dirty    PostToolUse(Edit|Write|…): note that this session changed files
#   review-gate.sh hook-stop          Stop: ask once per turn to review this session's unreviewed edits
set -euo pipefail

REVIEWERS=(UX Developer Security QA)
EMPTY_TREE=4b825dc642cb6eb9a060e54bf8d69288fbee4904

# Sets $top and $state for the repository containing directory $1 (default: current directory).
use_repo() {
  top=$(git -C "${1:-.}" rev-parse --show-toplevel 2>/dev/null) || return 1
  state="$(git -C "$top" rev-parse --path-format=absolute --git-common-dir)/claude-review"
  mkdir -p "$state/reports" "$state/dirty"
  touch "$state/approved"
}

head_tree() { git -C "$top" rev-parse -q --verify 'HEAD^{tree}' 2>/dev/null || echo "$EMPTY_TREE"; }

# Tree of HEAD plus every uncommitted change, from a copy of the index; the real index is untouched.
pending_tree() {
  local idx gitdir rc=0
  gitdir=$(git -C "$top" rev-parse --path-format=absolute --git-dir)
  idx=$(mktemp)
  # set -e does not apply inside $(…), so every step reports its own failure. cp -p keeps the index
  # mtime, which git needs to spot same-size edits.
  if [ -f "$gitdir/index" ]; then cp -p "$gitdir/index" "$idx" || rc=1; else rm -f "$idx"; fi
  [ "$rc" = 0 ] && GIT_INDEX_FILE=$idx git -C "$top" add -A :/ >/dev/null &&
    GIT_INDEX_FILE=$idx git -C "$top" write-tree || rc=1
  rm -f "$idx"
  return "$rc"
}

is_approved() { grep -qxF "$1" "$state/approved"; }

deny() {
  jq -n --arg r "$1" \
    '{hookSpecificOutput: {hookEventName: "PreToolUse", permissionDecision: "deny", permissionDecisionReason: $r}}' \
    2>/dev/null || { echo "$1" >&2; exit 2; }
  exit 0
}

pre_commit() {
  local input cmd cwd target match
  input=$(cat)
  # A command we can't parse is denied only if it looks like a commit
  if ! cmd=$(jq -er '.tool_input.command' <<<"$input" 2>/dev/null); then
    grep -q 'commit' <<<"$input" && deny "Review gate: could not read the command (is jq installed?); commit blocked."
    exit 0
  fi
  # `git … commit` at the start of a command, after a separator, quote or path (/usr/bin/git, sh -c '…').
  # An option or its value may contain quoted parts with spaces.
  local sq="'" part word pattern matches
  part="([^][:space:]\"$sq;&|()<>[]|\"[^\"]*\"|$sq[^$sq]*$sq|[][])"
  word="([^][:space:]\"$sq;&|()<>[-]|\"[^\"]*\"|$sq[^$sq]*$sq|[][])$part*"
  pattern="(^|[;&|({\"$sq/\`[:space:]])git([[:space:]]+-$part+([[:space:]]+$word)?)*[[:space:]]+commit(\$|[^-[:alnum:]_])"
  cmd=${cmd//$'\\\n'/ }
  matches=$(grep -oE "$pattern" <<<"$cmd") || exit 0
  trap 'deny "Review gate: the check itself failed, so the commit is blocked. Run .claude/hooks/review-gate.sh status to see why."' ERR

  cwd=$(jq -r '.cwd // empty' <<<"$input")
  cwd=${cwd:-$PWD}
  while IFS= read -r match; do
    # Judge the repository this commit runs in: its own `git -C <dir>` (not `commit -C <rev>` or another
    # command's -C) if that is a repository, else the session's directory
    target=$(sed -nE 's/.*git[[:space:]]+(.*[[:space:]])?-C[[:space:]]+("([^"]*)"|'"'"'([^'"'"']*)'"'"'|([^[:space:]]+)).*[[:space:]]commit.*/\3\4\5/p' <<<"$match")
    case "$target" in /*) ;; "") target=$cwd ;; *) target=$cwd/$target ;; esac
    use_repo "$target" || use_repo "$cwd" || continue
    check_repo
  done <<<"$matches"
  exit 0
}

# Denies unless what a commit in $top could record has been reviewed.
check_repo() {
  local pending index head staged unmatched
  # The ERR trap is not inherited by functions, so failures deny explicitly
  local failed="Review gate: could not snapshot the pending change, so the commit is blocked. Run .claude/hooks/review-gate.sh status to see why."
  pending=$(pending_tree) || deny "$failed"
  index=$(git -C "$top" write-tree) || deny "$failed"
  head=$(head_tree)
  # Staged content must be what the work tree (and so the review) holds, unless that exact index was approved
  if [ "$index" != "$head" ] && ! is_approved "$index"; then
    staged=$(git -C "$top" diff-tree -r --no-renames --name-only "$head" "$index")
    unmatched=$(git -C "$top" diff-tree -r --no-renames --name-only "$index" "$pending")
    if [ -n "$(comm -12 <(sort <<<"$staged") <(sort <<<"$unmatched") | sed '/^$/d')" ]; then
      deny "Review gate: the staged content differs from the work tree, so it was not reviewed. Stage the reviewed files again (git add) and retry."
    fi
  fi
  # Nothing differs from HEAD (message-only amend, empty commit) or the whole pending change is
  # approved (also covers committing an approved change in several parts)
  if [ "$pending" = "$head" ] || is_approved "$pending"; then return 0; fi
  deny "Review gate: the pending change ($pending) has not been approved by all four senior reviewers (UX, Developer, Security, QA). Run the review-change skill (/review-change), fix every finding, and record the approval with '.claude/hooks/review-gate.sh approve <report-file>' (review-change skill, step 4) before committing."
}

session_of() { jq -r '.session_id // "default"' <<<"$1" | tr -c 'A-Za-z0-9_.\n-' '_'; }

case "${1:-}" in
  tree)
    use_repo; pending_tree
    ;;

  status)
    use_repo; t=$(pending_tree)
    if [ "$t" = "$(head_tree)" ]; then echo "No uncommitted changes."
    elif is_approved "$t"; then echo "APPROVED: pending change $t (report: $state/reports/$t.md)"
    else echo "NOT REVIEWED: pending change $t has no approval yet. Run the review-change skill."; exit 1
    fi
    ;;

  reviewing)
    use_repo; t=$(pending_tree); echo "$t" > "$state/reviewing"; echo "Under review: $t"
    ;;

  approve)
    use_repo
    report=${2:?usage: review-gate.sh approve <report-file>}
    [ -f "$report" ] || { echo "Report not found: $report" >&2; exit 2; }
    t=$(pending_tree)
    if ! grep -qE "^Tree: $t\$" "$report"; then
      echo "Refused: the report must contain the line 'Tree: $t' (the change has moved on since the review, or the line is missing). Review the current change again." >&2
      exit 1
    fi
    problems=()
    for r in "${REVIEWERS[@]}"; do
      if ! grep -qE "^$r: APPROVE\$" "$report"; then problems+=("$r has no '$r: APPROVE' line")
      elif grep -E "^$r:" "$report" | grep -qvE "^$r: APPROVE\$"; then problems+=("$r has a verdict other than APPROVE")
      fi
    done
    if [ "${#problems[@]}" -gt 0 ]; then
      printf 'Refused: every reviewer must approve, and only approve:\n' >&2
      printf '  - %s\n' "${problems[@]}" >&2
      exit 1
    fi
    cp "$report" "$state/reports/$t.md"
    is_approved "$t" || echo "$t" >> "$state/approved"
    rm -f "$state/dirty/"* "$state/reviewing"
    echo "Approved $t. Report kept at $state/reports/$t.md"
    ;;

  hook-pre-commit)
    pre_commit
    ;;

  hook-mark-dirty)
    input=$(cat)
    cwd=$(jq -r '.cwd // empty' <<<"$input"); cwd=${cwd:-$PWD}
    use_repo "${CLAUDE_PROJECT_DIR:-$cwd}" || exit 0
    f=$(jq -r '.tool_input.file_path // .tool_input.notebook_path // empty' <<<"$input")
    case "$f" in
      "$top"/.git/*) ;;
      "$top"/*) touch "$state/dirty/$(session_of "$input")" ;;
    esac
    ;;

  hook-stop)
    input=$(cat)
    [ "$(jq -r '.stop_hook_active // false' <<<"$input")" = "true" ] && exit 0
    cwd=$(jq -r '.cwd // empty' <<<"$input"); cwd=${cwd:-$PWD}
    use_repo "${CLAUDE_PROJECT_DIR:-$cwd}" || exit 0
    marker="$state/dirty/$(session_of "$input")"
    [ -f "$marker" ] || exit 0
    t=$(pending_tree)
    if [ "$t" = "$(head_tree)" ]; then rm -f "$marker"; exit 0; fi
    is_approved "$t" && exit 0
    # A review of exactly this change is running (reviewers report back over several turns)
    [ "$(cat "$state/reviewing" 2>/dev/null)" = "$t" ] && exit 0
    jq -n '{decision: "block", reason: "Review gate: files were changed this session and the pending change has not been reviewed. Run the review-change skill (/review-change) so the senior UX, Developer, Security and QA reviewers check it, fix what they find, and record the approval. If the user explicitly said to skip or postpone the review, tell them the change is unreviewed and that committing it is blocked until it is reviewed."}'
    ;;

  *)
    sed -n '2,20p' "$0" >&2
    exit 2
    ;;
esac
