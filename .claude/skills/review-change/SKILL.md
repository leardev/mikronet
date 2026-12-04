---
name: review-change
description: "Mandatory review gate for every code change in this repository. Runs the four senior reviewers (senior-ux-designer, senior-developer, senior-security-engineer, senior-qa-engineer) in parallel on the pending change, loops fix → re-review until all four approve, then records the approval that unlocks `git commit`. Use after implementing any change and before committing, when the Stop or commit hook says the change is unreviewed, or when the user asks for a review."
argument-hint: "[what the change is meant to do]"
---

# Review gate: four senior reviewers

Every code change in this repository is reviewed by **all four** senior reviewers before it is
committed. The `git commit` hook (`.claude/hooks/review-gate.sh`) refuses to commit a change whose
exact git tree was not approved, so any edit after an approval needs a new round.

| Reviewer (subagent_type)   | Owns                                                                  |
| -------------------------- | --------------------------------------------------------------------- |
| `senior-ux-designer`       | usability, UniFi design system, mobile, accessibility, copy           |
| `senior-developer`         | correctness, design, API/DB contracts, performance; clippy + lint/tsc |
| `senior-security-engineer` | vulnerabilities, auth/roles, secrets, SSRF/injection; OSV + gitleaks  |
| `senior-qa-engineer`       | runs `backend-rs/build.sh test` and `e2e/run.sh`; coverage, edge cases|

## Procedure

### 1. Freeze the change

- `git status --short` and `git diff HEAD --stat`. No changes means there is nothing to review: say so and stop.
- Finish the implementation first. Don't edit files while a round is running: reviewers must see one
  consistent tree.
- `TREE=$(.claude/hooks/review-gate.sh tree)`: the id of HEAD plus every uncommitted change.
- `.claude/hooks/review-gate.sh reviewing` (again in every round), so the Stop hook knows a review is running.
- Write a short brief: what the change is meant to do (from the user's request or `$ARGUMENTS`), the
  changed files grouped by area (backend / frontend / e2e / migrations / data / CI / docs), and
  anything the reviewers should know (e.g. a dev stack is running at http://localhost:5173).

### 2. Run all four reviewers in parallel

Send **one message with four Agent tool calls**, one per reviewer above, so they run at the same time.
Give each the same prompt:

```
Review the pending change in <repo root> (the work tree; diff against HEAD).
Tree: <TREE>   Round: <n>
Intent: <one or two sentences>
Changed files:
<grouped list>
<Round 2+: "Previous findings and how each was addressed:" + list, and "Focus on the changes since
round <n-1>, verify the fixes, and re-check your whole area for anything the fixes broke.">
Follow your review instructions and reply in your output format, ending with VERDICT.
```

Never skip a reviewer, including for "small", docs-only or backend-only changes; a reviewer with
nothing in its area says so briefly and approves.

### 3. Act on the findings

- **BLOCKER / MAJOR**: fix every one. If you believe a finding is wrong, don't override it: explain
  why in the next round's brief and let that reviewer decide.
- **MINOR**: fix, unless it is out of scope; then list it in the report as accepted with the reason.
- **NIT**: fix when cheap.
- Missing tests that QA asks for are written by you (the implementer), not by QA.
- Conflicting advice between reviewers (e.g. UX vs security): pick the safer option, explain it to
  both in the next round; ask the user if it is a product decision.

If anything changed, recompute `TREE` and run **all four** again (step 2) with round n+1 and the
list of previous findings with how each was resolved. After 3 rounds without unanimous approval,
stop and ask the user, with the outstanding findings.

### 4. Record the approval

When all four return `VERDICT: APPROVE` on the same `TREE`, write the report **outside the work tree**
(a file inside the work tree would change the tree):

```bash
REPORT="$(git rev-parse --git-dir)/claude-review/report-draft.md"
```

Report format (the gate checks the `Tree:` line and the four verdict lines exactly):

```
# Review of <one-line summary>
Tree: <TREE>
Rounds: <n>
UX: APPROVE
Developer: APPROVE
Security: APPROVE
QA: APPROVE

## Accepted minor findings
- <finding> — <reason> (or "None.")

<the four final reviews, verbatim>
```

Then run `.claude/hooks/review-gate.sh approve "$REPORT"`. If it refuses because the tree moved on,
something changed after the round: review again.

### 5. Report to the user

Give a short summary: each reviewer's verdict, what was fixed across rounds, accepted minor findings,
the test runs QA reported (commands and results), and pre-existing issues found along the way that
are out of scope (for example advisories already in the lockfiles). Then commit if the user asked for
it (the commit hook now lets this exact tree through).
