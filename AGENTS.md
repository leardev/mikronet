# AGENTS.md

Guidance for AI coding agents (Claude Code, Copilot, Codex, Cursor …) working in this repository.
Product scope, architecture and domain rules are in
[.github/copilot-instructions.md](.github/copilot-instructions.md); read it too.

## What this is

A UniFi-Network-style dashboard for MikroTik equipment: Rust backend (`backend-rs/`, axum + sqlx),
TimescaleDB, React 19 + TypeScript frontend (`frontend/`, Vite), Playwright e2e suite (`e2e/`),
Helm chart (`charts/mikronet/`), GitHub Actions CI (`.github/workflows/`). `main` is the default
branch; changes reach it through pull requests (see [Branches and pull requests](#branches-and-pull-requests)).

## Commands — everything runs in Docker

Builds and tests never use a local Rust or Node toolchain. Never run `cargo`, `npm` or
`npx playwright` on the host; use these scripts:

| Task                                   | Command                                    |
| -------------------------------------- | ------------------------------------------ |
| Backend type-check / lint              | `backend-rs/build.sh check` / `backend-rs/build.sh clippy` |
| Backend tests (unit + API, own DB)     | `backend-rs/build.sh test [filter]`        |
| Backend tests against a real RouterOS (virtual, isolated) | `backend-rs/build.sh chr [filter]` — after changes to what is read from routers |
| Backend test coverage (aim: 80%)      | `backend-rs/build.sh coverage` — see [Coverage](backend-rs/README.md#coverage) |
| Frontend lint + type-check             | `frontend/check.sh` (`lint`, `types`, `build`, `audit`) |
| End-to-end tests                       | `e2e/run.sh [playwright args]` — one run per checkout at a time |
| Backend performance numbers + flame graph (optional; not part of the review or commit gate) | `backend-rs/perf/run.sh <label>`, then `… compare <a> <b>` — one run per checkout at a time |
| Demo recording (after API response changes) | `e2e/demo/record.sh` (see `docs/demo.md`)  |
| Helm chart lint / install test (k3s)   | `charts/helm.sh lint` / `charts/helm.sh install` |
| Dependency + secret scans              | `scripts/security-scan.sh` (`deps`, `secrets`, `history`) |

Each checkout (clone or `git worktree`) gets Docker volumes, a Compose project and image tags of its own
(named after `scripts/checkout-id.sh`), so several checkouts can build and run the e2e suite at the same time.

## Hard rules

- **Never contact real devices.** The sample DB and `.env` point at the user's real router; demo devices
  use 192.168.1.x. Rewrite `Devices.Host/Port` to 127.x / port 1 on any DB copy before a backend runs
  against it; keep the e2e backend on its `internal` network. Never commit data from the sample DB.
- Don't read or print `.env` or other secrets; never commit them.
- Schema changes only as new migrations (`backend-rs/migrations/` + `src/migrations_list.rs`).
- Endpoint changes update `backend-rs/data/openapi.json` and get a test in `backend-rs/tests/api`.
- Traffic classification rules go in `backend-rs/data/app-signatures.json`, never in code.
- Frontend follows the UniFi design system ([.github/skills/unifi-design-system/SKILL.md](.github/skills/unifi-design-system/SKILL.md)).
- IPv4 and IPv6 in every network feature.

## Skills for writing code

In `.claude/skills/`: `lean-coding` (every task), `ux-design` and `ux-writing-a11y` (anything a user sees).

## Every change is reviewed by four senior reviewers

No code change is committed until a senior **UX designer**, **developer**, **IT security engineer** and
**QA engineer** have each reviewed it and approved it, and their findings are fixed. Each runs its
own checks (developer: clippy + frontend lint/tsc; security: `scripts/security-scan.sh`; QA:
`backend-rs/build.sh test` and `e2e/run.sh`).

- **Claude Code** enforces this: the reviewers are subagents in `.claude/agents/`, the `/review-change`
  skill runs them, and a hook blocks `git commit` until all four have approved the exact tree being
  committed.
- **Other agents**: apply the four checklists yourself before proposing a commit. They are in
  `.claude/agents/senior-*.md` and the skills in `.claude/skills/` (`security-checklist`,
  `ux-review`, `backend-rust`, `frontend-react`, `e2e-playwright`). Report each verdict.

## Where things are

- `backend-rs/src/api/` handlers + routes per area · `src/services/` logic · `src/polling/` device
  pollers · `src/ids/` intrusion detection · `src/auth.rs` JWT/OIDC + `AnyUser`/`Viewer`/`Admin`
  extractors · `data/` embedded JSON (signatures, IDS rules, OpenAPI) · `tests/api/` API tests.
- `frontend/src/pages/` routes · `components/` · `hooks/` · `api/` client (`client.ts`, `http.ts`, DTO types per area in `types/`) · `utils.ts` formatters ·
  `index.css` design tokens.
- `charts/mikronet/` Helm chart; its README documents every value. A new backend setting or volume
  belongs in the chart too.
- `e2e/tests/` specs (`mobile-*.spec.ts` for the mobile project, `destructive.spec.ts` last) ·
  `fixtures.ts` roles and auth.

## Branches and pull requests

Every feature or fix is made on its own branch, never committed directly on `main`:

- Branch from an up-to-date `main` before the first edit: `git switch main && git pull && git switch -c <prefix>/<short-kebab-name>`.
- Prefix: `feature/` for new functionality, `bugfix/` for fixes (e.g. `feature/latency-p95`,
  `bugfix/threat-intel-timeout`). Other work (docs, CI, dependencies) uses `chore/`.
- One topic per branch. If the working tree already has unrelated changes, ask before moving them.
- When the user asks to commit/push, push the branch and open a pull request against `main` with the
  GitHub CLI:

  ```sh
  git push -u origin feature/latency-p95
  gh pr create --base main --title "feat: latency p95 and median" --body "<what changed, why, how it was tested>"
  ```

  The PR title uses the same conventional prefix as the commits. The body says what changed and
  why, how it was tested, and that the four reviewers approved it.
- Later fixes for the same PR are new commits on the same branch (no force-push).
- Never merge the PR yourself; the user merges it.

## Commits

Small, focused commits with conventional prefixes (`feat:`, `fix:`, `chore:` …), as in `git log`.
Commit and push only when asked, and only on the feature/bugfix branch.
