---
name: e2e-playwright
description: "How to run and write the Playwright end-to-end tests (e2e/) of this repository in Docker — run.sh usage, projects (api, desktop, mobile, destructive), fixtures for roles and auth, and conventions for stable tests. Use when testing a change, writing or reviewing e2e specs, or investigating an e2e failure."
---

# End-to-end tests (`e2e/`)

## Running (Docker only)

`e2e/run.sh` builds and starts TimescaleDB, the backend (demo data + test-token issuer, on an internal
network with no outbound access), the production frontend and the Playwright runner, then copies the
HTML report and traces to `e2e/playwright-report/` and `e2e/test-results/` (git-ignored). Extra
arguments go to `playwright test`:

```bash
e2e/run.sh                                         # full suite
e2e/run.sh tests/devices.spec.ts                   # one file
e2e/run.sh --grep "theme"                          # by title
e2e/run.sh --project=mobile                        # one project
e2e/run.sh --project=destructive --no-deps         # destructive alone, as CI does
E2E_WORKERS=6 e2e/run.sh                           # more parallel browsers
```

Each checkout (clone or `git worktree`) runs in a Compose project of its own, `mikronet-e2e-<checkout id>`
(`scripts/checkout-id.sh`), with its own image tags, so runs from different checkouts can go at the same
time; within one checkout, **one run at a time**. On failure `run.sh` prints the backend log tail; traces are
in `e2e/test-results/`. Images of removed checkouts: `docker image ls 'mikrotik-network-*'`.

## Projects (`e2e/playwright.config.ts`)

| Project       | Files                       | Viewport                     |
| ------------- | --------------------------- | ---------------------------- |
| `api`         | `auth-roles.spec.ts`        | —                            |
| `desktop`     | everything else             | 1920×1080                    |
| `mobile`      | `mobile-*.spec.ts`          | Pixel 10 Pro 412×915, touch  |
| `destructive` | `destructive.spec.ts`       | runs after all others        |

## Writing tests

- Import `test`/`expect` from `./fixtures` (not `@playwright/test`): it signs in as admin and provides
  `token(role)`, `authHeaders(role)` and `loginAsViewer()`.
- Tests run fully parallel, also within a file. Don't depend on other tests' side effects; if a file's
  tests really build on each other, use `test.describe.configure({ mode: 'serial' })`. Anything that
  changes global settings or purges data belongs in `destructive.spec.ts`.
- Use role/label/text locators and web-first assertions (`await expect(locator).toBeVisible()`); no
  fixed `waitForTimeout`. Demo data is seeded, so assert on its known shape, not on exact live values.
- A UI change gets a desktop spec, plus a `mobile-*.spec.ts` when the screen exists on mobile (check
  overflow, tabs/swipe, touch targets). Admin-only actions get a viewer-role check.
- API behaviour (status codes, auth, validation, pagination) is better covered by the Rust API tests in
  `backend-rs/tests/api`; e2e covers what the user sees.
