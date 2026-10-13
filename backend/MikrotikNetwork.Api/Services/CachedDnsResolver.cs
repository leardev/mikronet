using System.Collections.Concurrent;
using System.Net;
using System.Net.Sockets;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Forward lookups with a short in-process cache. .NET does not cache DNS on Linux, so anything
/// that runs every few seconds — latency probes, UniFi polling over short-lived connections —
/// resolved the same name tens of thousands of times a day. Those lookups land in the router's
/// DNS log as this server's own traffic and drown out what real clients resolve.
/// <para>
/// The system resolver does not expose record TTLs, so every answer lives for the fixed
/// <see cref="Ttl"/>. Only a handful of hostnames (UniFi controller, latency targets) go through
/// here, so expired entries are simply overwritten on the next lookup rather than swept.
/// </para>
/// </summary>
public static class CachedDnsResolver
{
    /// <summary>Short enough that a changed record is picked up within minutes.</summary>
    public static readonly TimeSpan Ttl = TimeSpan.FromMinutes(5);

    private static readonly ConcurrentDictionary<string, (IPAddress[] Addresses, DateTime Expires)> Cache =
        new(StringComparer.OrdinalIgnoreCase);

    /// <summary>Resolves <paramref name="host"/>, reusing a cached answer younger than <see cref="Ttl"/>. IP literals pass straight through.</summary>
    /// <param name="lookup">Replaces the system resolver (tests).</param>
    /// <param name="time">Replaces the clock (tests).</param>
    public static async Task<IPAddress[]> ResolveAsync(
        string host,
        CancellationToken ct = default,
        Func<string, CancellationToken, Task<IPAddress[]>>? lookup = null,
        TimeProvider? time = null)
    {
        if (IPAddress.TryParse(host, out var literal)) return [literal];

        var now = (time ?? TimeProvider.System).GetUtcNow().UtcDateTime;
        // Copies out, so a caller that reorders or edits its array cannot corrupt the shared entry
        if (Cache.TryGetValue(host, out var hit) && hit.Expires > now) return [.. hit.Addresses];

        var addresses = await (lookup ?? Dns.GetHostAddressesAsync)(host, ct);
        // Failures and empty answers are not cached, so a recovering resolver is used immediately.
        // Two callers missing at the same moment both resolve; the second write just wins.
        if (addresses.Length > 0) Cache[host] = ([.. addresses], now + Ttl);
        return addresses;
    }

    /// <summary>
    /// <see cref="SocketsHttpHandler.ConnectCallback"/> that resolves through the cache, then tries
    /// each address in order the way the default connect logic does.
    /// </summary>
    public static async ValueTask<Stream> ConnectAsync(SocketsHttpConnectionContext context, CancellationToken ct)
    {
        var endpoint = context.DnsEndPoint;
        var addresses = await ResolveAsync(endpoint.Host, ct);
        if (addresses.Length == 0) throw new SocketException((int)SocketError.HostNotFound);

        Exception? last = null;
        foreach (var address in addresses)
        {
            var socket = new Socket(address.AddressFamily, SocketType.Stream, ProtocolType.Tcp) { NoDelay = true };
            try
            {
                await socket.ConnectAsync(new IPEndPoint(address, endpoint.Port), ct);
                return new NetworkStream(socket, ownsSocket: true);
            }
            // Next address on a refused/unreachable connect; a cancelled request stops the loop
            catch (Exception ex) when ((ex is SocketException || ex is OperationCanceledException) && !ct.IsCancellationRequested)
            {
                socket.Dispose();
                last = ex;
            }
            catch
            {
                socket.Dispose();
                throw;
            }
        }
        throw last ?? new SocketException((int)SocketError.HostUnreachable);
    }
}
