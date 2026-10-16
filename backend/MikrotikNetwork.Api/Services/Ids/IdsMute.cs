using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services.Ids;

/// <summary>What a mute is tested against: a fresh finding or an incident that is already recorded.</summary>
public readonly record struct IdsMuteTarget(
    string RuleId,
    IdsSeverity Severity,
    string? ClientKey,
    string? ClientIp,
    string? ClientMac,
    string? PeerIp,
    string? PeerDomain,
    int? Port,
    int? SourcePort,
    string? Protocol,
    bool? Inbound)
{
    public static IdsMuteTarget Of(IdsFinding f) =>
        new(f.RuleId, f.Severity, f.ClientKey, f.ClientIp, f.ClientMac, f.PeerIp, f.PeerDomain, f.Port, f.SourcePort, f.Protocol, f.Inbound);

    public static IdsMuteTarget Of(IdsIncident i) =>
        new(i.RuleId, i.Severity, i.ClientKey, i.ClientIp, i.ClientMac, i.PeerIp, i.PeerDomain, i.Port, i.SourcePort, i.Protocol, i.Inbound);
}

/// <summary>An <see cref="IdsSuppression"/> with its port lists parsed once, for matching on every poll.</summary>
public sealed class IdsMute
{
    public const string Inbound = "inbound";
    public const string Outbound = "outbound";
    public static readonly IReadOnlyList<string> Protocols = ["TCP", "UDP", "ICMP", "GRE", "ESP"];

    private const int MaxPortEntries = 50;

    public IdsSuppression Row { get; }
    private readonly PortRange[] _ports;
    private readonly PortRange[] _sourcePorts;

    private readonly record struct PortRange(int From, int To);

    private IdsMute(IdsSuppression row)
    {
        Row = row;
        _ports = ParsePorts(row.Ports, out _) ?? [];
        _sourcePorts = ParsePorts(row.SourcePorts, out _) ?? [];
    }

    public static IdsMute Compile(IdsSuppression row) => new(row);

    /// <summary>A mute with nothing set would silence everything, so it never matches.</summary>
    public static bool HasCriteria(IdsSuppression s) =>
        s.RuleIds.Count > 0 || s.Clients.Count > 0 || s.Peer != null || s.Ports != null || s.SourcePorts != null
        || s.Protocol != null || s.Direction != null || s.MaxSeverity != null;

    /// <summary>Muting a rule everywhere switches it off, which the rules list shows.</summary>
    public static bool IsRuleOnly(IdsSuppression s) =>
        s.RuleIds.Count > 0 && s.Clients.Count == 0 && s.Peer == null && s.Ports == null && s.SourcePorts == null
        && s.Protocol == null && s.Direction == null && s.MaxSeverity == null;

    public bool Matches(IdsMuteTarget t, DateTime now)
    {
        var s = Row;
        if (!s.Enabled || !HasCriteria(s)) return false;
        if (s.ExpiresAt is DateTime exp && exp <= now) return false;
        if (s.MaxSeverity is IdsSeverity max && t.Severity > max) return false;
        if (s.RuleIds.Count > 0 && !s.RuleIds.Contains(t.RuleId, StringComparer.Ordinal)) return false;
        if (s.Clients.Count > 0 && !s.Clients.Any(c => SameText(c, t.ClientKey) || SameText(c, t.ClientIp) || SameText(c, t.ClientMac))) return false;
        if (s.Peer != null && !(SameText(s.Peer, t.PeerIp) || IsSameOrSubdomain(t.PeerDomain, s.Peer))) return false;
        if (s.Protocol != null && !SameText(s.Protocol, t.Protocol)) return false;
        if (s.Direction != null && t.Inbound != (s.Direction == Inbound)) return false;
        if (_ports.Length > 0 && !(t.Port is int port && InRanges(_ports, port))) return false;
        // Flows from many ephemeral ports have no single source port; those still match
        if (_sourcePorts.Length > 0 && t.SourcePort is int sourcePort && !InRanges(_sourcePorts, sourcePort)) return false;
        return true;
    }

    /// <summary>Parses "22, 80,443, 6000-6100" into canonical "22,80,443,6000-6100"; null for blank input.</summary>
    public static string? NormalizePorts(string? spec, out string? error)
    {
        var ranges = ParsePorts(spec, out error);
        return ranges == null ? null : string.Join(',', ranges.Select(r => r.From == r.To ? r.From.ToString() : $"{r.From}-{r.To}"));
    }

    private static PortRange[]? ParsePorts(string? spec, out string? error)
    {
        error = null;
        if (string.IsNullOrWhiteSpace(spec)) return null;
        var parts = spec.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
        if (parts.Length > MaxPortEntries)
        {
            error = $"at most {MaxPortEntries} ports or ranges";
            return null;
        }
        var ranges = new List<PortRange>(parts.Length);
        foreach (var part in parts)
        {
            var dash = part.IndexOf('-');
            var fromText = dash < 0 ? part : part[..dash].Trim();
            var toText = dash < 0 ? part : part[(dash + 1)..].Trim();
            if (!int.TryParse(fromText, out var from) || !int.TryParse(toText, out var to)
                || from is < 0 or > 65535 || to is < 0 or > 65535 || from > to)
            {
                error = $"'{part}' is not a port (0-65535) or a range like 6000-6100";
                return null;
            }
            ranges.Add(new PortRange(from, to));
        }
        return ranges.Count == 0 ? null : [.. ranges.Distinct().OrderBy(r => r.From).ThenBy(r => r.To)];
    }

    private static bool InRanges(PortRange[] ranges, int port)
    {
        foreach (var r in ranges)
            if (port >= r.From && port <= r.To) return true;
        return false;
    }

    private static bool SameText(string value, string? candidate) =>
        candidate != null && string.Equals(value, candidate, StringComparison.OrdinalIgnoreCase);

    private static bool IsSameOrSubdomain(string? domain, string parent) =>
        domain != null && domain.EndsWith(parent, StringComparison.OrdinalIgnoreCase)
        && (domain.Length == parent.Length || domain[^(parent.Length + 1)] == '.');
}
