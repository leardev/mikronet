using System.Net;
using System.Text;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// HTTP client for Mikrotik SwOS and SwOS Lite devices.
/// SwOS exposes binary endpoints (.b files) for system info, link status,
/// traffic stats, and forwarding database. Authentication uses HTTP digest
/// or a session cookie obtained via POST to the web UI.
/// </summary>
public sealed class SwOsClient : IDisposable
{
    private readonly HttpClient _http;
    private readonly string _baseUrl;
    private bool _authenticated;

    public SwOsClient(string host, int port = 80)
    {
        _baseUrl = port == 443
            ? $"https://{host}"
            : port == 80
                ? $"http://{host}"
                : $"http://{host}:{port}";
        var handler = new HttpClientHandler
        {
            CookieContainer = new CookieContainer(),
            UseCookies = true,
            // SwOS uses self-signed certs when HTTPS is enabled
            ServerCertificateCustomValidationCallback = (_, _, _, _) => true
        };
        _http = new HttpClient(handler) { Timeout = TimeSpan.FromSeconds(10) };
    }

    /// <summary>
    /// Authenticate to the SwOS web interface.
    /// SwOS uses a simple form POST to / with usr=username&pwd=password.
    /// </summary>
    public async Task LoginAsync(string username, string password, CancellationToken ct)
    {
        var content = new FormUrlEncodedContent(new Dictionary<string, string>
        {
            ["usr"] = username,
            ["pwd"] = password
        });
        var response = await _http.PostAsync($"{_baseUrl}/", content, ct);
        // SwOS returns 200 with a session cookie on success, or redirects back to login
        // Some firmware versions use different auth — try Basic auth as fallback
        if (!response.IsSuccessStatusCode)
        {
            var byteArray = Encoding.ASCII.GetBytes($"{username}:{password}");
            _http.DefaultRequestHeaders.Authorization =
                new System.Net.Http.Headers.AuthenticationHeaderValue("Basic", Convert.ToBase64String(byteArray));
        }
        _authenticated = true;
    }

    /// <summary>
    /// Fetch raw binary data from a SwOS endpoint.
    /// </summary>
    public async Task<byte[]> FetchBinaryAsync(string endpoint, CancellationToken ct)
    {
        var response = await _http.GetAsync($"{_baseUrl}/{endpoint}", ct);
        response.EnsureSuccessStatusCode();
        return await response.Content.ReadAsByteArrayAsync(ct);
    }

    /// <summary>
    /// Parse /sys.b — returns system information.
    /// Binary format: sequence of (id:byte, length:byte, value:byte[]) records.
    /// Known field IDs:
    ///   0x01 = identity/hostname (string)
    ///   0x02 = MAC address (6 bytes)
    ///   0x03 = firmware version (string)
    ///   0x04 = board name / model (string)
    ///   0x05 = uptime (4 bytes, seconds, little-endian)
    /// </summary>
    public async Task<SwOsSystemInfo> GetSystemInfoAsync(CancellationToken ct)
    {
        var data = await FetchBinaryAsync("sys.b", ct);
        var info = new SwOsSystemInfo();

        var i = 0;
        while (i < data.Length)
        {
            if (i + 2 > data.Length) break;
            var fieldId = data[i++];
            var length = data[i++];
            if (i + length > data.Length) break;
            var value = data.AsSpan(i, length);

            switch (fieldId)
            {
                case 0x01:
                    info.Identity = Encoding.ASCII.GetString(value);
                    break;
                case 0x02 when length == 6:
                    info.MacAddress = string.Join(":", value.ToArray().Select(b => b.ToString("X2")));
                    break;
                case 0x03:
                    info.FirmwareVersion = Encoding.ASCII.GetString(value);
                    break;
                case 0x04:
                    info.BoardName = Encoding.ASCII.GetString(value);
                    break;
                case 0x05 when length >= 4:
                    info.UptimeSeconds = BitConverter.ToUInt32(value[..4]);
                    break;
            }

            i += length;
        }

        return info;
    }

