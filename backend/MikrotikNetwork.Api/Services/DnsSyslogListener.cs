using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.RegularExpressions;
using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Listens on a UDP port for RouterOS DNS syslog entries and persists them to the database.
///
/// RouterOS configuration:
///   /system logging add topics=dns action=remote
///   /system logging action set remote remote=&lt;this-server&gt; remote-port=5353
///
/// The RouterOS syslog UDP payload (RFC 3164) looks like:
///   &lt;14&gt;Jan 15 14:23:45 router dns,info: query from 192.168.1.100: #12345 google.com. A
///
/// We parse any line that contains "query from &lt;ip&gt;: #&lt;id&gt; &lt;domain&gt;. &lt;type&gt;".
/// </summary>
public partial class DnsSyslogListener(
    IServiceScopeFactory scopeFactory,
    IConfiguration configuration,
    Ids.IdsService ids,
    ModuleSettings modules,
    ILogger<DnsSyslogListener> logger) : BackgroundService
{
    private const int DefaultPort = 5353;

    // Matches: "query from 192.168.1.1: #12345 google.com. A"
    // or:      "query from 2001:db8::1: #12345 example.com. AAAA"
    [GeneratedRegex(
        @"query from ([\d.a-fA-F:]+):\s+#\d+\s+([\w._-]+?)\.?\s+(\w{1,10})\s*$",
        RegexOptions.IgnoreCase | RegexOptions.Compiled)]
    private static partial Regex DnsQueryRegex();

    // Batch inserts to reduce DB round-trips under high query load
    private readonly List<DnsQuery> _batch = new(capacity: 200);
    private DateTime _lastFlush = DateTime.UtcNow;
    private static readonly TimeSpan FlushInterval = TimeSpan.FromSeconds(2);

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        int port = configuration.GetValue<int?>("Dns:SyslogPort") ?? DefaultPort;

        using var udp = new UdpClient(new IPEndPoint(IPAddress.Any, port));
        logger.LogInformation("DNS syslog listener started on UDP :{Port}", port);

        while (!stoppingToken.IsCancellationRequested)
        {
            try
            {
                // UdpClient.ReceiveAsync doesn't accept CancellationToken before .NET 7
                // Use the overload that accepts a token
                var result = await udp.ReceiveAsync(stoppingToken);
                var message = Encoding.UTF8.GetString(result.Buffer);
                ProcessMessage(message, result.RemoteEndPoint.Address);

                if (_batch.Count >= 100 || (DateTime.UtcNow - _lastFlush) > FlushInterval)
                    await FlushBatchAsync(stoppingToken);
            }
            catch (OperationCanceledException) { break; }
            catch (Exception ex)
            {
                logger.LogDebug(ex, "DNS syslog listener error");
            }
        }

        // Final flush on shutdown
        if (_batch.Count > 0)
            await FlushBatchAsync(CancellationToken.None);

        logger.LogInformation("DNS syslog listener stopped");
    }

    private void ProcessMessage(string message, IPAddress remoteIp)
    {
        var state = modules.Current;
        if (!state.Dns && !state.Security) return;

        var match = DnsQueryRegex().Match(message);
        if (!match.Success) return;

        var clientIp = match.Groups[1].Value;
        var domain = match.Groups[2].Value.TrimEnd('.').ToLowerInvariant();
        var queryType = match.Groups[3].Value.ToUpperInvariant();

        // Only record queries from local/private IPs.
        // Public IPs appearing here are upstream DNS servers whose replies RouterOS
        // incidentally logs with the "query from" prefix — not real local clients.
        if (!IPAddress.TryParse(clientIp, out var parsed) || !IsPrivateIp(parsed))
            return;

        // Ignore internal RouterOS PTR lookups for private ranges (noisy, not useful)
        if (domain.EndsWith(".in-addr.arpa", StringComparison.OrdinalIgnoreCase) ||
            domain.EndsWith(".ip6.arpa", StringComparison.OrdinalIgnoreCase))
            return;

        if (state.Dns)
            _batch.Add(new DnsQuery
            {
                Timestamp = DateTime.UtcNow,
                ClientIp = clientIp,
                Domain = domain,
                QueryType = queryType,
            });
        if (state.Security)
            ids.ObserveDnsQuery(clientIp, domain, queryType);

        logger.LogDebug("DNS: {Client} → {Domain} ({Type})", clientIp, domain, queryType);
    }

    private async Task FlushBatchAsync(CancellationToken ct)
    {
        if (_batch.Count == 0) return;
        var toInsert = _batch.ToList();
        _batch.Clear();
        _lastFlush = DateTime.UtcNow;

        try
        {
            using var scope = scopeFactory.CreateScope();
            var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
            db.DnsQueries.AddRange(toInsert);
            await db.SaveChangesAsync(ct);
            logger.LogDebug("DNS syslog: flushed {Count} queries to DB", toInsert.Count);
        }
        catch (Exception ex)
        {
            logger.LogWarning(ex, "Failed to flush DNS query batch ({Count} entries)", toInsert.Count);
        }
    }

    private static bool IsPrivateIp(IPAddress ip)
    {
        if (IPAddress.IsLoopback(ip)) return true;

        if (ip.AddressFamily == AddressFamily.InterNetworkV6)
            return ip.IsIPv6LinkLocal || ip.IsIPv6SiteLocal || ip.IsIPv6UniqueLocal;

        var b = ip.GetAddressBytes();
        return b[0] switch
        {
            10 => true,
            172 => b[1] >= 16 && b[1] <= 31,
            192 => b[1] == 168,
            169 => b[1] == 254, // link-local
            100 => b[1] >= 64 && b[1] <= 127, // CGNAT (RFC 6598)
            _ => false,
        };
    }
}
