using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services.Ids;

/// <summary>
/// One row of proof attached to an incident: a flow from the connection table, a router log
/// line or a DNS query. Only the fields that make sense for the source are set.
/// </summary>
public sealed record IdsEvidence(
    DateTime Time,
    string? ClientIp = null,
    string? PeerIp = null,
    int? Port = null,
    string? Protocol = null,
    string? Domain = null,
    string? Application = null,
    long? TxBytes = null,
    long? RxBytes = null,
    int? Connections = null,
    string? State = null,
    string? Country = null,
    string? Note = null);

/// <summary>
/// A rule firing for one key at one moment. The IdsService folds findings with the same key into
/// a single incident until the key goes quiet.
/// </summary>
public sealed record IdsFinding(string Key, string RuleId, IdsSeverity Severity, string Title, string Detail)
{
    public Guid? DeviceId { get; init; }
    public string? ClientKey { get; init; }
    public string? ClientIp { get; init; }
    public string? ClientMac { get; init; }
    public string? PeerIp { get; init; }
    public string? PeerDomain { get; init; }
    public int? Port { get; init; }
    /// <summary>Client-side port when the whole finding shares one.</summary>
    public int? SourcePort { get; init; }
    public string? Protocol { get; init; }
    /// <summary>True for port-forwarded flows, false for outbound ones; null when mixed or not a flow.</summary>
    public bool? Inbound { get; init; }

    /// <summary>Rule-specific magnitude; the evidence captured at the highest value is kept.</summary>
    public double? Metric { get; init; }

    /// <summary>Live connection ids that triggered it, so the Connections table can flag rows.</summary>
    public IReadOnlyList<string> FlowIds { get; init; } = [];

    public IReadOnlyList<IdsEvidence> Evidence { get; init; } = [];

    /// <summary>Event sources (logs, DNS) accumulate evidence; snapshot sources replace it.</summary>
    public bool AppendEvidence { get; init; }

    /// <summary>Why the rule fired: matched conditions with the flow's values, thresholds passed, severity changes.</summary>
    public IReadOnlyList<string> Why { get; init; } = [];

    /// <summary>Hints shown live but never stored as an incident (e.g. "add a signature").</summary>
    public bool Persist { get; init; } = true;
}

/// <summary>
/// Ids of the rules the code refers to. Titles, descriptions, severities and thresholds live in
/// Data/ids-rules.json (see <see cref="IdsRuleSet"/>), which can also add rules of its own.
/// </summary>
public static class IdsRuleCatalog
{
    public const string PortScan = "port-scan";
    public const string HostSweep = "host-sweep";
    public const string Unanswered = "unanswered";
    public const string ConnectionFlood = "connection-flood";
    public const string DnsBypass = "dns-bypass";
    public const string DnsOverHttps = "dns-doh";
    public const string RiskyPort = "risky-port";
    public const string LargeUpload = "large-upload";
    public const string Unclassified = "unclassified";
    public const string ThreatIntel = "threat-intel";
    public const string Tor = "tor";
    public const string OutboundSmtp = "smtp-outbound";
    public const string Mining = "crypto-mining";
    public const string LateralMovement = "lateral-movement";
    public const string LongLived = "long-lived";
    public const string DnsThreat = "dns-threat";
    public const string DnsCategory = "dns-category";
    public const string DnsTunnel = "dns-tunnel";
    public const string Dga = "dns-dga";
    public const string LoginFailure = "login-failure";
    public const string RouterLogin = "router-login";
    public const string ConfigChange = "config-change";
    public const string FirewallLog = "firewall-log";
    public const string AddressList = "address-list";
    public const string ArpConflict = "arp-conflict";
    public const string ArpMultiIp = "arp-multi-ip";
    public const string RouterHardening = "router-hardening";
}

public sealed record ThreatMatch(string FeedId, string FeedName, IdsSeverity Severity, string Category);

/// <summary>Seam over ThreatIntelService so rules can be tested without downloading feeds.</summary>
public interface IThreatIntelLookup
{
    /// <param name="port">Destination port; port-aware feeds (Tor relays) only match their advertised endpoints.</param>
    IReadOnlyList<ThreatMatch> MatchIp(string ip, int? port = null);
    IReadOnlyList<ThreatMatch> MatchDomain(string domain);
}

public sealed class NoThreatIntel : IThreatIntelLookup
{
    public static readonly NoThreatIntel Instance = new();
    public IReadOnlyList<ThreatMatch> MatchIp(string ip, int? port = null) => [];
    public IReadOnlyList<ThreatMatch> MatchDomain(string domain) => [];
}

public static class IdsText
{
    public static string Plural(long n, string word) => $"{n:N0} {word}{(n == 1 ? "" : "s")}";

    public static string Plural(long n, string word, string pluralWord) => $"{n:N0} {(n == 1 ? word : pluralWord)}";

    public static string FormatBytes(long bytes)
    {
        string[] units = ["B", "KB", "MB", "GB", "TB"];
        double v = bytes;
        var i = 0;
        while (v >= 1024 && i < units.Length - 1) { v /= 1024; i++; }
        return i == 0 ? $"{bytes} B" : $"{v:0.#} {units[i]}";
    }

    public static string Truncate(string s, int max) => s.Length <= max ? s : s[..(max - 1)] + "…";
}
