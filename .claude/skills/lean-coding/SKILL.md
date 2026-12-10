---
name: lean-coding
description: "Write better code with fewer tokens in this repository — targeted search and reads, reuse before writing, small diffs, quiet command output, root-cause debugging. Use at the start of any feature, bug fix or refactor."
---

# Lean coding

## Find, don't browse
- Search first (`grep -rn <symbol> <dir>`), then read only the matching range. These files are
  1,000+ lines, never read them whole: `polling/service.rs`, `polling/routeros.rs`,
  `services/insights.rs`, `api/traffic.rs`, `ids/rules.rs`, `ids/tests.rs`. In the frontend, open the
  one file you need: `src/api/types/<area>.ts`, `pages/<page>/…` parts of the larger pages.
- Endpoints: grep the path in `backend-rs/src/api/`, not all of `data/openapi.json`.
- Skip `node_modules`, `target`, `dist`, lockfiles, `playwright-report`, `test-results`.
- Don't re-read a file you just edited, and don't start a subagent to find one symbol.

## Reuse before writing
| Need | Already there |
| --- | --- |
| Time window / paging params | `api/query.rs`: `Window`, `Paging`, `Page` |
| Responses and errors | `error.rs`: `ApiResult`, `ok`, `created`, `no_content`, `ApiError` |
| Audit entry | `api/mod.rs`: `audit` |
| Formatting in the UI | `utils.ts`: `format*`, `compareSortValues` |
| UI primitives and hooks | see the `ux-design` skill |

Not listed? Grep for it, then copy the nearest sibling's structure.

## Write less
- Fix the cause where all callers pass through, not each symptom. Grep the callers first.
- Smallest diff that solves the task: no drive-by refactors, speculative options or one-use wrappers.
- Delete what the change makes unused. Comments say why, never what.
- A bug fix starts with a test or command that shows the bug.

## Quiet checks, narrowest first
Keep the exit code and print only what matters:

```bash
log=$(mktemp); backend-rs/build.sh test api_dns >"$log" 2>&1; echo "exit $?"
grep -E "^(error|warning)|panicked|FAILED|^test result" "$log" | head -40
```

1. `backend-rs/build.sh check` or `frontend/check.sh types` while iterating.
2. The one affected test: `build.sh test <filter>`, `e2e/run.sh tests/<spec>.ts`.
3. Full `clippy`, `check.sh`, tests and e2e once, at the end.

After two failed attempts at the same error, stop guessing: read the library source or signature,
or add a log line, and confirm the cause before editing again.
