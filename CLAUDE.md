# CLAUDE.md

@AGENTS.md
@.github/copilot-instructions.md

## Claude Code workflow

0. **Branch** — before the first edit of a feature or fix, create `feature/<name>` or `bugfix/<name>`
   from an up-to-date `main` (see "Branches and pull requests" in `AGENTS.md`). Never commit on `main`.
1. **Understand** — read the relevant code and the matching skill before changing anything:
   `backend-rust`, `frontend-react`, `e2e-playwright`, `unifi-design-system`, `ux-review`,
   `security-checklist`, `traffic-classification` (all in `.claude/skills/`). Always apply
   `lean-coding`; for anything a user sees, also `ux-design` and `ux-writing-a11y`.
2. **Implement** — you (the main agent) write the code and the tests. Run the quick checks yourself
   while iterating (`backend-rs/build.sh check`, `frontend/check.sh`).
3. **Review gate (mandatory for every code change)** — run the `review-change` skill (`/review-change`).
   It starts the four reviewer subagents in parallel:
   - `senior-ux-designer` — usability, design system, mobile, accessibility, copy
   - `senior-developer` — correctness, design, contracts, performance (clippy, lint, tsc)
   - `senior-security-engineer` — vulnerabilities, auth, secrets, SSRF/injection (OSV, gitleaks)
   - `senior-qa-engineer` — runs the backend and e2e suites; coverage and edge cases

   Fix every BLOCKER/MAJOR finding, then run all four again until they all approve the same tree,
   and record the approval (`.claude/hooks/review-gate.sh approve <report>`). The reviewers are
   read-only; they never edit, and only QA starts the e2e stack.
4. **Commit** — only when the user asks. "commit push" means: commit on the branch, push it, and open
   a pull request against `main` with `gh pr create` (or update the existing PR). Don't merge it.

## Enforcement (`.claude/settings.json`, `.claude/hooks/review-gate.sh`)

- **PreToolUse(Bash)** denies `git commit` unless the staged change (or the whole pending change it
  belongs to) was approved. An approval covers one exact git tree: any edit afterwards needs a new
  review. Check with `.claude/hooks/review-gate.sh status`.
- **Stop** asks once to run the review when files were edited this session and the pending change is
  unreviewed. If the user explicitly postpones the review, say that the change is unreviewed and
  can't be committed yet.
- Approvals and reports are stored in `.git/claude-review/` (local, never committed).
- Never bypass the gate (no committing through other tools, no hand-written approvals without the
  four reviews). Only the user can decide to commit outside it, from their own terminal.
