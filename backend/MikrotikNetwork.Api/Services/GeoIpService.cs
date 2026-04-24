using System.Net;
using MaxMind.Db;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Performs local GeoIP + ASN lookups using the IPinfo Lite MMDB database.
/// The MMDB file path is configured via "GeoIp:MmdbPath" setting.
/// Call <see cref="ReloadDatabase"/> after updating the MMDB file on disk.
/// </summary>
public sealed class GeoIpService : IDisposable
{
    private readonly Lock _lock = new();
    private Reader? _reader;
    private readonly string? _dbPath;
    private readonly ILogger<GeoIpService> _logger;

    public GeoIpService(IConfiguration config, ILogger<GeoIpService> logger)
    {
        _logger = logger;
        _dbPath = config["GeoIp:MmdbPath"];
        TryLoadReader();
    }

    public bool IsAvailable => _reader != null;

    /// <summary>
    /// Reloads the MMDB reader from disk. Called by <see cref="MmdbUpdateService"/>
    /// after a new database file has been downloaded.
    /// </summary>
    public void ReloadDatabase()
    {
        lock (_lock)
        {
            _reader?.Dispose();
            _reader = null;
            TryLoadReader();
        }
    }

    private void TryLoadReader()
    {
        if (_dbPath != null && File.Exists(_dbPath))
        {
            try
            {
                _reader = new Reader(_dbPath, FileAccessMode.Memory);
                _logger.LogInformation("GeoIP database loaded from {Path}", _dbPath);
            }
            catch (Exception ex)
            {
                _logger.LogWarning(ex, "Failed to load GeoIP database from {Path}", _dbPath);
            }
        }
        else
        {
            _logger.LogWarning("GeoIP database not found at '{Path}'. Geo lookups will be unavailable.", _dbPath ?? "(not configured)");
        }
    }

    public GeoIpResult? Lookup(string ipString)
    {
        if (_reader == null) return null;
        if (!IPAddress.TryParse(ipString, out var ip)) return null;

        if (IsPrivateIp(ip)) return null;

        try
        {
            Reader reader;
            lock (_lock) { reader = _reader!; }
            if (reader == null) return null;

            var record = reader.Find<Dictionary<string, object?>>(ip);
            if (record == null) return null;

            // IPinfo Lite MMDB format:
            // { "country_code": "AU", "country": "Australia", "continent_code": "OC",
            //   "continent": "Oceania", "asn": "AS13335", "as_name": "Cloudflare, Inc.",
            //   "as_domain": "cloudflare.com" }

            record.TryGetValue("country_code", out var countryCode);
            record.TryGetValue("country", out var country);
            record.TryGetValue("continent_code", out var continentCode);
            record.TryGetValue("continent", out var continent);
            record.TryGetValue("asn", out var asn);
            record.TryGetValue("as_name", out var asName);
            record.TryGetValue("as_domain", out var asDomain);

            var cc = countryCode as string;
            if (string.IsNullOrEmpty(cc)) return null;

            return new GeoIpResult
            {
                CountryCode = cc.Length > 2 ? cc[..2] : cc,
                CountryName = country as string,
                ContinentCode = continentCode as string,
                Continent = continent as string,
                Asn = asn?.ToString(),
                AsName = asName as string,
                AsDomain = asDomain as string
            };
        }
        catch
        {
            return null;
        }
    }

    private static bool IsPrivateIp(IPAddress ip)
    {
        if (ip.AddressFamily == System.Net.Sockets.AddressFamily.InterNetworkV6)
            return ip.IsIPv6LinkLocal || ip.IsIPv6SiteLocal || IPAddress.IsLoopback(ip);

        var bytes = ip.GetAddressBytes();
        return bytes[0] switch
        {
            10 => true,
            127 => true,
            172 => bytes[1] >= 16 && bytes[1] <= 31,
            192 => bytes[1] == 168,
            169 => bytes[1] == 254,
            _ => false
        };
    }

    public void Dispose()
    {
        _reader?.Dispose();
    }
}

public class GeoIpResult
{
    public string CountryCode { get; set; } = "??";
    public string? CountryName { get; set; }
    public string? ContinentCode { get; set; }
    public string? Continent { get; set; }
    public string? Asn { get; set; }
    public string? AsName { get; set; }
    public string? AsDomain { get; set; }
}
