using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services.Polling;
using static MikrotikNetwork.Api.Services.Ids.IdsRuleCatalog;
using static MikrotikNetwork.Api.Services.Ids.IdsText;

namespace MikrotikNetwork.Api.Services.Ids;

/// <summary>
/// Layer-2 anomalies from successive ARP snapshots: an IP that moves to another MAC while the old
/// MAC is still around (spoofing or an address conflict), and one MAC answering for many IPs.
/// A plain DHCP reassignment — old MAC gone — is not reported.
/// </summary>
public sealed class ArpAnalyzer(Func<IdsRuleSet>? rules = null)
{
    private readonly Func<IdsRuleSet> _rules = rules ?? (() => IdsRuleSet.Default);
    private readonly Lock _lock = new();
    private readonly Dictionary<Guid, Dictionary<string, (string Mac, DateTime Seen)>> _lastMac = [];

    public IReadOnlyList<IdsFinding> Observe(
        Guid deviceId,
        IReadOnlyList<PolledArpEntry> entries,
        IReadOnlySet<string> infrastructureIps,
        Func<string, IdsClientRef> resolveMac,
        DateTime now)
    {
        var set = _rules();
        var multiIpThreshold = set.Params(ArpMultiIp).Int("threshold", 5);
        var memory = set.Params(ArpConflict).Minutes("memoryMinutes", 30);
        var findings = new List<IdsFinding>();
        var ipToMac = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
        var macToIps = new Dictionary<string, List<string>>(StringComparer.OrdinalIgnoreCase);
        foreach (var e in entries)
        {
            if (!e.IsComplete || string.IsNullOrEmpty(e.MacAddress)) continue;
            var mac = e.MacAddress.ToUpperInvariant();
            // Multicast/broadcast MACs are never a host
            if (mac.Length >= 2 && (Convert.ToByte(mac[..2], 16) & 1) != 0) continue;
            foreach (var ip in e.AllIpv4Addresses)
            {
                ipToMac[ip] = mac;
                if (!macToIps.TryGetValue(mac, out var ips)) macToIps[mac] = ips = [];
                ips.Add(ip);
            }
        }

        foreach (var (mac, ips) in macToIps)
        {
            if (ips.Count < multiIpThreshold) continue;
            var client = resolveMac(mac);
            findings.Add(new IdsFinding($"arpmulti|{mac}", ArpMultiIp, set.SeverityOf(ArpMultiIp, IdsSeverity.Warning), "One MAC answers for many IPs",
                $"{client.Label} ({mac}) answers ARP for {Plural(ips.Count, "IPv4 address", "IPv4 addresses")} — ARP spoofing, or a range extender in MAC-NAT mode")
            {
                DeviceId = deviceId,
                ClientKey = mac,
                ClientMac = mac,
                Metric = ips.Count,
                Evidence = [.. ips.Order().Take(25).Select(ip => new IdsEvidence(now, ClientIp: ip, Note: $"answered by {mac}"))],
            });
        }

        lock (_lock)
        {
            if (!_lastMac.TryGetValue(deviceId, out var last)) _lastMac[deviceId] = last = new(StringComparer.OrdinalIgnoreCase);

            foreach (var (ip, mac) in ipToMac)
            {
                if (last.TryGetValue(ip, out var prev) && now - prev.Seen <= memory
                    && !string.Equals(prev.Mac, mac, StringComparison.OrdinalIgnoreCase)
                    && macToIps.ContainsKey(prev.Mac))
                {
                    var infra = infrastructureIps.Contains(ip);
                    var oldClient = resolveMac(prev.Mac);
                    var newClient = resolveMac(mac);
                    findings.Add(new IdsFinding($"arpconflict|{ip}", ArpConflict, infra ? IdsSeverity.Critical : IdsSeverity.Warning,
                        infra ? "ARP takeover of a network device" : "ARP conflict",
                        $"{ip} moved from {oldClient.Label} ({prev.Mac}) to {newClient.Label} ({mac}) while the old MAC is still on the network")
                    {
                        DeviceId = deviceId,
                        ClientKey = mac,
                        ClientIp = ip,
                        ClientMac = mac,
                        Evidence = [new IdsEvidence(now, ClientIp: ip, Note: $"{prev.Mac} → {mac}")],
                        AppendEvidence = true,
                    });
                }
                last[ip] = (mac, now);
            }

            foreach (var ip in last.Where(kv => now - kv.Value.Seen > memory).Select(kv => kv.Key).ToList())
                last.Remove(ip);
        }

        return findings;
    }

