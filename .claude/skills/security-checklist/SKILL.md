---
name: security-checklist
description: "Security review checklist for this repository — trust boundaries, sensitive data, auth model (OIDC/JWT, admin/viewer roles, test-token issuer), outbound requests and SSRF, injection points, secret handling, dependency and container scanning with scripts/security-scan.sh. Use when reviewing or writing code that touches auth, credentials, outbound connections, parsing of untrusted data, dependencies, Docker or CI."
---

# Security checklist

## What is at stake

The backend holds **admin credentials for the user's MikroTik routers and switches** (RouterOS API
8728/8729, SwOS HTTP), a UniFi API key, a Cloudflare token and alert-channel secrets, and it stores
every LAN client's traffic, DNS queries and identity. Treat a credential leak or an auth bypass as
critical.

## Trust boundaries (untrusted input enters here)

| Source                                  | Code                                                   | Risks                                                  |
| --------------------------------------- | ------------------------------------------------------ | ------------------------------------------------------ |
| HTTP API (browser, any LAN host)        | `src/api/*.rs`, `src/auth.rs`, `src/server.rs`         | authz, injection, mass assignment, DoS                 |
| Device API responses (RouterOS/SwOS/TP-Link) | `src/polling/`                                    | parsing, injection into UI/DB, oversized data          |
| DNS syslog UDP listener (spoofable)     | `src/services/dns_syslog.rs`                           | forged lines, flooding, log/UI injection               |
| UniFi / Cloudflare / threat-intel / firmware / GeoIP / MAC-vendor / favicon fetches | `src/services/*`, `src/ids/threat_intel.rs`, `src/api/icons.rs` | SSRF, TLS bypass, malicious responses |
| Settings entered by admins (URLs, hosts) | `src/api/settings.rs`, `unifi.rs`, `cloudflare.rs`, `alerts.rs` | SSRF to internal services, credential exfiltration |
| Browser rendering of device/DNS/hostname strings | `frontend/src/**`                             | XSS, spoofed UI text                                   |

## Checks

**Authentication and authorization**
- `AnyUser` (`src/auth.rs`) allows anonymous callers: only for deliberately public routes. Reads need
  `Viewer`; anything that writes, purges, triggers outbound traffic, reveals configuration or reaches a
  device is `Admin`.
- Keep: bootstrap mode (OIDC off) rejects cross-site requests and fails closed when settings can't be
  read; no route takes a token from the URL (live updates, `/api/v1/events`, use the Authorization header
  and end when the token expires); client addresses are
  taken from proxies only as configured by `TRUSTED_PROXIES`.
- The `TEST_JWT_KEY` HS256 test issuer and `/api/v1/auth/test-token` must stay unusable unless that key
  is explicitly configured (e2e only); never enabled by default or in `docker-compose.yml`.
- JWT validation: issuer, audience, expiry and algorithm checked; JWKS fetched from the configured
  authority only.
- Objects addressed by id are checked for existence; no information leaks in error messages.

**Secrets**
- Credentials/API keys/tokens encrypted at rest with `services::dataprotection`; the API returns them
  masked or as a "set/unset" flag, never in clear, also not in exports, reports, audit entries or
  OpenAPI examples.
- No secrets, tokens, passwords or full request bodies with credentials in logs (`tracing` fields
  included) or panics. No secrets committed: `.env` is git-ignored, `.env.example` holds placeholders.

**Injection**
- SQL: bound parameters; `sqlx::AssertSqlSafe(format!(…))` only with fragments from constants.
- RouterOS API: values go in as attribute words (`=name=value`), never concatenated into command paths;
  reject newlines/NUL in user-supplied values sent to devices.
- Shell: no `std::process::Command` with user input; Docker/CI scripts quote variables.
- Frontend: no `dangerouslySetInnerHTML`, no `href`/`src` built from untrusted values without
  allowing only `http(s):`; CSV/XLSX exports escape leading `= + - @` (formula injection).
- Logs: untrusted strings logged as fields, not interpolated into messages that could forge lines.

**Outbound requests (SSRF / TLS)**
- URLs from settings or input are parsed and their scheme restricted to `http`/`https`; favicon/icon
  fetching must not reach private, loopback or link-local addresses chosen by an attacker (check
  after DNS resolution), with timeouts and response size limits.
- TLS verification on by default; certificate checks only skipped where the user explicitly opted in
  (self-signed UniFi controllers/routers), and that choice is visible in the UI.

**Availability**
- Lists paginated and capped (`Paging`), time windows clamped (`Window`); no unbounded queries on
  `TrafficEntries`/`DnsQueries`; request body size limits; regexes from rules/settings can't backtrack
  catastrophically; caches and channels bounded; the syslog listener drops rather than buffers.

**Web**
- CORS limited to configured origins (`server.rs`), no `*` with credentials.
- `frontend/security-headers.conf` sets CSP, `X-Content-Type-Options`, `X-Frame-Options`,
  `Referrer-Policy` and `Permissions-Policy`. Every nginx location that serves the app must include it
  (`add_header` is not inherited). Treat a removed include or a weakened policy as a finding.

**Supply chain, containers, CI**
- New dependencies: maintained, widely used, no install scripts doing network calls; lockfiles updated.
- Docker images pinned to a version tag (Renovate updates them); containers don't gain privileges,
  host networking or the Docker socket; the e2e backend stays on the `internal` network.
- CI changes don't print or widen access to `CI_JOB_TOKEN`, `RENOVATE_TOKEN` (GitLab), the Renovate GitHub App private key or its token, or registry credentials.

## Scans

```bash
scripts/security-scan.sh           # OSV (Cargo.lock + both package-lock.json) and gitleaks on pending changes
scripts/security-scan.sh deps      # dependencies only
scripts/security-scan.sh secrets   # pending changes + commits not on origin/main
scripts/security-scan.sh history   # whole history (slow)
frontend/check.sh audit            # npm audit of production dependencies
```

An advisory is "new" only if the change added or upgraded the affected package (check the lockfile
diff with `git diff HEAD -- '*.lock' '*package-lock.json'`); otherwise report it as pre-existing.
