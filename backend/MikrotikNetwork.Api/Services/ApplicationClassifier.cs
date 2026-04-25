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
    private static List<(string Keyword, string App, HashSet<string> AsDomains)> _hostnameKeywords = [];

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
            var list = new List<(string Keyword, string App, HashSet<string> AsDomains)>();
            foreach (var rule in hkRules.EnumerateArray())
            {
                var keyword = rule.GetProperty("keyword").GetString()!.ToLowerInvariant();
                var app = rule.GetProperty("app").GetString()!;
                var domains = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                foreach (var d in rule.GetProperty("asDomains").EnumerateArray())
                    domains.Add(d.GetString()!);
                list.Add((keyword, app, domains));
            }
            _hostnameKeywords = list;
        }

        Console.WriteLine($"[ApplicationClassifier] Loaded {_asDomains.Count} AS domains, " +
                          $"{_asNameKeywords.Count} AS name keywords, {_domainPatterns.Count} domain patterns, " +
                          $"{_hostnameKeywords.Count} hostname keyword rules");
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

    private static string? ClassifyByPort(string proto, int port)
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
            >= 5900 and <= 5909 => "VNC",

            // File Transfer
            21 or 20 => "FTP",
            69 => "TFTP",
            115 => "SFTP",
            873 => "rsync",
            2049 => "NFS",
            445 => "SMB / CIFS",
            137 or 138 or 139 => "NetBIOS / SMB",

            // Email
            25 or 465 or 587 => "Email (SMTP)",
            110 or 995 => "Email (POP3)",
            143 or 993 => "Email (IMAP)",

            // VPN
            1194 => "OpenVPN",
            500 or 4500 => "IPSec VPN",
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
            389 or 636 => "LDAP",
            88 => "Kerberos",
            749 => "Kerberos Admin",

            // Printing
            631 => "IPP (Printing)",
            9100 => "RAW Print",

            // Voice / Chat (guarded patterns first)
            3478 when proto == "UDP" => "STUN / TURN",
            >= 50000 and <= 50100 when proto == "UDP" => "TeamSpeak (Voice)",
            >= 16384 and <= 16487 when proto == "UDP" => "RTP (VoIP)",

            // Gaming
            >= 3478 and <= 3480 => "Battle.net",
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

            // Monitoring
            9090 => "Prometheus",
            3000 => "Grafana",
            8086 => "InfluxDB",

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
    /// </summary>
    public static string RefineByDomain(string current, string? dstDomain, string? asDomain = null)
    {
        if (dstDomain == null) return current;

        // Only refine if current classification is in the refinable set
        if (!IsRefinable(current)) return current;

        var d = dstDomain.ToLowerInvariant();

        // ASN-scoped hostname keyword check — highest priority
        if (asDomain != null)
        {
            foreach (var (keyword, app, asDomains) in _hostnameKeywords)
            {
                if (d.Contains(keyword) && asDomains.Contains(asDomain))
                    return app;
            }
        }

        foreach (var (app, fragments) in _domainPatterns)
        {
            foreach (var fragment in fragments)
            {
                if (MatchesDomain(d, fragment))
                    return app;
            }
        }

        return current;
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
