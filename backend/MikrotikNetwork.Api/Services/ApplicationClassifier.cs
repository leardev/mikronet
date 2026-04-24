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

        Console.WriteLine($"[ApplicationClassifier] Loaded {_asDomains.Count} AS domains, " +
                          $"{_asNameKeywords.Count} AS name keywords, {_domainPatterns.Count} domain patterns");
    }

    /// <summary>
    /// Classify a connection into a human-readable application name.
    /// </summary>
    public static string Classify(string protocol, int? dstPort, string? dstIp)
    {
        var proto = protocol.ToUpperInvariant();

        // IP-range based classification first (works regardless of port)
        if (dstIp != null)
        {
            var byIp = ClassifyByIp(dstIp);
            if (byIp != null) return byIp;
        }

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
            5353 => "mDNS",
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

            _ => null
        };
    }

    private static string? ClassifyByIp(string ip)
    {
        if (!IPAddress.TryParse(ip, out var addr)) return null;

        // Known IP ranges (simplified — just check common ranges)
        var bytes = addr.GetAddressBytes();
        if (bytes.Length != 4) return null; // IPv6 skip for now

        // Discord voice uses specific ranges
        // 66.22.196.0/23 — Discord
        if (bytes[0] == 66 && bytes[1] == 22 && bytes[2] is >= 196 and <= 197) return "Discord";
        // 162.244.0.0/16 range — Discord media
        if (bytes[0] == 162 && bytes[1] == 244) return "Discord";

        // Netflix uses AWS + their own ranges (too broad to classify by IP alone)
        // Spotify
        if (bytes[0] == 35 && bytes[1] == 186) return "Spotify";

        return null;
    }

    /// <summary>
    /// Refine application name using ASN data (as_name + as_domain from IPinfo Lite).
    /// Only refines generic HTTPS/HTTP/QUIC traffic into specific services.
    /// </summary>
    public static string RefineByAsn(string current, string? asName, string? asDomain)
    {
        // Only refine generic web traffic
        if (current is not ("HTTPS" or "HTTP" or "HTTPS (Alt)" or "QUIC / HTTP3")) return current;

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
    /// </summary>
    public static string RefineByDomain(string current, string? dstDomain)
    {
        if (dstDomain == null) return current;

        // Only refine if current classification is in the refinable set
        if (!_refinableTags.Contains(current)) return current;

        var d = dstDomain.ToLowerInvariant();

        foreach (var (app, fragments) in _domainPatterns)
        {
            foreach (var fragment in fragments)
            {
                if (d.Contains(fragment))
                    return app;
            }
        }

        return current;
    }
}
