using System.Buffers.Binary;
using System.Net;

namespace MikrotikNetwork.Api.Services.Ids;

/// <summary>
/// Immutable set of IPv4/IPv6 ranges with binary-search lookup. IPv4 is stored IPv4-mapped so
/// both families share one sorted array.
/// </summary>
public sealed class IpRangeSet
{
    private readonly UInt128[] _starts;
    private readonly UInt128[] _ends;

    public static readonly IpRangeSet Empty = new([]);

    /// <summary>Number of merged ranges.</summary>
    public int Count => _starts.Length;

    private IpRangeSet(List<(UInt128 Start, UInt128 End)> ranges)
    {
        ranges.Sort((a, b) => a.Start.CompareTo(b.Start));
        var starts = new List<UInt128>(ranges.Count);
        var ends = new List<UInt128>(ranges.Count);
        foreach (var (start, end) in ranges)
        {
            // Overlapping or adjacent ranges are merged so a lookup only has to check one neighbour
            if (ends.Count > 0 && (start <= ends[^1] || (ends[^1] != UInt128.MaxValue && start == ends[^1] + 1)))
            {
                if (end > ends[^1]) ends[^1] = end;
                continue;
            }
            starts.Add(start);
            ends.Add(end);
        }
        _starts = [.. starts];
        _ends = [.. ends];
    }

    public bool Contains(string ip) => IPAddress.TryParse(ip, out var addr) && Contains(addr);

    public bool Contains(IPAddress ip)
    {
        if (_starts.Length == 0) return false;
        var value = ToUInt128(ip);
        var idx = Array.BinarySearch(_starts, value);
        if (idx >= 0) return true;
        idx = ~idx - 1;
        return idx >= 0 && value <= _ends[idx];
    }

    public static UInt128 ToUInt128(IPAddress ip)
    {
        Span<byte> buf = stackalloc byte[16];
        buf.Clear();
        if (ip.AddressFamily == System.Net.Sockets.AddressFamily.InterNetwork)
        {
            // IPv4-mapped (::ffff:a.b.c.d) without the MapToIPv6()/GetAddressBytes() allocations
            buf[10] = buf[11] = 0xFF;
            ip.TryWriteBytes(buf[12..], out _);
        }
        else
        {
            ip.TryWriteBytes(buf, out _);
        }
        return BinaryPrimitives.ReadUInt128BigEndian(buf);
    }

    /// <summary>
    /// Parses "1.2.3.4", "1.2.3.0/24", "2001:db8::1" or "2001:db8::/32". Ranges whose network
    /// address is not public are rejected: aggregated lists such as FireHOL level1 include the
    /// RFC 1918 and multicast blocks, which would otherwise flag every LAN flow.
    /// </summary>
    public static bool TryParsePublicRange(string text, out UInt128 start, out UInt128 end)
    {
        start = end = default;
        var slash = text.IndexOf('/');
        var addrPart = slash >= 0 ? text[..slash] : text;
        if (!IPAddress.TryParse(addrPart, out var addr)) return false;
        if (!NetworkHelpers.IsPublicIp(addr)) return false;

        var isV4 = addr.AddressFamily == System.Net.Sockets.AddressFamily.InterNetwork;
        var maxPrefix = isV4 ? 32 : 128;
        var prefix = maxPrefix;
        if (slash >= 0 && (!int.TryParse(text[(slash + 1)..], out prefix) || prefix < 0 || prefix > maxPrefix))
            return false;

        // Refuse absurdly wide entries — a /0../7 in a blocklist is a parsing accident, not intel
        if (prefix < (isV4 ? 8 : 16)) return false;

        var hostBits = (isV4 ? 32 - prefix : 128 - prefix);
        var mask = hostBits == 0 ? UInt128.Zero : (UInt128.One << hostBits) - 1;
        var value = ToUInt128(addr);
        start = value & ~mask;
        end = start | mask;
        return true;
    }

    public sealed class Builder
    {
        private readonly List<(UInt128, UInt128)> _ranges = [];

        public int Count => _ranges.Count;

        public bool Add(string text)
        {
            if (!TryParsePublicRange(text.Trim(), out var start, out var end)) return false;
            _ranges.Add((start, end));
            return true;
        }

        public IpRangeSet Build() => new(_ranges);
    }
}
