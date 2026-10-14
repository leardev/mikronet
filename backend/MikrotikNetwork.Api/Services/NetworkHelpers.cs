using System.Net;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Shared network utility methods used across polling services.
/// </summary>
public static class NetworkHelpers
{
    /// <summary>
    /// Returns true if the IP is a link-local address (169.254.x.x for IPv4, fe80::/10 for IPv6).
    /// </summary>
    public static bool IsLinkLocalIp(string ip)
    {
        if (!IPAddress.TryParse(ip, out var addr)) return false;
        var bytes = addr.GetAddressBytes();
        if (bytes.Length == 4) return bytes[0] == 169 && bytes[1] == 254;
        if (bytes.Length == 16) return bytes[0] == 0xFE && (bytes[1] & 0xC0) == 0x80;
        return false;
    }

    /// <summary>
    /// Returns true if the MAC address has the locally-administered bit set (bit 1 of first octet).
    /// These are software-generated MACs (VMs, containers, CNI/Kubernetes veth pairs) that should
    /// be excluded from ARP/client tables.
    /// </summary>
    public static bool IsLocallyAdministeredMac(string mac)
    {
        if (string.IsNullOrEmpty(mac) || mac.Length < 2) return false;
        var sep = mac.IndexOf(':') >= 0 ? ':' : '-';
        var firstOctet = mac[..mac.IndexOf(sep)] is var s && s.Length == 2
            ? Convert.ToByte(s, 16)
            : (byte)0;
        return (firstOctet & 0x02) != 0;
    }

    /// <summary>
    /// True for addresses routed on the public internet. Private, CGNAT, loopback, link-local,
    /// ULA and multicast ranges are all local. IPv6 counts only 2000::/3. Mirrors the frontend's
    /// isPublicIp so both sides agree on what "internet" means.
    /// </summary>
    public static bool IsPublicIp(string ip) => IPAddress.TryParse(ip, out var addr) && IsPublicIp(addr);

    public static bool IsPublicIp(IPAddress addr)
    {
        if (addr.IsIPv4MappedToIPv6) addr = addr.MapToIPv4();
        Span<byte> b = stackalloc byte[16];
        if (!addr.TryWriteBytes(b, out var length)) return false;
        if (length == 16) return (b[0] & 0xE0) == 0x20;
        if (length != 4) return false;
        return b[0] switch
        {
            0 or 10 or 127 => false,
            >= 224 => false,
            100 => b[1] < 64 || b[1] > 127,
            169 => b[1] != 254,
            172 => b[1] < 16 || b[1] > 31,
            192 => b[1] != 168,
            _ => true,
        };
    }
}
