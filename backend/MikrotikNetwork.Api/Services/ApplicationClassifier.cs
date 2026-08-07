using System.Net;
using System.Text.Json;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Classifies network traffic into application categories based on
/// destination port, protocol, and known IP ranges / SNI patterns.
/// Mappings for ASN and domain classification are loaded from Data/app-signatures.json.
/// </summary>
public static class ApplicationClassifier
{
    // --- Loaded from app-signatures.json at startup ---
    private static Dictionary<string, string> _asDomains = new(StringComparer.OrdinalIgnoreCase);
    private static List<KeyValuePair<string, string>> _asNameKeywords = [];
    private static List<(string App, string[] Fragments)> _domainPatterns = [];
    private static HashSet<string> _refinableTags = new(StringComparer.OrdinalIgnoreCase);
    private static List<(string Keyword, string App, HashSet<string> AsDomains, string[] HostDomains)> _hostnameKeywords = [];
    private static string[] _cdnSuffixes = [];

    /// <summary>Shortest brand label accepted when matching a CDN-embedded origin domain.</summary>
    private const int MinOriginLabelLength = 4;

    /// <summary>
    /// Load application signatures from the JSON mapping file.
    /// Call once at application startup.
    /// </summary>
    public static void LoadSignatures(string jsonPath)
    {
        if (!File.Exists(jsonPath))
        {
            Console.WriteLine($"[ApplicationClassifier] Signatures file not found: {jsonPath}");
            return;
        }

        var json = File.ReadAllText(jsonPath);
        using var doc = JsonDocument.Parse(json, new JsonDocumentOptions { CommentHandling = JsonCommentHandling.Skip });
        var root = doc.RootElement;

        // AS domain → app (exact match)
        if (root.TryGetProperty("asDomains", out var asDomains))
        {
            var dict = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
            foreach (var prop in asDomains.EnumerateObject())
            {
                if (prop.Name.StartsWith("_")) continue; // skip comments
                dict[prop.Name] = prop.Value.GetString()!;
            }
            _asDomains = dict;
        }

        // AS name keywords → app (substring match, order preserved)
        if (root.TryGetProperty("asNameKeywords", out var asNameKw))
        {
            var list = new List<KeyValuePair<string, string>>();
            foreach (var prop in asNameKw.EnumerateObject())
            {
                if (prop.Name.StartsWith("_")) continue;
                list.Add(new(prop.Name.ToUpperInvariant(), prop.Value.GetString()!));
            }
            _asNameKeywords = list;
        }

        // Domain patterns → app (substring match on resolved hostname)
        if (root.TryGetProperty("domainPatterns", out var domainPats))
        {
            var list = new List<(string App, string[] Fragments)>();
            foreach (var prop in domainPats.EnumerateObject())
            {
                if (prop.Name.StartsWith("_")) continue;
                var fragments = prop.Value.EnumerateArray()
                    .Select(e => e.GetString()!.ToLowerInvariant())
                    .ToArray();
                list.Add((prop.Name, fragments));
            }
            _domainPatterns = list;
        }

        // Refinable tags — classifications that domainPatterns can override
        if (root.TryGetProperty("refinableTags", out var refinable) &&
            refinable.TryGetProperty("tags", out var tags))
        {
            var set = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (var t in tags.EnumerateArray())
                set.Add(t.GetString()!);
            _refinableTags = set;
        }

        // Hostname keywords — ASN-scoped keyword rules
        if (root.TryGetProperty("hostnameKeywords", out var hkSection) &&
            hkSection.TryGetProperty("rules", out var hkRules))
        {
            var list = new List<(string Keyword, string App, HashSet<string> AsDomains, string[] HostDomains)>();
            foreach (var rule in hkRules.EnumerateArray())
            {
                var keyword = rule.GetProperty("keyword").GetString()!.ToLowerInvariant();
                var app = rule.GetProperty("app").GetString()!;
                var domains = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                if (rule.TryGetProperty("asDomains", out var ruleAsDomains))
                {
                    foreach (var d in ruleAsDomains.EnumerateArray())
                        domains.Add(d.GetString()!);
                }
                string[] hostDomains = [];
                if (rule.TryGetProperty("hostDomains", out var ruleHostDomains))
                {
                    hostDomains = ruleHostDomains.EnumerateArray()
                        .Select(e => e.GetString()!.ToLowerInvariant())
                        .ToArray();
                }
                list.Add((keyword, app, domains, hostDomains));
            }
            _hostnameKeywords = list;
        }

        // CDN suffixes — for extracting origin domains from CDN wrappers
        if (root.TryGetProperty("cdnSuffixes", out var cdnSection) &&
            cdnSection.TryGetProperty("suffixes", out var cdnArr))
        {
            _cdnSuffixes = cdnArr.EnumerateArray()
                .Select(e => e.GetString()!.ToLowerInvariant())
                .ToArray();
        }

        Console.WriteLine($"[ApplicationClassifier] Loaded {_asDomains.Count} AS domains, " +
                          $"{_asNameKeywords.Count} AS name keywords, {_domainPatterns.Count} domain patterns, " +
                          $"{_hostnameKeywords.Count} hostname keyword rules, {_cdnSuffixes.Length} CDN suffixes");
    }

