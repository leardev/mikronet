using System.Net;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Classifies network traffic into application categories based on
/// destination port, protocol, and known IP ranges / SNI patterns.
/// </summary>
public static class ApplicationClassifier
{
    /// <summary>
    /// Classify a connection into a human-readable application name.
    /// </summary>
    public static string Classify(string protocol, int? dstPort, string? dstIp)
    {
        if (dstPort is null) return "Unknown";

        var port = dstPort.Value;
        var proto = protocol.ToUpperInvariant();

        // Well-known ports first
        var byPort = ClassifyByPort(proto, port);
        if (byPort != null) return byPort;

        // IP-range based classification
        if (dstIp != null)
        {
            var byIp = ClassifyByIp(dstIp);
            if (byIp != null) return byIp;
        }

        // Fallback — high ports
        if (port >= 1024)
            return $"{proto}/{port}";

        return "Other";
    }

    private static string? ClassifyByPort(string proto, int port)
    {
        return port switch
        {
            80 => "HTTP",
            443 => "HTTPS",
            8443 => "HTTPS (Alt)",
            53 => "DNS",
            853 => "DNS over TLS",
            5353 => "mDNS",
            22 => "SSH",
            23 => "Telnet",
            21 or 20 => "FTP",
            25 or 465 or 587 => "Email (SMTP)",
            110 or 995 => "Email (POP3)",
            143 or 993 => "Email (IMAP)",
            3389 => "RDP",
            >= 5900 and <= 5909 => "VNC",

            // VPN
            1194 => "OpenVPN",
            500 or 4500 => "IPSec VPN",
            1701 => "L2TP VPN",
            1723 => "PPTP VPN",
            51820 => "WireGuard",

            // Gaming
            >= 3478 and <= 3480 => "Battle.net",           // Blizzard
            1119 or 1120 => "Battle.net",           // Blizzard classic
            >= 27015 and <= 27030 => "Steam",                // Steam game servers
            >= 27036 and <= 27037 => "Steam",                // Steam local
            4380 => "Steam",
            6672 or 14242 or 14243 => "Epic Games",
            9339 or 9345 => "Supercell",
            5222 or 5223 => "XMPP / Game Chat",
            3074 => "Xbox Live",
            >= 3658 and <= 3659 => "PlayStation Network",

            // Voice / Chat
            9987 => "TeamSpeak",
            >= 50000 and <= 50100 when proto == "UDP" => "TeamSpeak (Voice)",
            // Discord uses 443 (caught above) + UDP 50000-65535
            // Mumble
            64738 => "Mumble",

            // Streaming
            1935 => "RTMP (Streaming)",
            554 => "RTSP (Streaming)",
            8554 => "RTSP (Alt)",

            // NTP / SNMP / Syslog
            123 => "NTP",
            161 or 162 => "SNMP",
            514 => "Syslog",

            // DHCP
            67 or 68 => "DHCP",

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
    /// Refine application name when we know the destination IP resolves to a known service.
    /// Call this with the geo/ASN info if available.
    /// </summary>
    public static string RefineByAsn(string current, string? asOrg)
    {
        if (asOrg == null) return current;

        // Only refine generic HTTPS/HTTP
        if (current is not ("HTTPS" or "HTTP" or "HTTPS (Alt)")) return current;

        var org = asOrg.ToUpperInvariant();

        if (org.Contains("NETFLIX")) return "Netflix";
        if (org.Contains("GOOGLE") || org.Contains("YOUTUBE")) return "YouTube / Google";
        if (org.Contains("FACEBOOK") || org.Contains("META")) return "Facebook / Meta";
        if (org.Contains("AMAZON") || org.Contains("AWS") || org.Contains("CLOUDFRONT")) return "Amazon / AWS";
        if (org.Contains("MICROSOFT") || org.Contains("AZURE")) return "Microsoft / Azure";
        if (org.Contains("APPLE")) return "Apple";
        if (org.Contains("CLOUDFLARE")) return "Cloudflare";
        if (org.Contains("AKAMAI")) return "Akamai CDN";
        if (org.Contains("FASTLY")) return "Fastly CDN";
        if (org.Contains("TWITCH")) return "Twitch";
        if (org.Contains("DISCORD")) return "Discord";
        if (org.Contains("VALVE") || org.Contains("STEAM")) return "Steam";
        if (org.Contains("BLIZZARD") || org.Contains("ACTIVISION")) return "Battle.net";
        if (org.Contains("RIOT")) return "Riot Games";
        if (org.Contains("EPIC GAMES")) return "Epic Games";
        if (org.Contains("SPOTIFY")) return "Spotify";
        if (org.Contains("TWITTER") || org.Contains("X CORP")) return "X / Twitter";
        if (org.Contains("TELEGRAM")) return "Telegram";
        if (org.Contains("WHATSAPP")) return "WhatsApp";
        if (org.Contains("ZOOM")) return "Zoom";
        if (org.Contains("DROPBOX")) return "Dropbox";

        return current;
    }
}
