# Traffic classification

Every connection is labelled with an application ("Netflix", "Apple Push Notifications", "SSH", …).
The signatures live in a single file, [`backend-rs/data/app-signatures.json`](../backend-rs/data/app-signatures.json),
which is embedded in the backend binary and compiled at startup into one scored rule list. Adding or
fixing a service needs no code changes, only that file and a rebuild.

Classification uses up to three kinds of evidence per connection:

- the **port and protocol**, from the router's connection tracking;
- the **host name**, from the router's DNS cache ([DNS enrichment](settings.md#dns-enrichment)) or,
  failing that, a reverse (PTR) lookup;
- the **network operator (ASN)** that owns the address, from the [GeoIP database](geoip.md).

Connections from outside to one of your own services (on the router, through a port forward or on a public
address) are labelled by port and protocol only. There, the host name and network belong to the visitor, not
the service.

The Connections page marks these connections "Incoming" and can filter by direction. The Traffic and Map pages and
a client's details list the hosts that opened them as visitors, apart from the destinations your own clients
connected to. Traffic stored before the direction was recorded counts as destinations.

Your clients are the hosts in the networks of the router's LAN interfaces, hosts at the other end of a point-to-point
address there (`203.0.113.1/32` with `network=203.0.113.10`, as hosting providers assign them), and the networks that
an active static route leads to through a LAN interface. Networks learned over OSPF or BGP aren't read. If hosts
behind another router are missing, set the **LAN / WAN Interface List** of the device.

A client that uses one of your services by the router's public address (hairpin NAT) is listed with the server behind it
as the other end, so this traffic counts as local, not as traffic to your provider.

When the router restarts, or forgets an idle connection, and the server is the next to send something, the router
lists the connection as opened by the server. MikroNet still counts it as incoming if it comes from a TCP port that
has a port forward of its own (not as part of a range), that is marked as public, or that answered a visitor within the
last day. Ports that UPnP opened need a visitor, too. After a restart, MikroNet knows the visitors from the stored
traffic, so only if it stores any (the Traffic, Map or Reports module is on). A port from 32768 up needs two different
ones for that.

Peer-to-peer programs also open connections from the port they are reached at. Once MikroNet sees one do that from such
a port, what comes from it counts as outgoing for a day, or until MikroNet restarts.

Over UDP nothing tells the two apart, so there only ports [marked as public](intrusion-detection.md#published-services)
count. Without a mark, a game or voice server that goes on sending to a visitor the router forgot shows up as outgoing.

The Connections page lists up to 2,000 open flows per router. When there are more, flows that transfer something come
first, then the largest, and a service gets at most 500 places for its visitors while others need them. The page says
how many flows it leaves out. Traffic, incidents and the Map always use all of them.

Each poll stores the 50 busiest visitors one by one, separately for each port they use, and adds up the rest per client, protocol and country as
"Other connections". Those of a service marked as public are added up on their own, with its port. The same happens to clients' own connections beyond 500 addresses without a name. The 20
largest of these sums keep their country; the others are added up as "country unknown". The Map's country totals
include all of them, but a country's details leave out what was added up without it.

## How a label is chosen

A rule matches only when **all** of its conditions match, and its score is the **sum** of the matched
signals, so a rule combining several signals always beats a single-signal rule:

| Signal | Weight |
|---|---|
| `ports` / `ranges` | 600 (50 if `"generic": true`) |
| `domains` (hostname suffix) | 500 + length of the matched fragment |
| `hostContains` (substring) | 400 + length of the matched keyword |
| `asDomains` (exact ASN domain) | 300 |
| `asNameContains` (ASN name substring) | 200 |

Penalties: −75 if the host name came from a PTR record instead of forward DNS, −60/−120 for matches
inside a CDN wrapper host name. A rule's `"weight"` field replaces its total score. The highest score wins; ties go to the rule declared first. Ports
without a rule fall back to `TCP/12345`, so anything unclassified stays visible instead of
disappearing into an "Other" bucket.

## 1. Ask the API why something was classified the way it was

```bash
curl "http://localhost:8080/api/v1/traffic/classify?protocol=TCP&port=5223&ip=17.188.178.238"
```

(With sign-in on, add `-H "Authorization: Bearer <token>"`.)

```jsonc
{
  "app": "Apple Push Notifications",
  "source": "rules",
  "hostname": "courier.push.apple.com",
  "asName": "APPLE-ENGINEERING", "asDomain": "apple.com",
  "candidates": [
    { "app": "Apple Push Notifications", "score": 900, "source": "rules",
      "evidence": ["port TCP/5223", "asDomain apple.com"] },
    { "app": "Apple",            "score": 300, "source": "asDomains",  "evidence": ["asDomain apple.com"] },
    { "app": "XMPP / Game Chat", "score": 50,  "source": "portRules",  "evidence": ["port TCP/5223"] }
  ]
}
```

`candidates` lists **every** rule that matched, with the evidence behind it. That tells you which
condition is missing or which one scores too high.

Two more endpoints help:

- `GET /api/v1/traffic/applications?hours=24`: every application seen;
- `GET /api/v1/traffic/applications/destinations/{appName}?hours=24`: the destinations behind one.

When the stored host name is a CNAME alias, pass the address record's name as `cnameTarget` to
`/traffic/classify` to reproduce the stored result.

## 2. Add or fix a signature

Pick the most specific section that expresses the evidence:

| Situation | Section | Example |
|---|---|---|
| The service owns host names | `domainPatterns` | `"Netflix": ["netflix.com", "nflxvideo.net"]` |
| A whole ASN belongs to it | `asDomains` | `"netflix.com": "Netflix"` |
| Only the ASN *name* identifies it | `asNameKeywords` | `"NETFLIX": "Netflix"` |
| A port identifies it | `portRules` | `{ "app": "Plex Media Server", "protocols": ["TCP"], "ports": [32400] }` |
| It needs **several** signals | `rules` | `{ "app": "Instagram", "hostContains": ["instagram"], "domains": ["fbcdn.net"] }` |

Notes:

- `domains` are suffix matches (`t.co` matches `foo.t.co`, not `reddit.co`); prefix with `*` for a
  raw substring match. Lowercase, no scheme, no path.
- Mark ports that everything uses (`80`, `443`, `8080`) with `"generic": true` so ASN and host name
  evidence can override them, and never claim a shared port for a single product.
- Add an `iconDomains` entry for every new application name so the UI can show its favicon.
- Add every new application name to `appCategories` under its content category (the keys of the
  frontend's `domainCategories.ts`); the DNS page shows it for the application's domains.
- Rebuild the backend (`docker compose up -d --build backend`): the file is embedded at compile time.

## 3. Add a regression test

Add the real connection as a test in the `tests` module of
[`backend-rs/src/services/classifier.rs`](../backend-rs/src/services/classifier.rs) (larger
behaviour tables live in [`classifier_tests.rs`](../backend-rs/src/services/classifier_tests.rs)):

```rust
#[test]
fn spotify_cdn() {
    let r = c().classify("TCP", Some(443), Some("AKAMAI-AS"), Some("akamai.com"),
        Some("audio-ak-spotify-com.akamaized.net"), false, None);
    assert_eq!(r, "Spotify");
}
```

```bash
backend-rs/build.sh test
```
