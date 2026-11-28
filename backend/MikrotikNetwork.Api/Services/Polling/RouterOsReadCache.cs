using System.Collections.Concurrent;

namespace MikrotikNetwork.Api.Services.Polling;

/// <summary>
/// How long a RouterOS read may be answered from memory. The poll cycle runs every few seconds,
/// but most of what it reads is configuration that changes far less often; re-reading it every
/// cycle only costs the router round trips.
/// </summary>
public static class RouterOsReadAge
{
    /// <summary>Tables that move on their own but don't need per-poll freshness: MAC table, LLDP/MNDP neighbors.</summary>
    public static readonly TimeSpan Dynamic = TimeSpan.FromSeconds(30);

    /// <summary>Configuration: interfaces, addresses, routes, VLANs, bridge ports, interface lists, DHCP client.</summary>
    public static readonly TimeSpan Config = TimeSpan.FromMinutes(5);

    /// <summary>Hardware facts (routerboard model/serial) — re-read only on a new connection, e.g. after a reboot.</summary>
    public static readonly TimeSpan Connection = TimeSpan.MaxValue;
}

/// <summary>
/// Remembers RouterOS read results for a caller-chosen age. Belongs to one API connection, so a
/// reconnect (router reboot, credentials changed) starts empty and re-reads everything.
/// Failed reads are never cached.
/// </summary>
public sealed class RouterOsReadCache(TimeProvider? timeProvider = null)
{
    private readonly TimeProvider _time = timeProvider ?? TimeProvider.System;
    private readonly ConcurrentDictionary<string, (DateTimeOffset FetchedAt, List<Dictionary<string, string>> Rows)> _entries =
        new(StringComparer.Ordinal);

    public async Task<List<Dictionary<string, string>>> GetOrFetchAsync(
        string key, TimeSpan maxAge, Func<Task<List<Dictionary<string, string>>>> fetch)
    {
        var now = _time.GetUtcNow();
        if (_entries.TryGetValue(key, out var entry) && now - entry.FetchedAt < maxAge)
            return entry.Rows;

        var rows = await fetch();
        _entries[key] = (now, rows);
        return rows;
    }

    /// <summary>Forget everything, so the next poll re-reads the router (device edited, user pressed refresh).</summary>
    public void Clear() => _entries.Clear();
}