    /// <summary>
    /// Parse /link.b — returns per-port link status.
    /// Each port record: (portIndex:byte, speed:byte, flags:byte, ...)
    /// </summary>
    public async Task<List<SwOsPortLink>> GetLinkStatusAsync(CancellationToken ct)
    {
        var data = await FetchBinaryAsync("link.b", ct);
        var ports = new List<SwOsPortLink>();

        // link.b format: starts with a header byte (number of ports),
        // then each port has a fixed-size record.
        // Record size varies by firmware; we detect it from the data length.
        if (data.Length < 2) return ports;

        var portCount = data[0];
        var remaining = data.Length - 1;
        if (portCount == 0) return ports;
        var recordSize = remaining / portCount;
        if (recordSize < 1) return ports;

        for (int p = 0; p < portCount && (1 + p * recordSize) < data.Length; p++)
        {
            var offset = 1 + p * recordSize;
            var port = new SwOsPortLink { PortIndex = p };

            if (offset < data.Length)
            {
                var flags = data[offset];
                port.IsUp = (flags & 0x01) != 0;
            }
            if (offset + 1 < data.Length)
            {
                port.SpeedCode = data[offset + 1];
                port.Speed = port.SpeedCode switch
                {
                    0 => "No link",
                    1 => "10M",
                    2 => "100M",
                    3 => "1G",
                    4 => "10G",
                    5 => "2.5G",
                    6 => "5G",
                    _ => $"Unknown ({port.SpeedCode})"
                };
            }

            ports.Add(port);
        }

        return ports;
    }

    /// <summary>
    /// Parse /fwd.b — forwarding database (MAC address table).
    /// Returns a list of (MAC, portIndex) entries.
    /// </summary>
    public async Task<List<SwOsFdbEntry>> GetFdbAsync(CancellationToken ct)
    {
        var data = await FetchBinaryAsync("fwd.b", ct);
        var entries = new List<SwOsFdbEntry>();

        // fwd.b: each entry is 7 bytes (6 bytes MAC + 1 byte port index)
        // Some firmware versions prepend a header.
        if (data.Length < 7) return entries;

        // Detect if first byte is a count or start of MAC
        var offset = 0;
        // If the first 6 bytes look like a multicast/broadcast MAC, it's likely a header
        if (data.Length > 7 && data[0] == 0xFF && data[1] == 0xFF)
            offset = 1; // skip header byte

        while (offset + 7 <= data.Length)
        {
            var mac = string.Join(":", data.Skip(offset).Take(6).Select(b => b.ToString("X2")));
            var portIndex = data[offset + 6];

            // Skip broadcast/multicast MACs
            if ((data[offset] & 0x01) == 0)
            {
                entries.Add(new SwOsFdbEntry { MacAddress = mac, PortIndex = portIndex });
            }

            offset += 7;
        }

        return entries;
    }

    /// <summary>
    /// Health check — attempt to fetch sys.b to verify connectivity.
    /// </summary>
    public async Task<bool> IsAliveAsync(CancellationToken ct)
    {
        try
        {
            var response = await _http.GetAsync($"{_baseUrl}/sys.b", ct);
            return response.IsSuccessStatusCode;
        }
        catch
        {
            return false;
        }
    }

    public bool IsAuthenticated => _authenticated;

    public void Dispose()
    {
        _http.Dispose();
    }
}

/* ── SwOS data models ── */

public class SwOsSystemInfo
{
    public string? Identity { get; set; }
    public string? MacAddress { get; set; }
    public string? FirmwareVersion { get; set; }
    public string? BoardName { get; set; }
    public uint? UptimeSeconds { get; set; }
}

public class SwOsPortLink
{
    public int PortIndex { get; set; }
    public bool IsUp { get; set; }
    public byte SpeedCode { get; set; }
    public string Speed { get; set; } = "No link";
}

public class SwOsFdbEntry
{
    public string MacAddress { get; set; } = string.Empty;
    public int PortIndex { get; set; }
}