    /// <summary>
    /// Classify a connection into a human-readable application name.
    /// </summary>
    public static string Classify(string protocol, int? dstPort, string? dstIp)
    {
        var proto = protocol.ToUpperInvariant();

        if (dstPort is null or 0)
        {
            // Protocols without ports
            return proto switch
            {
                "ICMP" => "ICMP",
                "GRE" => "GRE / VPN",
                "ESP" => "IPSec VPN",
                "AH" => "IPSec VPN",
                "OSPF" => "OSPF",
                "IGMP" => "IGMP",
                _ => proto
            };
        }

        var port = dstPort.Value;

        // Well-known ports
        var byPort = ClassifyByPort(proto, port);
        if (byPort != null) return byPort;

        // Fallback — high ports
        if (port >= 1024)
            return $"{proto}/{port}";

        return "Other";
    }

    internal static string? ClassifyByPort(string proto, int port)
    {
        return port switch
        {
            // QUIC/HTTP3 must come before generic 443
            443 when proto == "UDP" => "QUIC / HTTP3",

            // Web
            80 => "HTTP",
            443 => "HTTPS",
            8443 => "HTTPS (Alt)",
            8080 or 8081 or 8888 => "HTTP Proxy",

            // Proxmox
            8006 => "Proxmox VE",
            8007 => "Proxmox Backup Server",

            // Synology DSM
            5000 when proto == "TCP" => "Synology DSM",
            5001 when proto == "TCP" => "Synology DSM (HTTPS)",
            6556 when proto == "TCP" => "CheckMK Agent",

            // DNS
            53 => "DNS",
            853 => "DNS over TLS",
            5353 or 5354 => "mDNS",
            5355 => "LLMNR",

            // Remote Access
            22 => "SSH",
            23 => "Telnet",
            3389 => "RDP",
            5938 => "TeamViewer",
            >= 21115 and <= 21119 => "RustDesk",
            >= 5900 and <= 5909 => "VNC",

            // File Transfer / Storage
            21 or 20 => "FTP",
            69 => "TFTP",
            115 => "SFTP",
            873 => "rsync",
            2049 => "NFS",
            445 => "SMB / CIFS",
            137 or 138 or 139 => "NetBIOS / SMB",
            3260 => "iSCSI",

            // Email
            25 or 465 or 587 => "Email (SMTP)",
            110 or 995 => "Email (POP3)",
            143 or 993 => "Email (IMAP)",

            // VPN
            1194 => "OpenVPN",
            500 or 4500 or 4501 => "IPSec VPN",
            1701 => "L2TP VPN",
            1723 => "PPTP VPN",
            51820 => "WireGuard",

            // Database
            3306 => "MySQL",
            5432 => "PostgreSQL",
            1433 or 1434 => "MSSQL",
            27017 => "MongoDB",
            6379 => "Redis",
            11211 => "Memcached",
            9200 or 9300 => "Elasticsearch",

            // Message Queues / Middleware
            5672 or 5671 => "AMQP / RabbitMQ",
            9092 => "Kafka",
            1883 or 8883 => "MQTT",

            // Directory / Auth
            389 or 636 or 3268 or 3269 => "LDAP",
            88 => "Kerberos",
            749 => "Kerberos Admin",

            // Printing
            631 => "IPP (Printing)",
            9100 => "RAW Print",

            // Voice / Chat (guarded patterns first)
            3478 => "STUN / TURN",
            >= 50000 and <= 50100 when proto == "UDP" => "TeamSpeak (Voice)",
            >= 16384 and <= 16487 when proto == "UDP" => "RTP (VoIP)",

            // Gaming
            1119 or 1120 => "Battle.net",
            >= 27015 and <= 27030 => "Steam",
            >= 27036 and <= 27037 => "Steam",
            4380 => "Steam",
            6672 or 14242 or 14243 => "Epic Games",
            9339 or 9345 => "Supercell",
            5222 or 5223 => "XMPP / Game Chat",
            3074 => "Xbox Live",
            >= 3658 and <= 3659 => "PlayStation Network",
            25565 => "Minecraft",

            // Voice / Chat
            9987 => "TeamSpeak",
            64738 => "Mumble",
            5060 or 5061 => "SIP (VoIP)",

            // Streaming
            1935 => "RTMP (Streaming)",
            554 => "RTSP (Streaming)",
            8554 => "RTSP (Alt)",

            // Infrastructure
            123 => "NTP",
            161 or 162 => "SNMP",
            514 => "Syslog",
            67 or 68 => "DHCP",
            546 or 547 => "DHCPv6",
            179 => "BGP",
            520 or 521 => "RIP",
            >= 33434 and <= 33534 when proto == "UDP" => "Traceroute",

            // Container / Orchestration
            2375 or 2376 => "Docker",
            6443 => "Kubernetes API",
            2379 or 2380 => "etcd",
            8500 or 8501 => "Consul",

            // Windows Update Delivery Optimization (peer-to-peer)
            7680 when proto == "TCP" => "Windows Update",

            // Mikrotik
            8291 => "Winbox",
            8728 or 8729 => "RouterOS API",

            // Home Automation
            8123 => "Home Assistant",
            21064 => "HomeKit Bridge",

            _ => null
        };
    }

