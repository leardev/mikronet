using System.Collections.Concurrent;

namespace MikrotikNetwork.Api.Services.Polling;

/// <summary>
/// Decides when to dump the router's DNS cache, which names flows by their peer address. The cache
/// can hold thousands of entries, so it is no longer read on every poll — only when the connection
/// table shows a peer that has no name yet (so a new destination is still named in the poll that
/// first sees it, exactly as before), and otherwise once per <see cref="RefreshInterval"/>.
/// A peer that stays nameless after a dump (direct-IP traffic, LAN peers) doesn't trigger another
/// one until <see cref="RecheckAfter"/>, or such peers would force a dump on every poll.
/// </summary>
public sealed class DnsCacheSchedule
{
    public static readonly TimeSpan RefreshInterval = TimeSpan.FromSeconds(60);
    public static readonly TimeSpan RecheckAfter = TimeSpan.FromMinutes(10);
    private const int MaxRememberedMisses = 50_000;

    private readonly ConcurrentDictionary<Guid, DateTime> _lastDump = new();
    private readonly ConcurrentDictionary<string, DateTime> _checkedMisses = new(StringComparer.OrdinalIgnoreCase);

    /// <summary>
    /// True when the DNS cache should be dumped now; the dump is then recorded as done, along with
    /// every unnamed peer it is expected to cover.
    /// </summary>
    public bool ShouldDump(Guid deviceId, DateTime now, IEnumerable<string> peerIps, Func<string, bool> isNamed)
    {
        var due = !_lastDump.TryGetValue(deviceId, out var last) || now - last >= RefreshInterval;

        var newMisses = new List<string>();
        foreach (var ip in peerIps)
        {
            if (isNamed(ip)) continue;
            if (_checkedMisses.TryGetValue(ip, out var checkedAt) && now - checkedAt < RecheckAfter) continue;
            newMisses.Add(ip);
        }

        if (!due && newMisses.Count == 0) return false;

        _lastDump[deviceId] = now;
        foreach (var ip in newMisses) _checkedMisses[ip] = now;
        if (_checkedMisses.Count > MaxRememberedMisses) PruneMisses(now);
        return true;
    }

    /// <summary>Drops state for devices that were deleted.</summary>
    public void RetainDevices(IReadOnlySet<Guid> knownDeviceIds)
    {
        foreach (var id in _lastDump.Keys)
            if (!knownDeviceIds.Contains(id)) _lastDump.TryRemove(id, out _);
    }

    private void PruneMisses(DateTime now)
    {
        foreach (var (ip, checkedAt) in _checkedMisses)
            if (now - checkedAt >= RecheckAfter) _checkedMisses.TryRemove(ip, out _);
    }
}
