using MikrotikNetwork.Api.Models;
using static MikrotikNetwork.Api.Services.Ids.IdsRuleCatalog;
using static MikrotikNetwork.Api.Services.Ids.IdsText;

namespace MikrotikNetwork.Api.Services.Ids;

/// <summary>Who an IP-only event (DNS query, log line) belongs to, resolved from the client roster.</summary>
public sealed record IdsClientRef(string Key, string? Mac, string Label);

/// <summary>
/// Looks at the DNS query stream from the router's syslog: blocklisted domains, tunnelling
/// (many long unique subdomains of one domain) and DGA-style random domains. Keeps small
/// tumbling windows per client; call <see cref="Prune"/> periodically to bound memory.
/// Thresholds, windows and the tunnelling allowlist come from the dns-* rules in the rules file.
/// </summary>
public sealed class DnsAnalyzer(IThreatIntelLookup intel, Func<string, IdsClientRef> resolveClient, Func<IdsRuleSet>? rules = null)
{
    private const int MaxTrackedKeys = 20_000;

    private readonly Func<IdsRuleSet> _rules = rules ?? (() => IdsRuleSet.Default);

    private static readonly HashSet<string> SecondLevelLabels = ["co", "com", "net", "org", "gov", "ac", "edu", "ne", "or", "go", "gob", "nic", "mil"];

    private readonly Lock _lock = new();
    private readonly Dictionary<(string Client, string Base), TunnelState> _tunnel = [];
    private readonly Dictionary<string, DgaState> _dga = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, (DateTime LastSeen, HashSet<string> Clients)> _recent = new(StringComparer.OrdinalIgnoreCase);

    private sealed class TunnelState(DateTime start)
    {
        public DateTime Start = start;
        public readonly HashSet<string> Names = new(StringComparer.OrdinalIgnoreCase);
        public long TotalLength;
    }

    private sealed class DgaState(DateTime start)
    {
        public DateTime Start = start;
        public readonly HashSet<string> Domains = new(StringComparer.OrdinalIgnoreCase);
    }

    /// <summary>Approximate registrable domain: last two labels, or three for "co.uk"-style suffixes.</summary>
    public static string BaseDomain(string domain)
    {
        var labels = domain.Split('.');
        if (labels.Length <= 2) return domain;
        if (labels[^1].Length == 2 && SecondLevelLabels.Contains(labels[^2]))
            return string.Join('.', labels[^3..]);
        return labels[^2] + "." + labels[^1];
    }

    public static double Entropy(string s)
    {
        if (s.Length == 0) return 0;
        var counts = new Dictionary<char, int>();
        foreach (var ch in s) counts[ch] = counts.GetValueOrDefault(ch) + 1;
        double h = 0;
        foreach (var n in counts.Values)
        {
            var p = (double)n / s.Length;
            h -= p * Math.Log2(p);
        }
        return h;
    }

    /// <summary>
    /// A registrable label that looks machine-generated: long, high-entropy and either short on
    /// vowels or heavy on digits. "stackoverflow" passes the entropy bar but has too many vowels.
    /// </summary>
    public static bool LooksGenerated(string label) => LooksGenerated(label, IdsRuleSet.Default.Params(Dga));

    public static bool LooksGenerated(string label, IdsRuleParams p)
    {
        if (label.Length < p.Int("minLabelLength", 12) || label.Any(ch => !char.IsAsciiLetterOrDigit(ch))) return false;
        if (Entropy(label) < p.Number("minEntropy", 3.4)) return false;
        var vowels = label.Count(ch => "aeiou".Contains(ch));
        var digits = label.Count(char.IsAsciiDigit);
        var letters = label.Length - digits;
        var vowelRatio = letters == 0 ? 0 : (double)vowels / letters;
        return vowelRatio < p.Number("maxVowelRatio", 0.25) || (double)digits / label.Length >= p.Number("minDigitRatio", 0.3);
    }

