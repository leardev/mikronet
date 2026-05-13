using System.Collections.Concurrent;
using System.Net;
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
    private readonly IHttpClientFactory _httpClientFactory;
    private readonly ILogger<TpLinkPoller> _logger;

    // Session cookies per device (cookie name → value)
    private readonly ConcurrentDictionary<Guid, string> _sessions = new();

    public TpLinkPoller(IHttpClientFactory httpClientFactory, ILogger<TpLinkPoller> logger)
    {
        _httpClientFactory = httpClientFactory;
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

    private async Task<string> EnsureSessionAsync(Guid deviceId, string baseUrl, string username, string password, CancellationToken ct)
    {
        if (_sessions.TryGetValue(deviceId, out var existing))
            return existing;

        // Step 1: GET the login page to get a session cookie
        var client = CreateHttpClient();
        var initReq = new HttpRequestMessage(HttpMethod.Get, $"{baseUrl}/") { Version = HttpVersion.Version10 };
        var initResp = await client.SendAsync(initReq, HttpCompletionOption.ResponseHeadersRead, ct);
        // Must fully read body so the connection is returned to the pool
        await initResp.Content.ReadAsStringAsync(ct);
        var initCookie = ExtractSessionCookie(initResp);

        // Step 2: POST credentials with the session cookie
        // Use a NEW HttpClient to avoid connection reuse issues with Connection: close
        var loginClient = CreateHttpClient();
        var request = new HttpRequestMessage(HttpMethod.Post, $"{baseUrl}/logon.cgi")
        {
            Version = HttpVersion.Version10,
            Content = new FormUrlEncodedContent(new Dictionary<string, string>
            {
                ["username"] = username,
                ["password"] = password,
                ["logon"] = "Login",
            })
        };
        if (initCookie != null)
            request.Headers.Add("Cookie", initCookie);

        var loginResp = await loginClient.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, ct);
        var loginBody = await loginResp.Content.ReadAsStringAsync(ct);

        // Check if login succeeded — logonInfo[0] == 0 means success
        var errMatch = Regex.Match(loginBody, @"logonInfo\s*=\s*new\s+Array\s*\(\s*(\d+)");
        if (errMatch.Success && errMatch.Groups[1].Value != "0")
        {
            _logger.LogWarning("TP-Link {BaseUrl}: login failed (error code {Code})", baseUrl, errMatch.Groups[1].Value);
            throw new InvalidOperationException($"TP-Link login failed (error code {errMatch.Groups[1].Value})");
        }

        var sessionCookie = ExtractSessionCookie(loginResp) ?? initCookie ?? "";

        _sessions[deviceId] = sessionCookie;
        _logger.LogDebug("TP-Link {BaseUrl}: logged in successfully", baseUrl);
        return sessionCookie;
    }

    private async Task<string> GetPageAsync(string baseUrl, string path, string cookie, CancellationToken ct)
    {
        var client = CreateHttpClient();
        var request = new HttpRequestMessage(HttpMethod.Get, $"{baseUrl}{path}") { Version = HttpVersion.Version10 };
        if (!string.IsNullOrEmpty(cookie))
            request.Headers.Add("Cookie", cookie);
        var response = await client.SendAsync(request, ct);
        response.EnsureSuccessStatusCode();
        return await response.Content.ReadAsStringAsync(ct);
    }

    private HttpClient CreateHttpClient()
    {
        var client = _httpClientFactory.CreateClient("TpLinkSwitch");
        client.Timeout = TimeSpan.FromSeconds(10);
        return client;
    }

    private static string? ExtractSessionCookie(HttpResponseMessage response)
    {
        if (!response.Headers.TryGetValues("Set-Cookie", out var cookies))
            return null;
        foreach (var c in cookies)
        {
            // H_P_SSID=tplink_...;Max-Age=600
            if (c.StartsWith("H_P_SSID=", StringComparison.OrdinalIgnoreCase))
            {
                var semi = c.IndexOf(';');
                return semi > 0 ? c[..semi] : c;
            }
        }
        return null;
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
