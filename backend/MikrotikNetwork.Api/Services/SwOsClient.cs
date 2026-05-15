using System.Globalization;
using System.Text;
using System.Text.RegularExpressions;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// HTTP client for Mikrotik SwOS (SwitchOS) devices.
/// SwOS exposes a web interface with JavaScript-object endpoints (.b files)
/// protected by HTTP Digest authentication.
/// </summary>
public sealed partial class SwOsClient
{
    private readonly HttpClient _httpClient;

    public SwOsClient(HttpClient httpClient)
    {
        _httpClient = httpClient;
    }

    /// <summary>Fetch and parse a SwOS .b endpoint that returns a JS object: { key:value, ... }</summary>
    public async Task<Dictionary<string, object>> FetchObjectAsync(
        string baseUrl, string path, string username, string password, CancellationToken ct)
    {
        var body = await FetchRawAsync(baseUrl, path, username, password, ct);
        return ParseJsObject(body);
    }

    /// <summary>Fetch and parse a SwOS .b endpoint that returns a JS array: [ {...}, {...} ]</summary>
    public async Task<List<Dictionary<string, object>>> FetchArrayAsync(
        string baseUrl, string path, string username, string password, CancellationToken ct)
    {
        var body = await FetchRawAsync(baseUrl, path, username, password, ct);
        return ParseJsArray(body);
    }

    /// <summary>Perform an HTTP GET with Digest authentication and return the response body.</summary>
    private async Task<string> FetchRawAsync(
        string baseUrl, string path, string username, string password, CancellationToken ct)
    {
        var url = $"{baseUrl}{path}";

        // First request → expect 401 with WWW-Authenticate: Digest ...
        using var probe = new HttpRequestMessage(HttpMethod.Get, url);
        using var probeResp = await _httpClient.SendAsync(probe, HttpCompletionOption.ResponseHeadersRead, ct);

        if (probeResp.StatusCode == System.Net.HttpStatusCode.OK)
        {
            return await probeResp.Content.ReadAsStringAsync(ct);
        }

        // Drain the 401 response body so the connection is released back to the pool
        // before we send the authenticated request. Without this, the connection stays
        // occupied and the second request deadlocks with MaxConnectionsPerServer=1.
        await probeResp.Content.ReadAsStringAsync(ct);

        if (probeResp.StatusCode != System.Net.HttpStatusCode.Unauthorized)
            throw new HttpRequestException($"SwOS {path}: unexpected status {probeResp.StatusCode}");

        var authHeader = probeResp.Headers.WwwAuthenticate.FirstOrDefault()
            ?? throw new HttpRequestException($"SwOS {path}: 401 but no WWW-Authenticate header");

        var challenge = ParseDigestChallenge(authHeader.ToString());

        // Second request with Digest auth
        var digestHeader = BuildDigestResponse(challenge, "GET", path, username, password);
        using var authReq = new HttpRequestMessage(HttpMethod.Get, url);
        authReq.Headers.TryAddWithoutValidation("Authorization", digestHeader);
        using var authResp = await _httpClient.SendAsync(authReq, ct);

        if (authResp.StatusCode == System.Net.HttpStatusCode.Unauthorized)
            throw new HttpRequestException($"SwOS {path}: authentication failed");

        authResp.EnsureSuccessStatusCode();
        return await authResp.Content.ReadAsStringAsync(ct);
    }

    // ========== Digest Auth ==========

    private static DigestChallenge ParseDigestChallenge(string header)
    {
        // WWW-Authenticate: Digest realm="CSS326-24G-2S+", qop="auth", nonce="abc123", stale=FALSE
        string? realm = null, nonce = null, qop = null;

        foreach (var match in DigestParamRegex().Matches(header).Cast<Match>())
        {
            var key = match.Groups[1].Value.ToLowerInvariant();
            var val = match.Groups[2].Value;
            switch (key)
            {
                case "realm": realm = val; break;
                case "nonce": nonce = val; break;
                case "qop": qop = val; break;
            }
        }

        return new DigestChallenge(
            realm ?? throw new HttpRequestException("Digest: missing realm"),
            nonce ?? throw new HttpRequestException("Digest: missing nonce"),
            qop);
    }

    private static string BuildDigestResponse(
        DigestChallenge challenge, string method, string uri, string username, string password)
    {
        var ha1 = Md5Hex($"{username}:{challenge.Realm}:{password}");
        var ha2 = Md5Hex($"{method}:{uri}");

        string response;
        var cnonce = Guid.NewGuid().ToString("N")[..16];
        const string nc = "00000001";

        if (challenge.Qop?.Contains("auth") == true)
        {
            response = Md5Hex($"{ha1}:{challenge.Nonce}:{nc}:{cnonce}:auth:{ha2}");
            return $"Digest username=\"{username}\", realm=\"{challenge.Realm}\", " +
                   $"nonce=\"{challenge.Nonce}\", uri=\"{uri}\", cnonce=\"{cnonce}\", " +
                   $"nc={nc}, qop=auth, response=\"{response}\"";
        }
        else
        {
            response = Md5Hex($"{ha1}:{challenge.Nonce}:{ha2}");
            return $"Digest username=\"{username}\", realm=\"{challenge.Realm}\", " +
                   $"nonce=\"{challenge.Nonce}\", uri=\"{uri}\", response=\"{response}\"";
        }
    }

    private static string Md5Hex(string input)
    {
        var hash = System.Security.Cryptography.MD5.HashData(Encoding.ASCII.GetBytes(input));
        return Convert.ToHexStringLower(hash);
    }

