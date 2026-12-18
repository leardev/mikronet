---
name: frontend-react
description: "How to build, check and change the React + TypeScript frontend (frontend/) of this repository — Docker-only lint/type-check/build commands, project structure, data fetching and live updates, and conventions. Use when writing, reviewing or testing frontend code."
---

# React frontend (`frontend/`)

## Commands (Docker only; no local Node needed)

| Command                     | What it does                                                         |
| --------------------------- | -------------------------------------------------------------------- |
| `frontend/check.sh`         | ESLint + `tsc -b` (default)                                          |
| `frontend/check.sh lint`    | ESLint only (extra args go to eslint)                                |
| `frontend/check.sh types`   | TypeScript only                                                      |
| `frontend/check.sh build`   | production build (`tsc -b && vite build` into `dist/`)               |
| `frontend/check.sh audit`   | `npm audit --omit=dev`                                               |

`node_modules` for these lives in a Docker volume per checkout, `mnfe-node-modules-<checkout id>`; it
reinstalls when `package-lock.json` changes. For a live dev server: `docker compose -f docker-compose.yml -f
docker-compose.dev.yml up` (http://localhost:5173) — **this backend polls the devices configured in
the real database**, so only start it when the user asks. UI behaviour is tested by the Playwright
suite (`e2e-playwright` skill).

## Structure

- `src/pages/<Name>Page.tsx` + `.module.css` — one per route; `src/components/` shared components
  with CSS modules; `src/hooks/` (`useLiveWindow`, `useLivePaused`, `useLiveEvents`, `useUrlState`, `useAuth`,
  `useIsMobile`, `useTheme`, `useToast`, `usePrefersReducedMotion` …); `src/api/` — the typed API
  client (`client.ts` endpoints, `http.ts` request helpers, `types/<area>.ts` DTOs; import from `../api`); `src/utils.ts` — formatting helpers (bytes, rates, durations, dates); `src/index.css` —
  design tokens (CSS variables) for both themes.
- Data fetching with TanStack Query; live updates over Server-Sent Events (`useLiveEvents`, `liveEvents.ts`; `useLiveWindow`) and pausable
  (`useLivePaused`). Filters, tabs and selections live in the URL (`useUrlState`) so views are
  shareable and survive reloads.
- Charts: recharts; topology: @xyflow/react + elkjs; map: react-globe.gl; icons: `@mdi/js`.

## Conventions

- TypeScript strict; no `any` without a comment saying why; types for API responses in `src/api/types/`
  match the backend DTOs (camelCase JSON).
- Styling follows the `unifi-design-system` skill: CSS variables only, no hard-coded colours, both
  themes, mobile layout at the documented breakpoints.
- Reuse existing components and hooks before adding new ones; search `src/components` and `src/hooks`.
- Viewer role: hide or disable admin-only actions (`useAuth`), but never rely on that for security —
  the backend enforces roles.
- No `dangerouslySetInnerHTML`; render untrusted strings (hostnames, DNS names, device-reported
  values) as text.
- Respect `prefers-reduced-motion`; avoid re-rendering large tables on every live tick.