    /// <summary>
    /// Returns true if the classification can be further refined by ASN/domain data.
    /// Includes explicit refinable tags and fallback port labels like "TCP/40800".
    /// </summary>
    private static bool IsRefinable(string classification)
    {
        if (_refinableTags.Contains(classification)) return true;
        // Unrecognized port classifications (e.g. "TCP/40800", "UDP/5101") are always refinable
        if (classification.Length > 4 &&
            (classification.StartsWith("TCP/", StringComparison.Ordinal) ||
             classification.StartsWith("UDP/", StringComparison.Ordinal)))
        {
            return int.TryParse(classification.AsSpan(4), out _);
        }
        return false;
    }

    /// <summary>
    /// Refine application name using ASN data (as_name + as_domain from IPinfo Lite).
    /// Only refines generic HTTPS/HTTP/QUIC traffic into specific services.
    /// </summary>
    public static string RefineByAsn(string current, string? asName, string? asDomain)
    {
        // Only refine generic or ambiguous classifications
        if (!IsRefinable(current)) return current;

        // Try AS domain exact match first (most precise)
        if (asDomain != null && _asDomains.TryGetValue(asDomain, out var byDomain))
            return byDomain;

        // Fall back to AS name substring match
        if (asName != null)
        {
            var org = asName.ToUpperInvariant();
            foreach (var (keyword, app) in _asNameKeywords)
            {
                if (org.Contains(keyword))
                    return app;
            }
        }

        return current;
    }

    /// <summary>
    /// Further refine using the resolved destination domain / reverse DNS hostname.
    /// Call after RefineByAsn — catches cases where ASN is a CDN but domain reveals the service.
    /// Also applies ASN-scoped hostname keyword rules first (e.g. whatsapp-*.facebook.com → WhatsApp).
    /// When the hostname is a CDN wrapper (e.g. video.twimg.com.cdn.cloudflare.net), the embedded
    /// origin domain is extracted and matched as well.
    /// </summary>
    public static string RefineByDomain(string current, string? dstDomain, string? asDomain = null)
    {
        if (dstDomain == null) return current;

        // Only refine if current classification is in the refinable set
        if (!IsRefinable(current)) return current;

        var d = dstDomain.ToLowerInvariant();

        // Hostname keyword check — highest priority
        var byKeyword = MatchHostnameKeywords(d, asDomain);
        if (byKeyword != null) return byKeyword;

        // Try matching the full hostname first
        var result = MatchDomainPatterns(d);
        if (result != null) return result;

        // If the hostname is a CDN wrapper, extract the embedded origin domain and try again.
        // CDN patterns: *.cdn.cloudflare.net, *.map.fastly.net, *.edgekey.net, *.akamaized.net, etc.
        var origin = ExtractCdnOriginDomain(d);
        if (origin != null)
        {
            byKeyword = MatchHostnameKeywords(origin, asDomain);
            if (byKeyword != null) return byKeyword;

            result = MatchDomainPatterns(origin);
            if (result != null) return result;

            // The origin has its TLD stripped by the CDN (e.g. "media.amazon"), so match on the brand label.
            result = MatchOriginBrandLabel(origin);
            if (result != null) return result;
        }

        return current;
    }

