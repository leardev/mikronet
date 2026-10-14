using System.Net;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;

namespace MikrotikNetwork.Api.Services;

/// <summary>A client as the rest of the app labels it.</summary>
public sealed record ClientIdentity(long Id, string Mac, string Name, string Icon, bool HasName);

/// <summary>What the directory needs from a Clients row.</summary>
public sealed record ClientDirectoryRow(
    long Id, string MacAddress, string? IpAddress, string? Ipv6Address, string? LinkLocalIpv6,
    string? DisplayName, string? Hostname, string Icon, bool IsConnected, DateTime LastSeenAt);

/// <summary>
/// One immutable MAC/IP → client index. A client is a MAC: its IPv4, IPv6 and link-local
/// addresses all resolve to the same record and therefore the same name.
/// </summary>
public sealed class ClientDirectorySnapshot
{
    public static readonly ClientDirectorySnapshot Empty = Build([]);

    private readonly Dictionary<string, ClientIdentity> _byMac;
    private readonly Dictionary<string, ClientIdentity> _byIp;

    private ClientDirectorySnapshot(Dictionary<string, ClientIdentity> byMac, Dictionary<string, ClientIdentity> byIp)
    {
        _byMac = byMac;
        _byIp = byIp;
    }

    /// <summary>Every address with the client that owns it.</summary>
    public IEnumerable<KeyValuePair<string, ClientIdentity>> Addresses => _byIp;

    public ClientIdentity? FindMac(string? mac) =>
        mac != null && _byMac.TryGetValue(mac, out var c) ? c : null;

    public ClientIdentity? FindIp(string? ip)
    {
        if (string.IsNullOrEmpty(ip)) return null;
        if (_byIp.TryGetValue(ip, out var c)) return c;
        // IPv6 has many spellings of one address
        return ip.Contains(':') && Normalize(ip) is { } n && n != ip && _byIp.TryGetValue(n, out c) ? c : null;
    }

    /// <summary>By MAC when the caller has one (a MAC never lies about the device), else by address.</summary>
    public ClientIdentity? Resolve(string? macOrKey, string? ip) =>
        FindMac(macOrKey) ?? FindIp(macOrKey) ?? FindIp(ip);

    /// <summary>
    /// Records keep the addresses they had when last seen, so after DHCP hands an address to
    /// another MAC (a laptop moving to a docking station) two records claim it. The live owner
    /// wins: real MACs before the poller's IP-derived placeholders, connected before offline,
    /// then the most recently seen.
    /// </summary>
    public static ClientDirectorySnapshot Build(IEnumerable<ClientDirectoryRow> rows)
    {
        var byMac = new Dictionary<string, ClientIdentity>(StringComparer.OrdinalIgnoreCase);
        var byIp = new Dictionary<string, ClientIdentity>(StringComparer.OrdinalIgnoreCase);
        var ordered = rows
            .OrderBy(r => IsPlaceholderMac(r.MacAddress))
            .ThenByDescending(r => r.IsConnected)
            .ThenByDescending(r => r.LastSeenAt);
        foreach (var r in ordered)
        {
            var mac = r.MacAddress.ToUpperInvariant();
            var name = r.DisplayName ?? r.Hostname;
            var identity = new ClientIdentity(r.Id, mac, name ?? mac, r.Icon, name != null);
            byMac.TryAdd(mac, identity);
            Claim(byIp, r.IpAddress, identity);
            Claim(byIp, r.LinkLocalIpv6, identity);
            if (r.Ipv6Address != null)
                foreach (var ip6 in r.Ipv6Address.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
                    Claim(byIp, ip6, identity);
        }
        return new ClientDirectorySnapshot(byMac, byIp);
    }

    private static void Claim(Dictionary<string, ClientIdentity> byIp, string? ip, ClientIdentity identity)
    {
        if (string.IsNullOrWhiteSpace(ip)) return;
        byIp.TryAdd(Normalize(ip) ?? ip.Trim(), identity);
    }

    private static string? Normalize(string ip)
    {
        var text = ip.Trim();
        var zone = text.IndexOf('%');
        if (zone >= 0) text = text[..zone];
        return IPAddress.TryParse(text, out var addr)
            ? (addr.IsIPv4MappedToIPv6 ? addr.MapToIPv4() : addr).ToString()
            : null;
    }

    /// <summary>MACs the poller invents for IP-only clients ("02:00:…", "02:01:…") and MAC-less routers ("02:FF:…").</summary>
    public static bool IsPlaceholderMac(string mac) =>
        mac.StartsWith("02:00:", StringComparison.OrdinalIgnoreCase)
        || mac.StartsWith("02:01:", StringComparison.OrdinalIgnoreCase)
        || mac.StartsWith("02:FF:", StringComparison.OrdinalIgnoreCase);
}

/// <summary>
/// Shared, cached client index for every page and service that turns a MAC or IP into a name.
/// Rebuilt on demand at most every few seconds, and immediately after a rename, so a new name
/// shows everywhere at once instead of each page reading the whole Clients table per request.
/// </summary>
public sealed class ClientDirectory
{
    private static readonly TimeSpan MaxAge = TimeSpan.FromSeconds(10);

