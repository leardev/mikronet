using System.Text.RegularExpressions;
using MikrotikNetwork.Api.Dtos;
using MikrotikNetwork.Api.Models;
using static MikrotikNetwork.Api.Services.Ids.IdsRuleCatalog;
using static MikrotikNetwork.Api.Services.Ids.IdsText;

namespace MikrotikNetwork.Api.Services.Ids;

/// <summary>Thresholds are deliberately conservative: a detection that fires every day gets ignored.</summary>
public sealed record ConnectionThresholds
{
    /// <summary>Distinct destination ports on one peer before it looks like a port scan.</summary>
    public int PortScanPorts { get; init; } = 15;
    /// <summary>Distinct peers on one port with no reply before it looks like a host sweep.</summary>
    public int SweepPeers { get; init; } = 25;
    /// <summary>Unanswered TCP handshakes per client before it is worth mentioning.</summary>
    public int UnansweredAttempts { get; init; } = 10;
    /// <summary>Conntrack entries held by a single client.</summary>
    public int ConnectionFlood { get; init; } = 1500;
    /// <summary>Upload that dwarfs the download to a host we could not name.</summary>
    public long BulkUploadBytes { get; init; } = 100L * 1024 * 1024;
    /// <summary>An unclassified flow this busy is worth a signature.</summary>
    public long UnclassifiedRate { get; init; } = 125_000;
    public long UnclassifiedBytes { get; init; } = 250L * 1024 * 1024;
    /// <summary>Distinct local hosts reached on admin ports by one client.</summary>
    public int LateralPeers { get; init; } = 10;
    public TimeSpan LongLived { get; init; } = TimeSpan.FromHours(6);
}

public sealed record ConnectionRuleContext(
    DateTime Now,
    Func<ActiveConnectionDto, string> Label,
    IThreatIntelLookup Intel,
    Func<string, DateTime?> FlowFirstSeen,
    ConnectionThresholds Thresholds);

/// <summary>
/// Heuristics over one router's live connection table. Pure: everything it needs arrives through
/// the rows and the context, so it is cheap to test and safe to run on every poll.
/// </summary>
public static partial class ConnectionRules
{
    /// <summary>Services that should rarely leave the LAN; seeing them on a public peer deserves a look.</summary>
    public static readonly IReadOnlyDictionary<int, string> RiskyPorts = new Dictionary<int, string>
    {
        [21] = "FTP",
        [23] = "Telnet",
        [135] = "MS-RPC",
        [139] = "NetBIOS",
        [445] = "SMB",
        [1433] = "MS SQL",
        [3306] = "MySQL",
        [3389] = "RDP",
        [4444] = "Port 4444 (common backdoor)",
        [5432] = "PostgreSQL",
        [5900] = "VNC",
        [6379] = "Redis",
        [6667] = "IRC",
        [9200] = "Elasticsearch",
        [27017] = "MongoDB",
    };

    /// <summary>Remote administration ports — reaching many LAN hosts on these is how intrusions spread.</summary>
    private static readonly HashSet<int> AdminPorts = [22, 23, 135, 139, 445, 3389, 5900, 5985, 5986];

    private static readonly HashSet<string> DohIps =
    [
        "1.1.1.1", "1.0.0.1", "1.1.1.2", "1.0.0.2", "1.1.1.3", "1.0.0.3",
        "8.8.8.8", "8.8.4.4",
        "9.9.9.9", "149.112.112.112", "9.9.9.11", "149.112.112.11",
        "208.67.222.222", "208.67.220.220",
        "94.140.14.14", "94.140.15.15",
        "2606:4700:4700::1111", "2606:4700:4700::1001",
        "2001:4860:4860::8888", "2001:4860:4860::8844",
        "2620:fe::fe", "2620:fe::9",
    ];

    private static readonly string[] DohDomains =
    [
        "dns.google", "cloudflare-dns.com", "one.one.one.one", "dns.quad9.net",
        "doh.opendns.com", "dns.nextdns.io", "dns.adguard-dns.com", "doh.mullvad.net",
    ];