    /// <summary>
    /// Apply hostname keyword rules. A rule fires when the hostname contains the keyword AND either
    /// the AS domain is one of the rule's asDomains, or the hostname sits under one of its hostDomains.
    /// The hostDomains variant catches ISP-hosted caches where the ASN belongs to the ISP, not the service
    /// (e.g. instagram.fbre2-2.fna.fbcdn.net announced by an ISP AS).
    /// </summary>
    private static string? MatchHostnameKeywords(string hostname, string? asDomain)
    {
        foreach (var (keyword, app, asDomains, hostDomains) in _hostnameKeywords)
        {
            if (!hostname.Contains(keyword, StringComparison.Ordinal)) continue;

            if (asDomain != null && asDomains.Contains(asDomain))
                return app;

            foreach (var hostDomain in hostDomains)
            {
                if (MatchesDomain(hostname, hostDomain))
                    return app;
            }
        }
        return null;
    }

    /// <summary>
    /// Try matching a hostname against all loaded domain patterns.
    /// The longest matching fragment wins so that specific patterns (e.g. "threads.instagram.com")
    /// beat broader ones (e.g. "instagram.com") regardless of declaration order.
    /// Returns the matched application name, or null if no match.
    /// </summary>
    private static string? MatchDomainPatterns(string hostname)
    {
        string? best = null;
        var bestLength = 0;
        foreach (var (app, fragments) in _domainPatterns)
        {
            foreach (var fragment in fragments)
            {
                if (fragment.Length > bestLength && MatchesDomain(hostname, fragment))
                {
                    best = app;
                    bestLength = fragment.Length;
                }
            }
        }
        return best;
    }

    /// <summary>
    /// Match a CDN-embedded origin domain (TLD already consumed by the CDN suffix) against the
    /// brand part of known domain patterns. E.g. origin "media.amazon" matches pattern "amazon.com"
    /// and "bytedance" matches "bytedance.com".
    /// </summary>
    private static string? MatchOriginBrandLabel(string origin)
    {
        string? best = null;
        var bestLength = 0;
        foreach (var (app, fragments) in _domainPatterns)
        {
            foreach (var fragment in fragments)
            {
                if (fragment.Length == 0 || fragment[0] == '*') continue;
                var dot = fragment.LastIndexOf('.');
                if (dot <= 0) continue;

                var brand = fragment[..dot];
                if (brand.Length < MinOriginLabelLength || brand.Length <= bestLength) continue;

                if (origin.Equals(brand, StringComparison.Ordinal) ||
                    (origin.Length > brand.Length &&
                     origin[origin.Length - brand.Length - 1] == '.' &&
                     origin.EndsWith(brand, StringComparison.Ordinal)))
                {
                    best = app;
                    bestLength = brand.Length;
                }
            }
        }
        return best;
    }

    /// <summary>
    /// CDN wrappers embed the origin domain before the CDN suffix.
    /// E.g. "video.twimg.com.cdn.cloudflare.net" → "video.twimg.com"
    ///      "dualstack.twimg.twitter.map.fastly.net" → "dualstack.twimg.twitter"
    ///      "res-8.public.onecdn.static.microsoft.cdn.cloudflare.net" → "res-8.public.onecdn.static.microsoft"
    /// Returns null if the hostname is not a recognized CDN wrapper.
    /// </summary>
    private static string? ExtractCdnOriginDomain(string hostname)
    {
        foreach (var suffix in _cdnSuffixes)
        {
            if (hostname.EndsWith(suffix, StringComparison.Ordinal) && hostname.Length > suffix.Length)
            {
                return hostname[..^suffix.Length];
            }
        }

        return null;
    }

    /// <summary>
    /// Domain match: if <paramref name="pattern"/> starts with '*', do a substring/contains match.
    /// Otherwise do a suffix match — returns true if <paramref name="hostname"/> equals <paramref name="pattern"/>
    /// or ends with "." + <paramref name="pattern"/>.
    /// E.g. pattern "t.co" matches "t.co" and "foo.t.co" but NOT "reddit.com".
    /// E.g. pattern "*speedtest." matches "speedtest.wol.example.de".
    /// </summary>
    private static bool MatchesDomain(string hostname, string pattern)
    {
        if (pattern.Length > 0 && pattern[0] == '*')
        {
            var fragment = pattern.AsSpan(1);
            return hostname.AsSpan().Contains(fragment, StringComparison.Ordinal);
        }

        if (hostname.Length == pattern.Length)
            return hostname.Equals(pattern, StringComparison.Ordinal);
        if (hostname.Length > pattern.Length)
            return hostname[hostname.Length - pattern.Length - 1] == '.' &&
                   hostname.EndsWith(pattern, StringComparison.Ordinal);
        return false;
    }
}