    private readonly Func<CancellationToken, Task<List<ClientDirectoryRow>>> _load;
    private readonly ILogger _logger;

    public ClientDirectory(IServiceScopeFactory scopeFactory, ILogger<ClientDirectory> logger)
    {
        _logger = logger;
        _load = async ct =>
        {
            using var scope = scopeFactory.CreateScope();
            return await Query(scope.ServiceProvider.GetRequiredService<AppDbContext>(), ct);
        };
    }

    private ClientDirectory(AppDbContext db)
    {
        _logger = Microsoft.Extensions.Logging.Abstractions.NullLogger.Instance;
        _load = ct => Query(db, ct);
    }

    /// <summary>A directory over one context, always current — for tests and one-off tools.</summary>
    public static ClientDirectory For(AppDbContext db) => new(db);

    private static Task<List<ClientDirectoryRow>> Query(AppDbContext db, CancellationToken ct) =>
        db.Clients.AsNoTracking()
            .Select(c => new ClientDirectoryRow(c.Id, c.MacAddress, c.IpAddress, c.Ipv6Address, c.LinkLocalIpv6,
                c.DisplayName, c.Hostname, c.Icon, c.IsConnected, c.LastSeenAt))
            .ToListAsync(ct);

    private readonly SemaphoreSlim _refreshGate = new(1, 1);
    private volatile ClientDirectorySnapshot _current = ClientDirectorySnapshot.Empty;
    private long _builtAtTicks;
    private volatile bool _invalidated = true;

    /// <summary>The last built index without waiting; may be up to a few seconds old.</summary>
    public ClientDirectorySnapshot Current => _current;

    /// <summary>Call after changing client names or deleting clients.</summary>
    public void Invalidate() => _invalidated = true;

    public async ValueTask<ClientDirectorySnapshot> GetAsync(CancellationToken ct = default)
    {
        if (!IsStale()) return _current;
        await _refreshGate.WaitAsync(ct);
        try
        {
            // Another caller may have rebuilt it while this one waited
            if (!IsStale()) return _current;
            _invalidated = false;
            _current = ClientDirectorySnapshot.Build(await _load(ct));
            Interlocked.Exchange(ref _builtAtTicks, DateTime.UtcNow.Ticks);
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            // Keep serving the previous index rather than failing the request; retry after MaxAge
            _logger.LogWarning(ex, "Client directory refresh failed");
            Interlocked.Exchange(ref _builtAtTicks, DateTime.UtcNow.Ticks);
        }
        finally
        {
            _refreshGate.Release();
        }
        return _current;
    }

    private bool IsStale() =>
        _invalidated || DateTime.UtcNow.Ticks - Interlocked.Read(ref _builtAtTicks) > MaxAge.Ticks;
}