    private record DigestChallenge(string Realm, string Nonce, string? Qop);

    [GeneratedRegex(@"(\w+)=""?([^"",]+)""?")]
    private static partial Regex DigestParamRegex();

    // ========== SwOS JavaScript Object Parsing ==========

    /// <summary>Parse a SwOS response like: { key:0x1234, key2:'hex', key3:[0x01,0x02] }</summary>
    public static Dictionary<string, object> ParseJsObject(string input)
    {
        var result = new Dictionary<string, object>();
        input = input.Trim();
        if (input.StartsWith('{')) input = input[1..];
        if (input.EndsWith('}')) input = input[..^1];

        foreach (var match in JsPropertyRegex().Matches(input).Cast<Match>())
        {
            var key = match.Groups[1].Value;
            var val = match.Groups[2].Value.Trim();
            result[key] = ParseJsValue(val);
        }

        return result;
    }

    /// <summary>Parse a SwOS array response like: [ {...}, {...} ]</summary>
    public static List<Dictionary<string, object>> ParseJsArray(string input)
    {
        var result = new List<Dictionary<string, object>>();
        input = input.Trim();
        if (input.StartsWith('[')) input = input[1..];
        if (input.EndsWith(']')) input = input[..^1];

        if (string.IsNullOrWhiteSpace(input))
            return result;

        // Split on },{ boundaries
        foreach (var obj in JsArrayObjectRegex().Matches(input).Cast<Match>())
        {
            result.Add(ParseJsObject(obj.Value));
        }

        return result;
    }

    private static object ParseJsValue(string val)
    {
        if (val.StartsWith('['))
        {
            // Array of values
            var inner = val[1..^1];
            var items = new List<object>();
            foreach (var item in JsArrayItemRegex().Matches(inner).Cast<Match>())
            {
                items.Add(ParseScalar(item.Value.Trim()));
            }
            return items;
        }

        return ParseScalar(val);
    }

    private static object ParseScalar(string val)
    {
        if (val.StartsWith("0x", StringComparison.OrdinalIgnoreCase))
        {
            // Hex integer
            if (long.TryParse(val[2..], NumberStyles.HexNumber, CultureInfo.InvariantCulture, out var hex))
                return hex;
        }
        if (val.StartsWith('\'') && val.EndsWith('\''))
        {
            // Hex-encoded string
            return val[1..^1];
        }
        if (long.TryParse(val, out var num))
            return num;
        return val;
    }

    /// <summary>Decode a SwOS hex-encoded UTF-8 string (e.g., '4353533332362d3234472d32532b' → 'CSS326-24G-2S+').</summary>
    public static string DecodeHexString(object? value)
    {
        if (value is not string hex || string.IsNullOrEmpty(hex))
            return string.Empty;

        var bytes = Convert.FromHexString(hex);
        // Find the null terminator if present
        var end = Array.IndexOf(bytes, (byte)0);
        if (end < 0) end = bytes.Length;
        return Encoding.UTF8.GetString(bytes, 0, end).Trim();
    }

    /// <summary>Decode a SwOS MAC address string (e.g., '744d2820005f' → '74:4D:28:20:00:5F').</summary>
    public static string? DecodeMacAddress(object? value)
    {
        if (value is not string hex || hex.Length != 12)
            return null;
        return string.Join(":", Enumerable.Range(0, 6).Select(i => hex.Substring(i * 2, 2).ToUpperInvariant()));
    }

    /// <summary>Decode a SwOS little-endian IP address integer (e.g., 0x0564080a → 10.8.100.5).</summary>
    public static string? DecodeIpAddress(object? value)
    {
        if (value is not long ip || ip == 0)
            return null;
        return $"{ip & 0xFF}.{(ip >> 8) & 0xFF}.{(ip >> 16) & 0xFF}.{(ip >> 24) & 0xFF}";
    }

    /// <summary>Get a long value from the parsed dictionary, defaulting to 0.</summary>
    public static long GetLong(Dictionary<string, object> data, string key, long defaultValue = 0)
    {
        return data.TryGetValue(key, out var v) && v is long l ? l : defaultValue;
    }

    /// <summary>Get a string list from the parsed dictionary.</summary>
    public static List<string> GetStringList(Dictionary<string, object> data, string key)
    {
        if (!data.TryGetValue(key, out var v))
            return [];
        if (v is List<object> list)
            return list.Select(x => x?.ToString() ?? "").ToList();
        return [];
    }

    /// <summary>Get a long list from the parsed dictionary.</summary>
    public static List<long> GetLongList(Dictionary<string, object> data, string key)
    {
        if (!data.TryGetValue(key, out var v))
            return [];
        if (v is List<object> list)
            return list.Select(x => x is long l ? l : 0L).ToList();
        return [];
    }

    // Regex to match JS object properties: key:value  (value can be array, hex, string, number)
    [GeneratedRegex(@"(\w+):((?:\[[^\]]*\]|'[^']*'|0x[\da-fA-F]+|\d+))(?:,|$)")]
    private static partial Regex JsPropertyRegex();

    // Regex to match individual objects within a JS array
    [GeneratedRegex(@"\{[^}]+\}")]
    private static partial Regex JsArrayObjectRegex();

    // Regex to match items in a JS array value
    [GeneratedRegex(@"(?:'[^']*'|0x[\da-fA-F]+|\d+)")]
    private static partial Regex JsArrayItemRegex();
}