    private static readonly string[] MiningDomains =
    [
        "nicehash.com", "minexmr.com", "supportxmr.com", "moneroocean.stream", "hashvault.pro",
        "nanopool.org", "ethermine.org", "2miners.com", "f2pool.com", "viabtc.com", "antpool.com",
        "slushpool.com", "braiins.com", "herominers.com", "unmineable.com", "c3pool.com",
        "xmrpool.eu", "miningpoolhub.com", "prohashing.com", "emcd.io", "kryptex.network",
        "woolypooly.com", "luckpool.net", "mining-dutch.nl", "zpool.ca", "p2pool.io",
    ];

    [GeneratedRegex(@"^(TCP|UDP|ICMP|GRE|ESP)(/\d+)?$", RegexOptions.IgnoreCase)]
    private static partial Regex UnclassifiedRegex();

    public static bool IsUnclassified(string application) => UnclassifiedRegex().IsMatch(application);

    public static string ClientKeyOf(ActiveConnectionDto c) => c.ClientMac?.ToUpperInvariant() ?? c.ClientIp;

    private static bool IsTcp(ActiveConnectionDto c) => string.Equals(c.Protocol, "TCP", StringComparison.OrdinalIgnoreCase);

    private static bool MatchesDomain(string? domain, string suffix) =>
        domain != null && (domain.Equals(suffix, StringComparison.OrdinalIgnoreCase)
            || domain.EndsWith("." + suffix, StringComparison.OrdinalIgnoreCase));

    public static IdsEvidence Evidence(ActiveConnectionDto c, DateTime now) => new(
        now, c.ClientIp, c.PeerIp, c.Port, c.Protocol, c.Domain, c.Application,
        c.TxBytes, c.RxBytes, c.ConnectionCount, c.TcpState, c.CountryCode,
        c.IsInbound ? "inbound (port forward)" : null);

    private static List<IdsEvidence> EvidenceOf(IEnumerable<ActiveConnectionDto> rows, DateTime now, int max = 25) =>
        [.. rows.OrderByDescending(c => c.TotalBytes).ThenBy(c => c.Port).Take(max).Select(c => Evidence(c, now))];

