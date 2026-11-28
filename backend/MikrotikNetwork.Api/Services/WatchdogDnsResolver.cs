using System.Collections.Concurrent;
using System.Net;
using DnsClient;
using DnsClient.Protocol;
// .NET 11 added System.Net.AddressRecord; the DNS answers here are DnsClient's
using AddressRecord = DnsClient.Protocol.AddressRecord;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Resolves A and AAAA records with real DNS queries instead of <c>getaddrinfo</c>.
/// <para>
/// The OS resolver only reports "host not found" and cannot say whether the name has no record of
/// that type or whether the query was simply lost, which made a dropped AAAA answer look like a
/// removed record. Querying the name server directly exposes the response code, so an empty answer
/// can be told apart from a failed lookup — see <see cref="DnsFamilyResult.Conclusive"/>.
/// </para>
/// </summary>
public class WatchdogDnsResolver(ILogger<WatchdogDnsResolver> logger)
{
    private const int Attempts = 3;
    private const int DefaultPort = 53;
    private static readonly TimeSpan RetryDelay = TimeSpan.FromMilliseconds(400);
    private static readonly TimeSpan QueryTimeout = TimeSpan.FromSeconds(4);

    private readonly ConcurrentDictionary<string, ILookupClient> _clients = new();

    /// <summary>
    /// Outcome of one record-type lookup. <paramref name="Conclusive"/> is true only when the name
    /// server actually answered (NoError or NXDomain), so an empty <paramref name="Addresses"/>
    /// list means "this name really has no such record". Timeouts, SERVFAIL and refusals are
    /// inconclusive and callers must not treat them as a record disappearing.
    /// </summary>
    public readonly record struct DnsFamilyResult(List<string> Addresses, bool Conclusive, string? Error);

    /// <summary>Combined A + AAAA outcome in the watchdog's canonical value form.</summary>
    public readonly record struct DnsProbeOutcome(bool Success, string? Value, string? Error);

    /// <summary>
    /// Merges both record types into one value. A lookup that never got an answer says nothing about
    /// the records, so the last known addresses of that family are carried over — without this a
    /// single dropped AAAA reply is reported as a removed record.
    /// </summary>
    public static DnsProbeOutcome Merge(string? previousValue, DnsFamilyResult v4, DnsFamilyResult v6)
    {
        if (!v4.Conclusive && !v6.Conclusive)
            return new DnsProbeOutcome(false, null, v4.Error ?? v6.Error ?? "No addresses returned");

        var previous = WatchdogValueDiff.ParseDns(previousValue);
        var a = v4.Conclusive ? v4.Addresses : PreviousAddresses(previous, "A");
        var aaaa = v6.Conclusive ? v6.Addresses : PreviousAddresses(previous, "AAAA");

        if (a.Count == 0 && aaaa.Count == 0)
        {
            var error = v4.Conclusive && v6.Conclusive
                ? "No A or AAAA records"
                : v4.Error ?? v6.Error ?? "No addresses returned";
            return new DnsProbeOutcome(false, null, error);
        }

        var parts = new List<string>();
        if (a.Count > 0) parts.Add($"A: {string.Join(", ", a)}");
        if (aaaa.Count > 0) parts.Add($"AAAA: {string.Join(", ", aaaa)}");

        return new DnsProbeOutcome(true, string.Join(" | ", parts), null);
    }

    private static List<string> PreviousAddresses(List<WatchdogValueDiff.DnsRecord> previous, string family) =>
        previous.Where(r => r.Family == family).Select(r => r.Address).ToList();

    public Task<DnsFamilyResult> QueryAAsync(string hostname, string? dnsServer, CancellationToken ct) =>
        QueryAsync(hostname, QueryType.A, dnsServer, ct);

    public Task<DnsFamilyResult> QueryAaaaAsync(string hostname, string? dnsServer, CancellationToken ct) =>
        QueryAsync(hostname, QueryType.AAAA, dnsServer, ct);

    private async Task<DnsFamilyResult> QueryAsync(string hostname, QueryType type, string? dnsServer, CancellationToken ct)
    {
        ILookupClient client;
        try
        {
            client = GetClient(dnsServer);
        }
        catch (Exception ex)
        {
            return new DnsFamilyResult([], false, $"DNS server '{dnsServer}' unusable: {ex.Message}");
        }

        string? lastError = null;

        for (var attempt = 0; attempt < Attempts; attempt++)
        {
            if (attempt > 0) await Task.Delay(RetryDelay, ct);

            try
            {
                var response = await client.QueryAsync(hostname, type, QueryClass.IN, ct);

                if (response.Header.ResponseCode is DnsHeaderResponseCode.NoError or DnsHeaderResponseCode.NotExistentDomain)
                {
                    var addresses = response.Answers
                        .OfType<AddressRecord>()
                        .Select(r => r.Address.ToString())
                        // Ordered so a reshuffled round-robin answer is not reported as a change.
                        .OrderBy(a => a, StringComparer.Ordinal)
                        .ToList();

                    return new DnsFamilyResult(addresses, true, null);
                }

                lastError = $"{type} query returned {response.Header.ResponseCode}";
            }
            catch (OperationCanceledException)
            {
                throw;
            }
            catch (Exception ex)
            {
                lastError = ex.Message;
            }

            logger.LogDebug("Watchdog {Type} lookup for {Host} attempt {Attempt} failed: {Error}",
                type, hostname, attempt + 1, lastError);
        }

        return new DnsFamilyResult([], false, lastError ?? $"{type} lookup failed");
    }

    private ILookupClient GetClient(string? dnsServer)
    {
        var key = string.IsNullOrWhiteSpace(dnsServer) ? string.Empty : dnsServer.Trim();
        return _clients.GetOrAdd(key, CreateClient);
    }

    private static ILookupClient CreateClient(string dnsServer)
    {
        var servers = dnsServer.Length == 0
            ? NameServer.ResolveNameServers().ToArray()
            : [new NameServer(ParseServer(dnsServer))];

        if (servers.Length == 0)
            throw new InvalidOperationException("No system DNS servers configured");

        return new LookupClient(new LookupClientOptions(servers)
        {
            // The watchdog compares consecutive answers, so a cached reply would hide real changes.
            UseCache = false,
            Timeout = QueryTimeout,
            Retries = 2,
            UseTcpFallback = true,
            ThrowDnsErrors = false,
            ContinueOnDnsError = false
        });
    }

    /// <summary>Accepts "1.1.1.1", "1.1.1.1:5353", "2606:4700::1111" and "[2606:4700::1111]:5353".</summary>
    private static IPEndPoint ParseServer(string value)
    {
        if (IPAddress.TryParse(value, out var bare)) return new IPEndPoint(bare, DefaultPort);
        if (IPEndPoint.TryParse(value, out var endpoint)) return endpoint;
        throw new FormatException($"'{value}' is not a valid DNS server address");
    }
}
