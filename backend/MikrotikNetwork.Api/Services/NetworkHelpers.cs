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
}
