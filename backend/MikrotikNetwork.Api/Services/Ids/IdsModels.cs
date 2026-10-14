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
    public string? Protocol { get; init; }

    /// <summary>Rule-specific magnitude; the evidence captured at the highest value is kept.</summary>
    public double? Metric { get; init; }

    /// <summary>Live connection ids that triggered it, so the Connections table can flag rows.</summary>
    public IReadOnlyList<string> FlowIds { get; init; } = [];

    public IReadOnlyList<IdsEvidence> Evidence { get; init; } = [];

    /// <summary>Event sources (logs, DNS) accumulate evidence; snapshot sources replace it.</summary>
    public bool AppendEvidence { get; init; }

    /// <summary>Hints shown live but never stored as an incident (e.g. "add a signature").</summary>
    public bool Persist { get; init; } = true;
}

public sealed record IdsRuleInfo(string Id, string Title, string Source, IdsSeverity DefaultSeverity, string Description);

/// <summary>Every rule the IDS can raise, for the UI's filters and the mute dialog.</summary>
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

    public static readonly IReadOnlyList<IdsRuleInfo> All =
    [
        new(PortScan, "Port scan", "Connections", IdsSeverity.Critical, "A client touched many TCP ports on one host and most went unanswered."),
        new(HostSweep, "Host sweep", "Connections", IdsSeverity.Critical, "A client tried the same port on many hosts without a reply."),
        new(Unanswered, "Unanswered connection attempts", "Connections", IdsSeverity.Warning, "Many TCP handshakes from one client never got a reply."),
        new(ConnectionFlood, "High connection count", "Connections", IdsSeverity.Warning, "One client holds a large share of the router's connection table."),
        new(DnsBypass, "Bypasses router DNS", "Connections", IdsSeverity.Info, "Plain DNS or DNS-over-TLS to an external resolver, invisible to the DNS log."),
        new(DnsOverHttps, "DNS-over-HTTPS", "Connections", IdsSeverity.Info, "HTTPS to a well-known DoH resolver, invisible to the DNS log."),
        new(RiskyPort, "Risky service over the internet", "Connections", IdsSeverity.Warning, "SMB, RDP, Telnet, databases and similar services talking to a public host."),
        new(LargeUpload, "Large upload to unnamed host", "Connections", IdsSeverity.Warning, "Upload far larger than the download, to an IP without a DNS name."),
        new(Unclassified, "Busy unclassified flow", "Connections", IdsSeverity.Info, "A busy flow no signature recognises. Live only, never stored."),
        new(ThreatIntel, "Threat-intel match", "Connections", IdsSeverity.Critical, "Traffic with an address or domain on a threat-intel blocklist."),
        new(Tor, "Tor network", "Connections", IdsSeverity.Warning, "Connections to Tor relays, or inbound from Tor exit nodes."),
        new(OutboundSmtp, "Direct outbound SMTP", "Connections", IdsSeverity.Warning, "A client talking SMTP (port 25) straight to the internet, typical for spam bots."),
        new(Mining, "Crypto-mining pool", "Connections", IdsSeverity.Warning, "Connections to a known cryptocurrency mining pool."),
        new(LateralMovement, "Lateral movement", "Connections", IdsSeverity.Warning, "A client reaching admin services (SSH, SMB, RDP…) on many local hosts."),
        new(LongLived, "Long-lived connection to unnamed host", "Connections", IdsSeverity.Info, "A connection open for hours to an IP with no DNS name and no known application."),
        new(DnsThreat, "Blocklisted domain lookup", "DNS", IdsSeverity.Critical, "A client resolved a domain on a threat-intel blocklist."),
        new(DnsCategory, "High-risk domain category", "DNS", IdsSeverity.Warning, "Cloudflare categorises a looked-up domain as malware, phishing, C2 or similar."),
        new(DnsTunnel, "Possible DNS tunnelling", "DNS", IdsSeverity.Warning, "Many long, unique subdomains of one domain in a short time."),
        new(Dga, "Possible DGA lookups", "DNS", IdsSeverity.Warning, "Many random-looking domains resolved by one client in a short time."),
        new(LoginFailure, "Router login failures", "Router log", IdsSeverity.Warning, "Failed logins on the router (SSH, Winbox, API, web)."),
        new(RouterLogin, "Router login", "Router log", IdsSeverity.Info, "Successful router login; warning when it comes from the internet."),
        new(ConfigChange, "Router configuration change", "Router log", IdsSeverity.Info, "Configuration changed on the router; sensitive areas raise a warning."),
        new(FirewallLog, "Firewall log hits", "Router log", IdsSeverity.Info, "Packets matched a firewall rule with logging enabled."),
        new(AddressList, "Router address-list entry", "Router", IdsSeverity.Info, "The router's own rules put an address on a watched address list."),
        new(ArpConflict, "ARP conflict", "ARP", IdsSeverity.Warning, "An IP moved to another MAC while the old one is still present (spoofing or conflict)."),
        new(ArpMultiIp, "One MAC, many IPs", "ARP", IdsSeverity.Warning, "One MAC answers for many IPv4 addresses (ARP spoofing or a repeater in MAC-NAT mode)."),
    ];

    public static IdsRuleInfo? Find(string id) => All.FirstOrDefault(r => r.Id == id);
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
