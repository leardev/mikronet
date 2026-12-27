---
applyTo: "backend-rs/data/app-signatures.json,backend-rs/src/services/classifier.rs,backend-rs/benches/classifier.rs"
description: "How traffic is classified into applications and how to fix or extend the signatures"
---

# Traffic classification

All signatures live in `backend-rs/data/app-signatures.json` (embedded in the binary) and are compiled
at startup into one flat, scored rule list by the classifier in `backend-rs/src/services/classifier.rs`.
Never add classification logic to the code — add a rule to the JSON file instead.

## How a connection is classified

`Classifier::classify(protocol, port, as_name, as_domain, hostname, host_from_ptr, source_port)`
is a **pure function**. It is re-run whenever new evidence (a resolved hostname) arrives, so there is
no "refinement" chain and no ordering between stages.

A rule matches only when **all** of its conditions match. Its score is the **sum** of the matched
signals, so a rule that combines signals always beats a single-signal rule:

| Signal            | Weight                       |
| ----------------- | ---------------------------- |
| `ports`/`ranges`  | 600 (50 when `generic: true`)|
| `domains`         | 500 + length of the matched fragment (max +40) |
| `hostContains`    | 400 + length of the matched keyword (max +40) |
| `asDomains`       | 300                          |
| `asNameContains`  | 200                          |
| `protocols` only  | 20                           |

Penalties: −75 when the hostname came from a PTR record instead of forward DNS, −60 when the match
was on the origin embedded in a CDN wrapper hostname, −120 when only the brand label matched.

Highest score wins; ties go to the rule declared first (the `rules` array is loaded before the
shorthand sections). `"weight": <int>` on a rule overrides its total score — use it only as a last
resort when scoring produces the wrong winner.

Unmatched ports fall back to `<PROTO>/<port>` so missing signatures stay visible in the UI.

## CNAME aliases: two names per connection

The poller reads the router's whole DNS cache (`/ip/dns/cache/all`, CNAMEs included) and follows
CNAME records back to the name the client looked up (`polling/dns_names.rs`). A connection then
has two names: `domain`, the queried name (`teams.microsoft.com`), and `cnameTarget`, the address
record's own name, often a CDN (`s-0005.dual-s-msedge.net`). `Classifier::classify_named` uses the
queried name when a hostname rule (`domains`/`hostContains`) is its best match, because it names
the service; otherwise it classifies the target exactly as without CNAMEs, so a site whose own domain is a
CNAME of `*.github.io` stays GitHub. A
target that several queried names share in one cache dump gets no alias, and aliases expire after
an hour. The IDS matches domain rules and threat intel against both names.

`TrafficEntries.DestinationDomain` stores only the queried name. A stored row whose application came
from the CNAME target can therefore classify differently when you replay it with `hostname` alone:
look up the target (`dig <domain>`) and pass it as `cnameTarget`.

## Inbound connections

A connection from outside to a client (port forward, public address) or to the router itself uses one of
our own services. The poller classifies it by protocol and port alone: the peer's network and host name
belong to the visitor, so they must not turn a website visit into "Deutsche Telekom". To replay one with
`/traffic/classify`, pass only `protocol` and `port`.

## Before changing anything: ask the API why

```bash
curl "http://localhost:5000/api/v1/traffic/classify?protocol=TCP&port=5223&ip=17.188.178.238"
# a connection reached through a CNAME: pass both names, `matchedName` says which one decided
curl "http://localhost:5000/api/v1/traffic/classify?protocol=TCP&port=443&hostname=teams.microsoft.com&cnameTarget=s-0005.dual-s-msedge.net"
```

The response contains the winning app, the rule source, and **every** rule that matched with its
score and the evidence behind it. Use it to decide which condition is missing or too strong, and
quote the result in the PR/commit description.

Useful companions:

- `GET /api/v1/traffic/applications?hours=24` — what the classifier currently produces
- `GET /api/v1/traffic/applications/destinations/{appName}?hours=24` — which destinations feed a label

## Where to put a new signature

Use the **most specific** section that expresses the evidence:

1. `domainPatterns` — the service owns hostnames: `"Netflix": ["netflix.com", "nflxvideo.net"]`.
   Suffix match by default (`t.co` matches `foo.t.co`, not `reddit.co`); prefix with `*` for a raw
   substring match (`"*speedtest."`). Lowercase, no scheme, no path, no leading/trailing dot.
2. `asDomains` — the whole ASN belongs to one service: `"netflix.com": "Netflix"`.
3. `asNameKeywords` — same, but matched as an uppercase substring of the AS name.
4. `portRules` — a port identifies a service. Mark ports that everything uses (`80`, `443`, `8080`)
   with `"generic": true`. Never claim a shared port (3000, 8080, 9443) for one product. A rule can
   use `"srcPorts"` instead of `"ports"` when the *client's* local/ephemeral port identifies the
   service rather than the destination port (e.g. a game that always sends UDP from a fixed source
   port) — put this in `rules`, since `portRules`'s duplicate-port guard only checks `ports`.
5. `rules` — anything that needs **several** signals at once, e.g. a brand hosted on a CDN or a port
   that only means something on a specific ASN:

```jsonc
{ "app": "Apple Push Notifications", "protocols": ["TCP"], "ports": [5223], "asDomains": ["apple.com"] }
{ "app": "Instagram", "hostContains": ["instagram"], "domains": ["fbcdn.net"] }
```

Every app name that is not a bare protocol also needs an `iconDomains` entry, otherwise the UI has
no favicon for it. `AppSignaturesFileTests` fails the build if that (or any other structural rule) is
violated.

## Rules of thumb

- Prefer hostname evidence over ASN evidence; prefer forward DNS over PTR names — hoster PTR records
  (`*.deploy.static.akamaitechnologies.com`) name the CDN, not the service.
- Dynamic-DNS names (`*.myfritz.net`, `*.sn.mynetname.net`, `*.duckdns.org` …) name someone's own
  router, not the vendor's service: never map them to the vendor's app.
- Do not add a keyword so short it hits unrelated hostnames (`"play"`, `"meet"`) unless it is scoped
  by `asDomains` or `domains` in the same rule.
- Protocol/infrastructure ports (SSH, DNS, NTP, RDP) must keep winning over brand ASNs — that is why
  their weight is above `asDomains`. Don't mark them `generic`.
- Add a test to the `tests` module in `classifier.rs` for every misclassification you fix, using the
  real protocol/port/ASN/hostname from the connection (`backend-rs/build.sh test`).

## Performance

The classifier runs for every connection of every poll cycle. Rules are bucketed by their most
selective condition (domain suffix → AS domain → port → AS-name → rest) and results are cached, so
adding signatures does **not** slow classification down linearly. Keep it that way:

- No regex and no per-connection allocations on the hot path (a cache hit allocates nothing).
- The criterion benchmarks in `backend-rs/benches/classifier.rs` measure uncached and cached
  classification; run `backend-rs/build.sh bench` before and after touching the classifier
  (budget: < 25 µs per uncached connection, < 2 µs cached).
