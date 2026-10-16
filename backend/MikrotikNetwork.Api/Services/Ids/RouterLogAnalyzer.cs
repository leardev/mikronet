using System.Net;
using System.Text.RegularExpressions;
using MikrotikNetwork.Api.Models;
using static MikrotikNetwork.Api.Services.Ids.IdsRuleCatalog;
using static MikrotikNetwork.Api.Services.Ids.IdsText;

namespace MikrotikNetwork.Api.Services.Ids;

/// <summary>
/// Turns the router's /log/listen stream into findings: login failures (brute force), logins
/// from the internet, configuration changes and hits on firewall rules with log=yes. These cover
/// what conntrack cannot: packets the firewall drops never get a connection entry. Windows and
/// thresholds come from the router-log rules in the rules file.
/// </summary>
public sealed partial class RouterLogAnalyzer(
    Func<string, IdsClientRef> resolveClient,
    Func<string, bool> isServiceAccount,
    Func<IdsRuleSet>? rules = null)
{
    private const int MaxTrackedSources = 500;

    private readonly Func<IdsRuleSet> _rules = rules ?? (() => IdsRuleSet.Default);

    [GeneratedRegex(@"login failure for user (?<user>\S+) from (?<ip>[0-9a-fA-F.:]+) via (?<via>\S+)", RegexOptions.IgnoreCase)]
    private static partial Regex LoginFailureRegex();

    [GeneratedRegex(@"user (?<user>\S+) logged in from (?<ip>[0-9a-fA-F.:]+) via (?<via>\S+)", RegexOptions.IgnoreCase)]
    private static partial Regex LoginRegex();

    [GeneratedRegex(@"^(?<what>.+?) (?<action>added|changed|removed|moved) by (?<who>\S+)(?: \((?<cmd>.+)\))?\s*$", RegexOptions.IgnoreCase)]
    private static partial Regex ConfigChangeRegex();

    [GeneratedRegex(@"^(?:(?<prefix>.*?)\s+)?(?<chain>[\w-]+): in:(?<in>\S+) out:(?<out>[^,]*),.*?proto (?<proto>[A-Za-z0-9-]+)[^,]*, (?<src>\S+?)->(?<dst>\S+?),", RegexOptions.IgnoreCase)]
    private static partial Regex FirewallRegex();

    private readonly Lock _lock = new();
    private readonly Dictionary<string, Queue<DateTime>> _failures = new(StringComparer.OrdinalIgnoreCase);
    private readonly Dictionary<string, FirewallState> _firewall = new(StringComparer.OrdinalIgnoreCase);

    private sealed class FirewallState(DateTime start)
    {
        public DateTime Start = start;
        public int Hits;
        public readonly HashSet<int> Ports = [];
        public readonly HashSet<string> Sources = new(StringComparer.OrdinalIgnoreCase);
    }

    public IReadOnlyList<IdsFinding> Observe(RouterLogEntry entry)
    {
        var now = entry.Timestamp == default ? DateTime.UtcNow : entry.Timestamp;
        var message = entry.Message.Trim();
        IdsEvidence Evidence() => new(now, Note: IdsText.Truncate($"{entry.Topics}: {message}", 400));

        // Firewall lines are the high-volume ones; route them straight to their own regex
        if (entry.Topics.Contains("firewall", StringComparison.OrdinalIgnoreCase))
            return FirewallRegex().Match(message) is { Success: true } fw && OnFirewall(fw, now, Evidence()) is { } f ? [f] : [];

        // Cheap substring checks keep the unanchored regexes off the bulk of ordinary log lines
        if (message.Contains("login failure", StringComparison.OrdinalIgnoreCase)
            && LoginFailureRegex().Match(message) is { Success: true } fail)
            return [OnLoginFailure(fail, now, Evidence())];

        if (message.Contains("logged in", StringComparison.OrdinalIgnoreCase)
            && LoginRegex().Match(message) is { Success: true } login)
            return OnLogin(login, Evidence()) is { } l ? [l] : [];

        if (message.Contains(" by ", StringComparison.OrdinalIgnoreCase)
            && ConfigChangeRegex().Match(message) is { Success: true } change)
            return [OnConfigChange(change, Evidence(), _rules().Params(ConfigChange).Strings("sensitiveAreas"))];

        return [];
    }

    private IdsFinding OnLoginFailure(Match m, DateTime now, IdsEvidence evidence)
    {
        var ip = m.Groups["ip"].Value;
        var user = m.Groups["user"].Value;
        var via = m.Groups["via"].Value;
        var p = _rules().Params(LoginFailure);
        var window = p.Minutes("windowMinutes", 10);
        var warningCount = p.Int("warningCount", 5);
        int count;
        lock (_lock)
        {
            if (!_failures.TryGetValue(ip, out var q))
            {
                if (_failures.Count >= MaxTrackedSources) PruneLocked(now);
                q = new Queue<DateTime>();
                _failures[ip] = q;
            }
            q.Enqueue(now);
            while (q.Count > 0 && now - q.Peek() > window) q.Dequeue();
            count = q.Count;
        }

        var isPublic = NetworkHelpers.IsPublicIp(ip);
        var severity = count >= p.Int("criticalCount", 20) ? IdsSeverity.Critical
            : isPublic || count >= warningCount ? IdsSeverity.Warning
            : IdsSeverity.Info;
        var source = isPublic ? ip : resolveClient(ip).Label;
        var finding = new IdsFinding($"login-fail|{ip}", LoginFailure, severity,
            count >= warningCount ? "Router login brute force" : "Router login failure",
            $"{Plural(count, "failed login")} from {source} via {via} in {window.TotalMinutes:0} minutes (last user: {user})")
        {
            Metric = count,
            Evidence = [evidence with { ClientIp = isPublic ? null : ip, PeerIp = isPublic ? ip : null }],
            AppendEvidence = true,
        };
        return isPublic ? finding with { PeerIp = ip } : WithClient(finding, ip);
    }

    private IdsFinding? OnLogin(Match m, IdsEvidence evidence)
    {
        var ip = m.Groups["ip"].Value;
        var user = m.Groups["user"].Value;
        var via = m.Groups["via"].Value;
        // Our own polling logs in over the API all the time
        if (isServiceAccount(user) && _rules().Params(RouterLogin).Set("ignoreServiceAccountVia").Contains(via)) return null;

        var isPublic = NetworkHelpers.IsPublicIp(ip);
        var finding = new IdsFinding($"login|{user}|{ip}|{via}", RouterLogin,
            isPublic ? IdsSeverity.Warning : IdsSeverity.Info,
            isPublic ? "Router login from the internet" : "Router login",
            $"User {user} logged in from {(isPublic ? ip : resolveClient(ip).Label)} via {via}")
        {
            Evidence = [evidence with { ClientIp = isPublic ? null : ip, PeerIp = isPublic ? ip : null }],
            AppendEvidence = true,
        };
        return isPublic ? finding with { PeerIp = ip } : WithClient(finding, ip);
    }

    private static IdsFinding OnConfigChange(Match m, IdsEvidence evidence, IReadOnlyList<string> sensitiveAreas)
    {
        var what = m.Groups["what"].Value;
        var action = m.Groups["action"].Value;
        var cmd = m.Groups["cmd"].Success ? m.Groups["cmd"].Value : null;
        // v7 actors look like "winbox-3.40/tcp-msg(winbox):admin@192.168.88.2"; v6 just "admin"
        var who = m.Groups["who"].Value;
        var colon = who.LastIndexOf("):", StringComparison.Ordinal);
        var actor = colon >= 0 ? who[(colon + 2)..] : who;
        var at = actor.IndexOf('@');
        var user = at >= 0 ? actor[..at] : actor;
        var ip = at >= 0 ? actor[(at + 1)..] : null;

        var haystack = $"{what} {cmd}";
        var sensitive = sensitiveAreas.Any(a => haystack.Contains(a, StringComparison.OrdinalIgnoreCase));
        return new IdsFinding($"config|{user}", ConfigChange, sensitive ? IdsSeverity.Warning : IdsSeverity.Info,
            sensitive ? "Sensitive router configuration change" : "Router configuration change",
            $"{user} {action} {what}{(cmd != null ? $": {IdsText.Truncate(cmd, 200)}" : "")}")
        {
            ClientIp = ip != null && IPAddress.TryParse(ip, out _) ? ip : null,
            Evidence = [evidence],
            AppendEvidence = true,
        };
    }

    private IdsFinding? OnFirewall(Match m, DateTime now, IdsEvidence evidence)
    {
        var prefix = m.Groups["prefix"].Success && m.Groups["prefix"].Value.Length > 0 ? m.Groups["prefix"].Value.Trim() : null;
        var chain = m.Groups["chain"].Value;
        var proto = m.Groups["proto"].Value.ToUpperInvariant();
        var (src, _) = SplitEndpoint(m.Groups["src"].Value);
        var (dst, dport) = SplitEndpoint(m.Groups["dst"].Value);
        if (src == null || dst == null) return null;

        var ruleName = prefix ?? chain;
        var key = $"fwlog|{ruleName}|{src}";
        var fw = _rules().Params(FirewallLog);
        var window = fw.Minutes("windowMinutes", 10);
        int hits, ports;
        lock (_lock)
        {
            if (!_firewall.TryGetValue(key, out var state) || now - state.Start > window)
            {
                // A logged drop rule on a busy WAN sees thousands of sources; fold the long tail together
                if (state == null && _firewall.Count >= MaxTrackedSources)
                {
                    PruneLocked(now);
                    if (_firewall.Count >= MaxTrackedSources) key = $"fwlog|{ruleName}|*";
                }
                if (!_firewall.TryGetValue(key, out state) || now - state.Start > window)
                {
                    state = new FirewallState(now);
                    _firewall[key] = state;
                }
            }
            state.Hits++;
            if (dport is int p && state.Ports.Count < 1000) state.Ports.Add(p);
            hits = state.Hits;
            ports = state.Ports.Count;
        }

        var srcPublic = NetworkHelpers.IsPublicIp(src);
        var aggregated = key.EndsWith("|*", StringComparison.Ordinal);
        var scan = !aggregated && ports >= fw.Int("scanPorts", 10);

        // A logged WAN drop rule sees background radiation from thousands of addresses a day; one
        // incident per address would bury everything else. Only scanners keep their own incident.
        if (srcPublic && !scan)
        {
            aggregated = true;
            key = $"fwlog|{ruleName}|*";
            int sources;
            lock (_lock)
            {
                if (!_firewall.TryGetValue(key, out var total) || now - total.Start > window)
                {
                    total = new FirewallState(now);
                    _firewall[key] = total;
                }
                total.Hits++;
                if (total.Sources.Count < 10_000) total.Sources.Add(src);
                hits = total.Hits;
                sources = total.Sources.Count;
            }
            return new IdsFinding(key, FirewallLog, IdsSeverity.Info, $"Firewall: {ruleName}",
                $"{Plural(hits, "packet")} from {Plural(sources, "internet address", "internet addresses")} logged ({chain}), latest {src} → {dst}{(dport != null ? $":{dport}" : "")} {proto}")
            {
                Protocol = proto.Length <= 10 ? proto : null,
                Inbound = true,
                Metric = hits,
                Evidence = [evidence with { ClientIp = dst, PeerIp = src, Port = dport, Protocol = proto }],
                AppendEvidence = true,
            };
        }

        var source = aggregated ? "many sources" : srcPublic ? src : resolveClient(src).Label;
        var finding = new IdsFinding(key, FirewallLog, scan ? IdsSeverity.Warning : IdsSeverity.Info,
            scan ? $"Port scan blocked by firewall ({ruleName})" : $"Firewall: {ruleName}",
            scan
                ? $"{source} hit {Plural(ports, "port")} on {dst} ({chain}, {Plural(hits, "packet")} logged)"
                : $"{source} → {dst}{(dport != null ? $":{dport}" : "")} {proto} ({chain}, {Plural(hits, "packet")} logged)")
        {
            Protocol = proto.Length <= 10 ? proto : null,
            Inbound = srcPublic,
            Port = ports == 1 ? dport : null,
            Metric = scan ? ports : hits,
            Evidence = [evidence with { ClientIp = srcPublic ? dst : src, PeerIp = srcPublic ? src : dst, Port = dport, Protocol = proto }],
            AppendEvidence = true,
        };
        if (aggregated) return finding;
        return srcPublic
            ? (NetworkHelpers.IsPublicIp(dst) ? finding with { PeerIp = src } : WithClient(finding with { PeerIp = src }, dst))
            : WithClient(finding with { PeerIp = dst }, src);
    }

    /// <summary>"1.2.3.4:80", "1.2.3.4", "[2001:db8::1]:80" or a bare IPv6 address.</summary>
    public static (string? Ip, int? Port) SplitEndpoint(string text)
    {
        text = text.Trim();
        if (text.StartsWith('['))
        {
            var close = text.IndexOf(']');
            if (close < 0) return (null, null);
            var ip6 = text[1..close];
            int? port6 = close + 2 < text.Length && int.TryParse(text[(close + 2)..], out var p6) ? p6 : null;
            return IPAddress.TryParse(ip6, out _) ? (ip6, port6) : (null, null);
        }
        var colons = text.Count(c => c == ':');
        if (colons == 1)
        {
            var colon4 = text.IndexOf(':');
            return IPAddress.TryParse(text[..colon4], out _) && int.TryParse(text[(colon4 + 1)..], out var port4)
                ? (text[..colon4], port4)
                : (null, null);
        }
        // An unbracketed IPv6 endpoint is ambiguous ("2001:db8::1:443"); prefer reading it as an address
        if (IPAddress.TryParse(text, out _)) return (text, null);
        var colon = text.LastIndexOf(':');
        if (colon > 0 && int.TryParse(text[(colon + 1)..], out var port) && IPAddress.TryParse(text[..colon], out _))
            return (text[..colon], port);
        return (null, null);
    }

    private IdsFinding WithClient(IdsFinding finding, string ip)
    {
        var client = resolveClient(ip);
        return finding with { ClientKey = client.Key, ClientIp = ip, ClientMac = client.Mac };
    }

    public void Prune(DateTime now)
    {
        lock (_lock) PruneLocked(now);
    }

    private void PruneLocked(DateTime now)
    {
        var set = _rules();
        var loginWindow = set.Params(LoginFailure).Minutes("windowMinutes", 10);
        var firewallWindow = set.Params(FirewallLog).Minutes("windowMinutes", 10);
        foreach (var (ip, q) in _failures.ToList())
        {
            while (q.Count > 0 && now - q.Peek() > loginWindow) q.Dequeue();
            if (q.Count == 0) _failures.Remove(ip);
        }
        foreach (var key in _firewall.Where(kv => now - kv.Value.Start > firewallWindow).Select(kv => kv.Key).ToList())
            _firewall.Remove(key);
    }
}