    public void Forget(Guid deviceId)
    {
        lock (_lock) _lastMac.Remove(deviceId);
    }
}

/// <summary>
/// Dynamic entries the router's own rules (PSD, connection-limit, brute-force stages) put on
/// address lists. A LAN host on such a list is reported individually; internet hosts are
/// background radiation and are rolled up per list.
/// </summary>
public static class AddressListRules
{
    /// <summary>The address-list rule's patterns from the built-in rules file.</summary>
    public static IReadOnlyList<string> DefaultPatterns => IdsRuleSet.Default.Params(AddressList).Strings("patterns");

    public static bool MatchesPattern(string name, string pattern)
    {
        pattern = pattern.Trim();
        if (pattern.Length == 0) return false;
        var parts = pattern.Split('*');
        var pos = 0;
        for (var i = 0; i < parts.Length; i++)
        {
            var part = parts[i];
            if (part.Length == 0) continue;
            var idx = name.IndexOf(part, pos, StringComparison.OrdinalIgnoreCase);
            if (idx < 0 || (i == 0 && idx != 0)) return false;
            pos = idx + part.Length;
        }
        return parts[^1].Length == 0 || pos == name.Length;
    }

    public static IReadOnlyList<IdsFinding> Evaluate(
        Guid deviceId,
        IReadOnlyList<Dictionary<string, string>> rows,
        IReadOnlyList<string> patterns,
        Func<string, IdsClientRef> resolveIp,
        DateTime now)
    {
        var findings = new List<IdsFinding>();
        var perList = new Dictionary<string, List<(string Address, string? Comment, string? Timeout)>>(StringComparer.OrdinalIgnoreCase);

        foreach (var row in rows)
        {
            if (!row.TryGetValue("dynamic", out var dyn) || dyn != "true") continue;
            if (!row.TryGetValue("list", out var list) || !row.TryGetValue("address", out var address)) continue;
            if (!patterns.Any(p => MatchesPattern(list, p))) continue;
            row.TryGetValue("comment", out var comment);
            row.TryGetValue("timeout", out var timeout);

            var ip = address.Split('/')[0];
            if (System.Net.IPAddress.TryParse(ip, out _) && !NetworkHelpers.IsPublicIp(ip))
            {
                var client = resolveIp(ip);
                findings.Add(new IdsFinding($"addrlist|{list}|{ip}", AddressList, IdsSeverity.Warning,
                    $"LAN host flagged by router ({list})",
                    $"The router's firewall put {client.Label} on address list '{list}'{(comment != null ? $" ({comment})" : "")}")
                {
                    DeviceId = deviceId,
                    ClientKey = client.Key,
                    ClientIp = ip,
                    ClientMac = client.Mac,
                    Evidence = [new IdsEvidence(now, ClientIp: ip, Note: $"{list}{(timeout != null ? $", expires in {timeout}" : "")}")],
                });
                continue;
            }

            if (!perList.TryGetValue(list, out var entries)) perList[list] = entries = [];
            entries.Add((address, comment, timeout));
        }

        foreach (var (list, entries) in perList)
        {
            findings.Add(new IdsFinding($"addrlist|{list}", AddressList, IdsSeverity.Info,
                $"Router address list '{list}'",
                $"{Plural(entries.Count, "internet address", "internet addresses")} currently on '{list}', e.g. {string.Join(", ", entries.Take(3).Select(e => e.Address))}")
            {
                DeviceId = deviceId,
                Metric = entries.Count,
                // Longest remaining timeout first: those were added most recently
                Evidence = [.. entries
                    .OrderByDescending(e => DevicePollingService.ParseRouterOsDuration(e.Timeout) ?? 0)
                    .Take(25)
                    .Select(e => new IdsEvidence(now, PeerIp: e.Address.Split('/')[0], Note: e.Comment ?? (e.Timeout != null ? $"expires in {e.Timeout}" : null)))],
            });
        }

        return findings;
    }
}
