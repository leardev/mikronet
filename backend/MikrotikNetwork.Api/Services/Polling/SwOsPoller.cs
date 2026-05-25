using System.Collections.Concurrent;
using Microsoft.Extensions.Logging;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services.Polling;

/// <summary>
/// Polls Mikrotik SwitchOS devices via their HTTP web interface.
/// SwitchOS exposes system info, port link status, port statistics, and a
/// dynamic host (MAC forwarding) table through .b endpoints with JavaScript-object responses.
/// Authentication is HTTP Digest.
/// </summary>
public sealed class SwOsPoller : IDevicePoller
{
    private readonly IHttpClientFactory _httpClientFactory;
    private readonly ILogger<SwOsPoller> _logger;

    // Cache previous byte counters per device so we can compute rates
    private readonly ConcurrentDictionary<Guid, PortCounterSnapshot> _prevCounters = new();

    public SwOsPoller(IHttpClientFactory httpClientFactory, ILogger<SwOsPoller> logger)
    {
        _httpClientFactory = httpClientFactory;
        _logger = logger;
    }

    public bool CanPoll(Device device) => device.DeviceType == DeviceType.SwitchOsSwitch;

    public async Task<DevicePollResult> PollAsync(DevicePollContext context, CancellationToken ct)
    {
        var device = context.Device;
        var baseUrl = $"http://{device.Host}:{device.Port}";
        var client = new SwOsClient(CreateHttpClient());
        var username = device.Username;
        var password = context.DecryptedPassword;

        // Fetch system info
        var sys = await client.FetchObjectAsync(baseUrl, "/sys.b", username, password, ct);

        var model = SwOsClient.DecodeHexString(sys.GetValueOrDefault("brd"));
        var version = SwOsClient.DecodeHexString(sys.GetValueOrDefault("ver"));
        var serial = SwOsClient.DecodeHexString(sys.GetValueOrDefault("sid"));
        var identity = SwOsClient.DecodeHexString(sys.GetValueOrDefault("id"));
        var mac = SwOsClient.DecodeMacAddress(sys.GetValueOrDefault("mac"));
        var uptimeCentiseconds = SwOsClient.GetLong(sys, "upt");
        var uptimeSeconds = uptimeCentiseconds / 100;
        var ipAddress = SwOsClient.DecodeIpAddress(sys.GetValueOrDefault("ip"));
        var temperature = SwOsClient.GetLong(sys, "temp");

        // Build info (firmware build timestamp) — decode to a version string
        var buildTimestamp = SwOsClient.GetLong(sys, "bld");
        var firmwareVersion = version;
        if (!string.IsNullOrEmpty(version) && buildTimestamp > 0)
        {
            // SwOS stores build as a decimal-encoded UNIX timestamp * 1000
            // Convert the hex-encoded build number to a date string
            var buildStr = buildTimestamp.ToString("X");
            firmwareVersion = version;
        }

        _logger.LogDebug("SwOS {Host}: {Model} v{Version} identity={Identity} uptime={Uptime}s temp={Temp}C",
            device.Host, model, version, identity, uptimeSeconds, temperature);

        // Fetch link/port info
        var link = await client.FetchObjectAsync(baseUrl, "/link.b", username, password, ct);

        var portCount = (int)SwOsClient.GetLong(link, "prt", 0);
        var sfpCount = (int)SwOsClient.GetLong(link, "sfp", 0);
        var sfpOffset = (int)SwOsClient.GetLong(link, "sfpo", portCount - sfpCount);
        var enabledBits = SwOsClient.GetLong(link, "en");
        var linkBits = SwOsClient.GetLong(link, "lnk");
        var portNames = SwOsClient.GetStringList(link, "nm");
        var speedValues = SwOsClient.GetLongList(link, "spd");
        string[] speedLabels = ["10M", "100M", "1G", "10G", "5G", "2.5G", "40G"];

        var lanInterfaces = new HashSet<string>();
        var ownIps = new HashSet<string>();
        if (ipAddress != null)
            ownIps.Add(ipAddress);

        for (int i = 0; i < portCount; i++)
        {
            var name = i < portNames.Count ? SwOsClient.DecodeHexString(portNames[i]) : $"Port{i + 1}";
            if (string.IsNullOrWhiteSpace(name))
            {
                // Generate default name: Port1-PortN for copper, SFP1-SFPn for SFP
                if (i >= sfpOffset && i < sfpOffset + sfpCount)
                    name = $"SFP{i - sfpOffset + 1}";
                else
                    name = $"Port{i + 1}";
            }

            var hasLink = (linkBits & (1L << i)) != 0;
            if (hasLink)
                lanInterfaces.Add(name);
        }

        // Fetch port statistics for throughput
        Dictionary<string, object>? stats = null;
        try
        {
            stats = await client.FetchObjectAsync(baseUrl, "/stats.b", username, password, ct);
        }
        catch (Exception ex)
        {
            _logger.LogDebug(ex, "SwOS {Host}: failed to fetch stats", device.Host);
        }

        long totalRxBytes = 0, totalTxBytes = 0;
        if (stats != null)
        {
            var rxBytes = SwOsClient.GetLongList(stats, "rb");
            var rxBytesHigh = SwOsClient.GetLongList(stats, "rbh");
            var txBytes = SwOsClient.GetLongList(stats, "tb");
            var txBytesHigh = SwOsClient.GetLongList(stats, "tbh");

            for (int i = 0; i < portCount; i++)
            {
                long rx = i < rxBytes.Count ? rxBytes[i] : 0;
                long rxH = i < rxBytesHigh.Count ? rxBytesHigh[i] : 0;
                long tx = i < txBytes.Count ? txBytes[i] : 0;
                long txH = i < txBytesHigh.Count ? txBytesHigh[i] : 0;
                totalRxBytes += (rxH << 32) | (rx & 0xFFFFFFFFL);
                totalTxBytes += (txH << 32) | (tx & 0xFFFFFFFFL);
            }
        }

        // Fetch dynamic host table (MAC forwarding database)
        var arpEntries = new List<PolledArpEntry>();
        try
        {
            var hosts = await client.FetchArrayAsync(baseUrl, "/!dhost.b", username, password, ct);

            foreach (var host in hosts)
            {
                var hostMac = SwOsClient.DecodeMacAddress(host.GetValueOrDefault("adr"));
                if (hostMac == null) continue;

                var portIdx = (int)SwOsClient.GetLong(host, "prt");
                var vlanId = (int)SwOsClient.GetLong(host, "vid", 1);

                // Determine interface name from port index
                string iface;
                if (portIdx >= 0 && portIdx < portCount)
                {
                    iface = portIdx < portNames.Count
                        ? SwOsClient.DecodeHexString(portNames[portIdx])
                        : $"Port{portIdx + 1}";
                    if (string.IsNullOrWhiteSpace(iface))
                    {
                        if (portIdx >= sfpOffset && portIdx < sfpOffset + sfpCount)
                            iface = $"SFP{portIdx - sfpOffset + 1}";
                        else
                            iface = $"Port{portIdx + 1}";
                    }
                }
                else
                {
                    iface = $"Port{portIdx + 1}";
                }

                // Skip the switch's own MAC
                if (hostMac.Equals(mac, StringComparison.OrdinalIgnoreCase))
                    continue;

                // Skip locally-administered MACs (VMs, containers, CNI veth pairs)
                if (NetworkHelpers.IsLocallyAdministeredMac(hostMac))
                    continue;

                // Try to enrich with IP from cross-device ARP table
                string? ip4 = null;
                string? ip6 = null;
                string? hostname = null;
                var macNorm = hostMac.Replace(":", "").ToUpperInvariant();
                if (context.KnownMacIps?.TryGetValue(macNorm, out var known) == true)
                {
                    ip4 = known.Ip4;
                    ip6 = known.Ip6;
                    hostname = known.Hostname;
                }

                arpEntries.Add(new PolledArpEntry(
                    MacAddress: hostMac,
                    IpAddress: ip4,
                    Ipv6Addresses: ip6,
                    Interface: iface,
                    Hostname: hostname,
                    IsComplete: ip4 != null,
                    AllIpv4Addresses: ip4 != null ? new HashSet<string> { ip4 } : new HashSet<string>()
                ));
            }
        }
        catch (Exception ex)
        {
            _logger.LogDebug(ex, "SwOS {Host}: failed to fetch dynamic hosts", device.Host);
        }

        // Fetch LLDP/MDP neighbors from sys.b discovery fields
        // SwOS devices participate in MikroTik Discovery Protocol (MDP)
        // but don't expose neighbor data via the web API directly.
        // Neighbor links are instead discovered by the RouterOS devices
        // that can see this SwOS device via LLDP/CDP/MDP.

        return new DevicePollResult
        {
            Model = model,
            FirmwareVersion = firmwareVersion,
            SerialNumber = serial,
            MacAddress = mac,
            UptimeSeconds = uptimeSeconds,
            // SwOS doesn't report CPU/memory stats
            CpuUsage = null,
            MemoryUsed = null,
            MemoryTotal = null,
            ArpEntries = arpEntries,
            Neighbors = [],
            DhcpHostnames = new Dictionary<string, string>(),
            LanInterfaces = lanInterfaces,
            OwnIpAddresses = ownIps,
        };
    }

    public void DisposeConnection(Guid deviceId)
    {
        _prevCounters.TryRemove(deviceId, out _);
    }

    public void Dispose()
    {
        _prevCounters.Clear();
    }

    private HttpClient CreateHttpClient()
    {
        var client = _httpClientFactory.CreateClient("SwOsSwitch");
        client.Timeout = TimeSpan.FromSeconds(10);
        return client;
    }

    private record PortCounterSnapshot(long TotalRx, long TotalTx, DateTime Timestamp);
}