    public static IReadOnlyList<IdsFinding> Evaluate(IReadOnlyList<ActiveConnectionDto> rows, ConnectionRuleContext ctx)
    {
        var t = ctx.Thresholds;
        var now = ctx.Now;
        var output = new List<IdsFinding>();

        // Router-originated flows are the router's own business (NTP, updates, tunnels) — not a client signal
        var open = rows.Where(c => c.IsOpen && !c.IsRouterOriginated).ToList();
        var clients = new List<(string Key, string Label, List<ActiveConnectionDto> Flows)>();

        foreach (var group in open.GroupBy(ClientKeyOf))
        {
            var clientKey = group.Key;
            var list = group.ToList();
            var first = list[0];
            var label = ctx.Label(first);
            clients.Add((clientKey, label, list));
            IdsFinding Base(string key, string rule, IdsSeverity sev, string title, string detail) =>
                new(key, rule, sev, title, detail)
                {
                    DeviceId = first.DeviceId,
                    ClientKey = clientKey,
                    ClientIp = first.ClientIp,
                    ClientMac = first.ClientMac?.ToUpperInvariant(),
                };

            var outbound = list.Where(c => !c.IsInbound).ToList();

            // Vertical scan: many destination ports on a single peer, mostly unanswered. TCP only —
            // WebRTC, TURN and game traffic legitimately spray UDP ports at one peer.
            foreach (var peerGroup in outbound.Where(c => c.Port != null && IsTcp(c)).GroupBy(c => c.PeerIp))
            {
                var flows = peerGroup.ToList();
                var ports = flows.Select(c => c.Port).Distinct().Count();
                if (ports < t.PortScanPorts) continue;
                var silent = flows.Count(c => c.RxBytes == 0 || c.TcpState == "syn-sent");
                if (silent * 2 < flows.Count) continue;
                var host = flows.FirstOrDefault(c => c.Domain != null)?.Domain ?? peerGroup.Key;
                output.Add(Base($"scan|{clientKey}|{peerGroup.Key}", PortScan, IdsSeverity.Critical,
                    "Possible port scan", $"{label} touched {Plural(ports, "port")} on {host}") with
                {
                    PeerIp = peerGroup.Key,
                    PeerDomain = flows.FirstOrDefault(c => c.Domain != null)?.Domain,
                    Protocol = "TCP",
                    Metric = ports,
                    FlowIds = [.. flows.Select(c => c.Id)],
                    Evidence = EvidenceOf(flows, now),
                });
            }

            // Unanswered handshakes: SYN went out, nothing ever came back
            var unanswered = outbound.Where(c => IsTcp(c) && c.TcpState == "syn-sent" && c.RxBytes == 0).ToList();
            if (unanswered.Count > 0)
            {
                var swept = false;
                foreach (var portGroup in unanswered.Where(c => c.Port != null).GroupBy(c => c.Port!.Value))
                {
                    var flows = portGroup.ToList();
                    var peers = flows.Select(c => c.PeerIp).Distinct().Count();
                    if (peers < t.SweepPeers) continue;
                    swept = true;
                    output.Add(Base($"sweep|{clientKey}|{portGroup.Key}", HostSweep, IdsSeverity.Critical,
                        "Possible host sweep", $"{label} tried port {portGroup.Key} on {Plural(peers, "host")} without a reply") with
                    {
                        Port = portGroup.Key,
                        Protocol = "TCP",
                        Metric = peers,
                        FlowIds = [.. flows.Select(c => c.Id)],
                        Evidence = EvidenceOf(flows, now),
                    });
                }
                var attempts = unanswered.Sum(c => c.ConnectionCount);
                if (!swept && attempts >= t.UnansweredAttempts)
                {
                    var ports = unanswered.Where(c => c.Port != null).Select(c => c.Port!.Value).Distinct().Order().ToList();
                    var portText = ports.Count == 0 ? ""
                        : $" (port{(ports.Count == 1 ? "" : "s")} {string.Join(", ", ports.Take(5))}{(ports.Count > 5 ? ", …" : "")})";
                    output.Add(Base($"unanswered|{clientKey}", Unanswered, IdsSeverity.Warning,
                        "Unanswered connection attempts",
                        $"{label} has {Plural(attempts, "pending handshake")}{portText} — blocked service, dead host or misbehaving app") with
                    {
                        Port = ports.Count == 1 ? ports[0] : null,
                        Protocol = "TCP",
                        Metric = attempts,
                        FlowIds = [.. unanswered.Select(c => c.Id)],
                        Evidence = EvidenceOf(unanswered, now),
                    });
                }
            }

            // Connection flood: one host holding a large share of the router's conntrack table
            var entries = list.Sum(c => c.ConnectionCount);
            if (entries >= t.ConnectionFlood)
            {
                output.Add(Base($"flood|{clientKey}", ConnectionFlood, IdsSeverity.Warning, "High connection count",
                    $"{label} holds {Plural(entries, "tracked connection")} across {Plural(list.Select(c => c.PeerIp).Distinct().Count(), "peer")}") with
                {
                    Metric = entries,
                    Evidence = EvidenceOf(list.OrderByDescending(c => c.ConnectionCount), now),
                });
            }

            // DNS that bypasses the router — the DNS log and any filtering on the router never see it
            var externalDns = outbound.Where(c => (c.Port == 53 || c.Port == 853) && NetworkHelpers.IsPublicIp(c.PeerIp)).ToList();
            if (externalDns.Count > 0)
            {
                var dot = externalDns.Any(c => c.Port == 853);
                var resolvers = externalDns.Select(c => c.Domain ?? c.PeerIp).Distinct().ToList();
                output.Add(Base($"dns|{clientKey}", DnsBypass, IdsSeverity.Info,
                    dot ? "DNS-over-TLS to external resolver" : "Bypasses router DNS",
                    $"{label} resolves via {string.Join(", ", resolvers.Take(3))}{(resolvers.Count > 3 ? $" +{resolvers.Count - 3}" : "")} — these lookups are missing from the DNS log") with
                {
                    Port = dot ? 853 : 53,
                    Metric = externalDns.Sum(c => c.ConnectionCount),
                    FlowIds = [.. externalDns.Select(c => c.Id)],
                    Evidence = EvidenceOf(externalDns, now),
                });
            }

            var doh = outbound.Where(c => c.Port == 443 && (DohIps.Contains(c.PeerIp) || DohDomains.Any(d => MatchesDomain(c.Domain, d)))).ToList();
            if (doh.Count > 0)
            {
                var resolvers = doh.Select(c => c.Domain ?? c.PeerIp).Distinct().ToList();
                output.Add(Base($"doh|{clientKey}", DnsOverHttps, IdsSeverity.Info, "DNS-over-HTTPS",
                    $"{label} talks to DoH resolver {string.Join(", ", resolvers.Take(3))}{(resolvers.Count > 3 ? $" +{resolvers.Count - 3}" : "")} — these lookups are missing from the DNS log") with
                {
                    Port = 443,
                    FlowIds = [.. doh.Select(c => c.Id)],
                    Evidence = EvidenceOf(doh, now),
                });
            }

            // Lateral movement: admin protocols to many LAN hosts. Unanswered sweeps are already
            // covered above; this catches the ones that get answers.
            var lateral = outbound.Where(c => c.Port is int p && AdminPorts.Contains(p) && !NetworkHelpers.IsPublicIp(c.PeerIp)).ToList();
            var lateralPeers = lateral.Select(c => c.PeerIp).Distinct().Count();
            if (lateralPeers >= t.LateralPeers)
            {
                var ports = lateral.Select(c => c.Port!.Value).Distinct().Order().ToList();
                output.Add(Base($"lateral|{clientKey}", LateralMovement, IdsSeverity.Warning, "Possible lateral movement",
                    $"{label} reached {Plural(lateralPeers, "local host")} on admin port{(ports.Count == 1 ? "" : "s")} {string.Join(", ", ports.Take(5))}") with
                {
                    Port = ports.Count == 1 ? ports[0] : null,
                    Metric = lateralPeers,
                    FlowIds = [.. lateral.Select(c => c.Id)],
                    Evidence = EvidenceOf(lateral, now),
                });
            }
        }

        // Feeds are matched once per peer endpoint, not once per flow
        var intelCache = new Dictionary<(string Ip, int? Port, string? Domain), IReadOnlyList<ThreatMatch>>();
        IReadOnlyList<ThreatMatch> IntelFor(ActiveConnectionDto c)
        {
            var key = (c.PeerIp, c.Port, c.Domain);
            if (intelCache.TryGetValue(key, out var cached)) return cached;
            var byIp = ctx.Intel.MatchIp(c.PeerIp, c.Port);
            var byDomain = c.Domain != null ? ctx.Intel.MatchDomain(c.Domain) : [];
            IReadOnlyList<ThreatMatch> matches = byDomain.Count == 0 ? byIp : byIp.Count == 0 ? byDomain : [.. byIp, .. byDomain];
            intelCache[key] = matches;
            return matches;
        }

        foreach (var (clientKey, label, flows) in clients)
        foreach (var c in flows)
        {
            var host = c.Domain ?? c.PeerIp;
            var publicPeer = NetworkHelpers.IsPublicIp(c.PeerIp);
            IdsFinding Flow(string key, string rule, IdsSeverity sev, string title, string detail) =>
                new(key, rule, sev, title, detail)
                {
                    DeviceId = c.DeviceId,
                    ClientKey = clientKey,
                    ClientIp = c.ClientIp,
                    ClientMac = c.ClientMac?.ToUpperInvariant(),
                    PeerIp = c.PeerIp,
                    PeerDomain = c.Domain,
                    Port = c.Port,
                    Protocol = c.Protocol,
                    FlowIds = [c.Id],
                    Evidence = [Evidence(c, now)],
                };

            if (c.Port is int port && RiskyPorts.TryGetValue(port, out var risky) && publicPeer)
            {
                output.Add(c.IsInbound
                    ? Flow($"risky|{clientKey}|{c.PeerIp}|{port}", RiskyPort, IdsSeverity.Warning, $"{risky} exposed to the internet",
                        $"{host}{(c.CountryName != null ? $" ({c.CountryName})" : "")} → {label}:{port} through a port forward")
                    : Flow($"risky|{clientKey}|{c.PeerIp}|{port}", RiskyPort, IdsSeverity.Warning, $"{risky} over the internet",
                        $"{label} ↔ {host}:{port}{(c.CountryName != null ? $" ({c.CountryName})" : "")}"));
            }

            if (publicPeer && !c.IsInbound && c.Domain == null && c.TxBytes >= t.BulkUploadBytes && c.TxBytes > c.RxBytes * 4)
            {
                output.Add(Flow($"upload|{clientKey}|{c.PeerIp}", LargeUpload, IdsSeverity.Warning, "Large upload to unnamed host",
                    $"{label} sent {FormatBytes(c.TxBytes)} to {c.PeerIp}{(c.AsName != null ? $" ({c.AsName})" : "")} — no DNS name was seen for it") with
                { Metric = c.TxBytes });
            }

            var rate = c.RxRate + c.TxRate;
            if (IsUnclassified(c.Application) && (rate >= t.UnclassifiedRate || c.TotalBytes >= t.UnclassifiedBytes))
            {
                output.Add(Flow($"unclassified|{c.Id}", Unclassified, IdsSeverity.Info, "Busy unclassified flow",
                    $"{label} → {host} as {c.Application}: {(rate >= t.UnclassifiedRate ? $"{FormatBytes(rate)}/s" : FormatBytes(c.TotalBytes))} — add a signature to label it") with
                { Persist = false });
            }

            if (publicPeer)
            {
                var matches = IntelFor(c);
                var tor = matches.Where(m => m.Category.StartsWith("tor", StringComparison.Ordinal)).ToList();
                var threats = matches.Where(m => !m.Category.StartsWith("tor", StringComparison.Ordinal)).ToList();
                if (threats.Count > 0)
                {
                    var severity = threats.Max(m => m.Severity);
                    var feeds = string.Join(", ", threats.Select(m => m.FeedName).Distinct());
                    // Someone hitting a forwarded port is background noise compared to a LAN host calling out
                    if (c.IsInbound && severity > IdsSeverity.Warning) severity = IdsSeverity.Warning;
                    output.Add(Flow($"intel|{clientKey}|{c.PeerIp}", ThreatIntel, severity,
                        c.IsInbound ? "Blocklisted host reached a port forward" : "Traffic to blocklisted host",
                        c.IsInbound
                            ? $"{host} → {label}:{c.Port} — listed by {feeds}"
                            : $"{label} → {host}{(c.Port != null ? $":{c.Port}" : "")} — listed by {feeds}") with
                    { Metric = c.TotalBytes });
                }

                // Tor only carries TCP; UDP to a Tor host (NTP, DNS) is that host's own service
                if (!c.IsInbound && IsTcp(c) && tor.Any(m => m.Category == "tor-relay"))
                {
                    output.Add(Flow($"tor|{clientKey}", Tor, IdsSeverity.Warning, "Tor network",
                        $"{label} connects to Tor relay {c.PeerIp}:{c.Port}") with { Metric = c.TotalBytes });
                }
                else if (c.IsInbound && IsTcp(c) && tor.Any(m => m.Category == "tor-exit"))
                {
                    output.Add(Flow($"tor-in|{clientKey}|{c.Port}", Tor, IdsSeverity.Info, "Inbound from Tor",
                        $"Tor exit {c.PeerIp} → {label}:{c.Port} through a port forward"));
                }

                if (!c.IsInbound && c.Port == 25 && IsTcp(c))
                {
                    output.Add(Flow($"smtp|{clientKey}", OutboundSmtp, IdsSeverity.Warning, "Direct outbound SMTP",
                        $"{label} talks SMTP to {host} — mail clients use 465/587; port 25 from a workstation is typical for spam bots"));
                }

                if (!c.IsInbound && (c.Domain?.Contains("stratum", StringComparison.OrdinalIgnoreCase) == true
                    || MiningDomains.Any(d => MatchesDomain(c.Domain, d))))
                {
                    output.Add(Flow($"mining|{clientKey}", Mining, IdsSeverity.Warning, "Crypto-mining pool",
                        $"{label} connects to mining pool {host}:{c.Port}"));
                }

                if (!c.IsInbound && IsTcp(c) && c.Domain == null && IsUnclassified(c.Application)
                    && ctx.FlowFirstSeen(c.Id) is DateTime firstSeen && now - firstSeen >= t.LongLived)
                {
                    var age = now - firstSeen;
                    output.Add(Flow($"longlived|{clientKey}|{c.PeerIp}|{c.Port}", LongLived, IdsSeverity.Info,
                        "Long-lived connection to unnamed host",
                        $"{label} has kept {c.PeerIp}:{c.Port}{(c.AsName != null ? $" ({c.AsName})" : "")} open for {(int)age.TotalHours}h with no DNS name or known application") with
                    { Metric = age.TotalHours });
                }
            }
        }

        return output;
    }
}