    public IReadOnlyList<IdsFinding> Observe(string clientIp, string domain, string queryType, DateTime now)
    {
        domain = domain.Trim().TrimEnd('.').ToLowerInvariant();
        if (domain.Length == 0 || !domain.Contains('.')) return [];
        var set = _rules();
        foreach (var suffix in set.Params(DnsThreat).Strings("ignoreSuffixes"))
            if (domain.EndsWith(suffix, StringComparison.OrdinalIgnoreCase)) return [];
        var tunnel = set.Params(DnsTunnel);
        var tunnelWindow = tunnel.Minutes("windowMinutes", 5);
        var tunnelUnique = tunnel.Int("uniqueNames", 100);
        var dga = set.Params(Dga);
        var dgaWindow = dga.Minutes("windowMinutes", 10);

        List<IdsFinding>? findings = null;
        var client = resolveClient(clientIp);
        IdsFinding Base(string key, string rule, IdsSeverity sev, string title, string detail) =>
            new(key, rule, sev, title, detail)
            {
                ClientKey = client.Key,
                ClientIp = clientIp,
                ClientMac = client.Mac,
                Evidence = [new IdsEvidence(now, ClientIp: clientIp, Domain: domain, Note: queryType)],
                AppendEvidence = true,
            };

        var matches = intel.MatchDomain(domain);
        if (matches.Count > 0)
        {
            (findings ??= []).Add(Base($"dns-intel|{client.Key}|{domain}", DnsThreat, matches.Max(m => m.Severity),
                "Blocklisted domain lookup",
                $"{client.Label} looked up {domain} — listed by {string.Join(", ", matches.Select(m => m.FeedName).Distinct())}") with
            { PeerDomain = domain });
        }

        var baseDomain = BaseDomain(domain);
        lock (_lock)
        {
            if (_recent.Count < MaxTrackedKeys || _recent.ContainsKey(domain))
            {
                if (!_recent.TryGetValue(domain, out var r)) r = (now, new HashSet<string>(StringComparer.OrdinalIgnoreCase));
                if (r.Clients.Count < 5) r.Clients.Add(clientIp);
                _recent[domain] = (now, r.Clients);
            }

            // Tunnelling: what varies is the part left of the registrable domain. Short labels
            // (www, api, cdn…) can't carry a payload, and skipping them keeps the state small.
            var subLength = domain.Length - baseDomain.Length - 1;
            if (subLength >= tunnel.Int("minLabelLength", 10) && !tunnel.Set("allowlist").Contains(baseDomain)
                && TrackTunnel(clientIp, baseDomain, domain[..subLength], now, tunnelWindow, tunnelUnique * 4) is { } stats
                && stats.Unique >= tunnelUnique && stats.AvgLength >= tunnel.Number("avgLength", 20))
            {
                (findings ??= []).Add(Base($"dns-tunnel|{client.Key}|{baseDomain}", DnsTunnel, set.SeverityOf(DnsTunnel, IdsSeverity.Warning),
                    "Possible DNS tunnelling",
                    $"{client.Label} queried {Plural(stats.Unique, "unique subdomain")} of {baseDomain} (avg {stats.AvgLength:0} chars) within {tunnelWindow.TotalMinutes:0} minutes") with
                { PeerDomain = baseDomain, Metric = stats.Unique });
            }

            var dot = baseDomain.IndexOf('.');
            if (dot >= dga.Int("minLabelLength", 12) && LooksGenerated(baseDomain[..dot], dga))
            {
                if (!_dga.TryGetValue(clientIp, out var state) || now - state.Start > dgaWindow)
                {
                    state = new DgaState(now);
                    _dga[clientIp] = state;
                }
                state.Domains.Add(baseDomain);
                if (state.Domains.Count >= dga.Int("domains", 10))
                {
                    (findings ??= []).Add(Base($"dga|{client.Key}", Dga, set.SeverityOf(Dga, IdsSeverity.Warning), "Possible DGA lookups",
                        $"{client.Label} resolved {Plural(state.Domains.Count, "random-looking domain")} within {dgaWindow.TotalMinutes:0} minutes, e.g. {string.Join(", ", state.Domains.Take(3))}") with
                    { Metric = state.Domains.Count });
                }
            }
        }

        return (IReadOnlyList<IdsFinding>?)findings ?? [];
    }

    /// <summary>Adds one subdomain to the client's window; null when the tracking table is full. Caller holds the lock.</summary>
    private (int Unique, double AvgLength)? TrackTunnel(string clientIp, string baseDomain, string sub, DateTime now, TimeSpan window, int maxNames)
    {
        var key = (clientIp, baseDomain);
        if (!_tunnel.TryGetValue(key, out var state) || now - state.Start > window)
        {
            if (state == null && _tunnel.Count >= MaxTrackedKeys) return null;
            state = new TunnelState(now);
            _tunnel[key] = state;
        }
        // Past this the verdict can't change within the window; stop growing the set
        if (state.Names.Count < maxNames && state.Names.Add(sub)) state.TotalLength += sub.Length;
        return (state.Names.Count, (double)state.TotalLength / state.Names.Count);
    }

    /// <summary>Domains seen since the last call, with up to five clients each; clears the set.</summary>
    public IReadOnlyList<(string Domain, IReadOnlyCollection<string> Clients)> DrainRecentDomains()
    {
        lock (_lock)
        {
            var result = _recent.Select(kv => (kv.Key, (IReadOnlyCollection<string>)kv.Value.Clients)).ToList();
            _recent.Clear();
            return result;
        }
    }

    public void Prune(DateTime now)
    {
        var set = _rules();
        var tunnelWindow = set.Params(DnsTunnel).Minutes("windowMinutes", 5);
        var dgaWindow = set.Params(Dga).Minutes("windowMinutes", 10);
        lock (_lock)
        {
            foreach (var key in _tunnel.Where(kv => now - kv.Value.Start > tunnelWindow).Select(kv => kv.Key).ToList())
                _tunnel.Remove(key);
            foreach (var key in _dga.Where(kv => now - kv.Value.Start > dgaWindow).Select(kv => kv.Key).ToList())
                _dga.Remove(key);
        }
    }
}
