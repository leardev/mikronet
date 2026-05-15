using System.Collections.Concurrent;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.RegularExpressions;
using Microsoft.Extensions.Logging;
using MikrotikNetwork.Api.Models;

namespace MikrotikNetwork.Api.Services.Polling;

/// <summary>
/// Polls TP-Link Easy Smart switches (TL-SG105PE, TL-SG108PE, etc.) via their HTTP web UI.
/// These switches expose system info and port status but no MAC address table.
/// </summary>
public sealed partial class TpLinkPoller : IDevicePoller
{
    private readonly ILogger<TpLinkPoller> _logger;

    // Session cookies per device (cookie name → value)
    private readonly ConcurrentDictionary<Guid, string> _sessions = new();

    public TpLinkPoller(ILogger<TpLinkPoller> logger)
    {
        _logger = logger;
    }

    public bool CanPoll(Device device) => device.DeviceType == DeviceType.TpLinkSwitch;

    public async Task<DevicePollResult> PollAsync(DevicePollContext context, CancellationToken ct)
    {
        var device = context.Device;
        var baseUrl = $"http://{device.Host}:{device.Port}";

        var cookie = await EnsureSessionAsync(device.Id, baseUrl, device.Username, context.DecryptedPassword, ct);

        // Fetch system info
        var sysHtml = await GetPageAsync(baseUrl, "/SystemInfoRpm.htm", cookie, ct);
        // If we get back the login page, the session expired — re-auth and retry
        if (sysHtml.Contains("logon.cgi") || sysHtml.Contains("logonInfo"))
        {
            _sessions.TryRemove(device.Id, out _);
            cookie = await EnsureSessionAsync(device.Id, baseUrl, device.Username, context.DecryptedPassword, ct);
            sysHtml = await GetPageAsync(baseUrl, "/SystemInfoRpm.htm", cookie, ct);
        }

        var sysInfo = ParseSystemInfo(sysHtml);

        // Fetch port settings for link status
        var portHtml = await GetPageAsync(baseUrl, "/PortSettingRpm.htm", cookie, ct);
        var ports = ParsePortSettings(portHtml);

        return new DevicePollResult
        {
            Model = sysInfo.Hardware,
            FirmwareVersion = sysInfo.Firmware,
            MacAddress = sysInfo.Mac,
            // TP-Link Easy Smart switches don't report CPU/memory/uptime
            LanInterfaces = new HashSet<string>(ports.Select(p => p.Name)),
            OwnIpAddresses = sysInfo.Ip != null ? new HashSet<string> { sysInfo.Ip } : new HashSet<string>(),
        };
    }

    public void DisposeConnection(Guid deviceId)
    {
        _sessions.TryRemove(deviceId, out _);
    }

    public void Dispose()
    {
        _sessions.Clear();
    }

    // ========== HTTP Session Management ==========

    /// <summary>
    /// Sends an HTTP request via raw TCP, writing headers + body in a single write.
    /// TP-Link Easy Smart switches have a minimal HTTP server that drops connections
    /// when headers and body arrive in separate TCP packets (which .NET HttpClient does).
    /// Using raw TCP with a single write matches curl's behavior and works reliably.
    /// </summary>
    private async Task<(int statusCode, string body, string? cookie)> RawHttpAsync(
        string host, int port, string method, string path, string? body, string? cookie, CancellationToken ct)
    {
        using var tcp = new TcpClient();
        await tcp.ConnectAsync(host, port, ct);
        await using var stream = tcp.GetStream();

        var sb = new StringBuilder();
        sb.Append($"{method} {path} HTTP/1.0\r\n");
        sb.Append($"Host: {host}:{port}\r\n");
        if (cookie != null) sb.Append($"Cookie: {cookie}\r\n");
        if (body != null)
        {
            sb.Append($"Content-Type: application/x-www-form-urlencoded\r\n");
            sb.Append($"Content-Length: {Encoding.ASCII.GetByteCount(body)}\r\n");
        }
        sb.Append("\r\n");
        if (body != null) sb.Append(body);

        var requestBytes = Encoding.ASCII.GetBytes(sb.ToString());
        await stream.WriteAsync(requestBytes, ct);

        // Read full response
        using var ms = new MemoryStream();
        var buf = new byte[8192];
        int read;
        while ((read = await stream.ReadAsync(buf, ct)) > 0)
            ms.Write(buf, 0, read);
        var raw = Encoding.ASCII.GetString(ms.ToArray());

        // Parse status line
        var statusCode = 200;
        var statusMatch = Regex.Match(raw, @"^HTTP/[\d.]+ (\d+)");
        if (statusMatch.Success) statusCode = int.Parse(statusMatch.Groups[1].Value);

        // Extract Set-Cookie
        string? setCookie = null;
        var cookieMatch = Regex.Match(raw, @"Set-Cookie:\s*(H_P_SSID=[^;\r\n]+)", RegexOptions.IgnoreCase);
        if (cookieMatch.Success) setCookie = cookieMatch.Groups[1].Value;

        // Split headers from body
        var bodyStart = raw.IndexOf("\r\n\r\n", StringComparison.Ordinal);
        var responseBody = bodyStart >= 0 ? raw[(bodyStart + 4)..] : raw;

        return (statusCode, responseBody, setCookie);
    }

    private async Task<string> EnsureSessionAsync(Guid deviceId, string baseUrl, string username, string password, CancellationToken ct)
    {
        if (_sessions.TryGetValue(deviceId, out var existing))
            return existing;

        var uri = new Uri(baseUrl);
        var host = uri.Host;
        var port = uri.Port;

        // POST credentials directly — the switch returns a session cookie in the response.
        // Using raw TCP ensures headers+body go in one packet (TP-Link's HTTP server
        // drops connections when they arrive in separate TCP segments).
        var formBody = $"username={Uri.EscapeDataString(username)}&password={Uri.EscapeDataString(password)}&logon=Login";
        var (statusCode, loginBody, sessionCookie) = await RawHttpAsync(host, port, "POST", "/logon.cgi", formBody, null, ct);

        if (statusCode != 200)
        {
            _logger.LogWarning("TP-Link {BaseUrl}: login returned HTTP {Status}", baseUrl, statusCode);
            throw new InvalidOperationException($"TP-Link login returned HTTP {statusCode}");
        }

        // Check if login succeeded — logonInfo[0] == 0 means success
        var errMatch = Regex.Match(loginBody, @"logonInfo\s*=\s*new\s+Array\s*\(\s*(\d+)");
        if (errMatch.Success && errMatch.Groups[1].Value != "0")
        {
            _logger.LogWarning("TP-Link {BaseUrl}: login failed (error code {Code})", baseUrl, errMatch.Groups[1].Value);
            throw new InvalidOperationException($"TP-Link login failed (error code {errMatch.Groups[1].Value})");
        }

        var cookie = sessionCookie ?? "";
        _sessions[deviceId] = cookie;
        _logger.LogDebug("TP-Link {BaseUrl}: logged in successfully", baseUrl);
        return cookie;
    }

    private async Task<string> GetPageAsync(string baseUrl, string path, string cookie, CancellationToken ct)
    {
        var uri = new Uri(baseUrl);
        var (statusCode, body, _) = await RawHttpAsync(uri.Host, uri.Port, "GET", path, null, cookie, ct);
        if (statusCode != 200)
            throw new HttpRequestException($"TP-Link GET {path} returned HTTP {statusCode}");
        return body;
    }

    // ========== HTML/JS Parsing ==========

    private record SystemInfo(string? Description, string? Mac, string? Ip, string? Firmware, string? Hardware);

    private SystemInfo ParseSystemInfo(string html)
    {
        // Parse JS object: var info_ds = { descriStr:["sw04"], macStr:["B4:B0:24:..."], ... };
        return new SystemInfo(
            Description: ExtractJsStringArray(html, "descriStr"),
            Mac: ExtractJsStringArray(html, "macStr"),
            Ip: ExtractJsStringArray(html, "ipStr"),
            Firmware: ExtractJsStringArray(html, "firmwareStr"),
            Hardware: ExtractJsStringArray(html, "hardwareStr")
        );
    }

    private static string? ExtractJsStringArray(string html, string fieldName)
    {
        // Match: fieldName:["value"]  or  fieldName:[\n"value"\n]
        var pattern = fieldName + @":\s*\[\s*""([^""]*)""\s*\]";
        var match = Regex.Match(html, pattern);
        return match.Success ? match.Groups[1].Value : null;
    }

    private record PortInfo(string Name, bool Enabled, string LinkStatus);

    private List<PortInfo> ParsePortSettings(string html)
    {
        // Parse: var max_port_num = 5;
        var portCountMatch = MaxPortNumRegex().Match(html);
        var portCount = portCountMatch.Success ? int.Parse(portCountMatch.Groups[1].Value) : 5;

        // Parse: state:[1,1,1,1,1,0,0]  (0=disabled, 1=enabled)
        var states = ExtractJsIntArray(html, "state");
        // Parse: spd_act:[0,0,6,6,6,0,0]  (0=link down, 1=auto, 2=10MH, 3=10MF, 4=100MH, 5=100MF, 6=1000MF)
        var speeds = ExtractJsIntArray(html, "spd_act");

        string[] speedLabels = ["Link Down", "Auto", "10MH", "10MF", "100MH", "100MF", "1000MF"];

        var result = new List<PortInfo>();
        for (int i = 0; i < portCount; i++)
        {
            var enabled = i < states.Count && states[i] == 1;
            var speedIdx = i < speeds.Count ? speeds[i] : 0;
            var linkStatus = speedIdx >= 0 && speedIdx < speedLabels.Length ? speedLabels[speedIdx] : "Unknown";
            result.Add(new PortInfo($"Port {i + 1}", enabled, linkStatus));
        }
        return result;
    }

    private static List<int> ExtractJsIntArray(string html, string fieldName)
    {
        var pattern = fieldName + @":\s*\[([^\]]+)\]";
        var match = Regex.Match(html, pattern);
        if (!match.Success) return [];
        return match.Groups[1].Value
            .Split(',')
            .Select(s => int.TryParse(s.Trim(), out var v) ? v : 0)
            .ToList();
    }

    [GeneratedRegex(@"var\s+max_port_num\s*=\s*(\d+)")]
    private static partial Regex MaxPortNumRegex();
}
