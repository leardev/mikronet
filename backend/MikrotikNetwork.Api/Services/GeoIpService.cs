using System.IO.Compression;
using System.Net;
using MaxMind.Db;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Performs local GeoIP lookups using an IPInfo MMDB (or MaxMind GeoLite2) database.
/// The MMDB file path is configured via "GeoIp:MmdbPath" setting.
/// </summary>
public sealed class GeoIpService : IDisposable
{
    private Reader? _reader;
    private readonly string? _dbPath;
    private readonly ILogger<GeoIpService> _logger;

    public GeoIpService(IConfiguration config, ILogger<GeoIpService> logger)
    {
        _logger = logger;
        _dbPath = config["GeoIp:MmdbPath"];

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
            _logger.LogWarning("GeoIP database not found at '{Path}'. Geo lookups will be unavailable. Download from ipinfo.io or MaxMind.", _dbPath ?? "(not configured)");
        }
    }

    public bool IsAvailable => _reader != null;

    /// <summary>
    /// Downloads the free DB-IP Lite Country MMDB if the file doesn't exist.
    /// Call before the service is resolved from DI.
    /// </summary>
    public static async Task EnsureDatabaseAsync(string dbPath, ILogger logger)
    {
        if (File.Exists(dbPath))
        {
            logger.LogInformation("GeoIP database already exists at {Path}", dbPath);
            return;
        }

        var dir = Path.GetDirectoryName(dbPath);
        if (dir != null) Directory.CreateDirectory(dir);

        // Try current month first, then previous month
        var now = DateTime.UtcNow;
        var months = new[] { now, now.AddMonths(-1) };

        using var http = new HttpClient { Timeout = TimeSpan.FromMinutes(2) };

        foreach (var month in months)
        {
            var url = $"https://download.db-ip.com/free/dbip-country-lite-{month:yyyy-MM}.mmdb.gz";
            try
            {
                logger.LogInformation("Downloading GeoIP database from {Url}...", url);
                using var response = await http.GetAsync(url);
                response.EnsureSuccessStatusCode();

                var tempPath = dbPath + ".tmp";
                await using (var gzStream = await response.Content.ReadAsStreamAsync())
                await using (var decompressed = new GZipStream(gzStream, CompressionMode.Decompress))
                await using (var fileStream = File.Create(tempPath))
                {
                    await decompressed.CopyToAsync(fileStream);
                }
                File.Move(tempPath, dbPath, overwrite: true);

                logger.LogInformation("GeoIP database downloaded to {Path}", dbPath);
                return;
            }
            catch (Exception ex)
            {
                logger.LogWarning(ex, "Failed to download GeoIP database from {Url}", url);
            }
        }

        logger.LogWarning("Could not download GeoIP database. Geo lookups will be unavailable.");
    }

    public GeoIpResult? Lookup(string ipString)
    {
        if (_reader == null) return null;
        if (!IPAddress.TryParse(ipString, out var ip)) return null;

        // Skip private/reserved IPs
        if (IsPrivateIp(ip)) return null;

        try
        {
            var record = _reader.Find<Dictionary<string, object?>>(ip);
            if (record == null) return null;

            // IPInfo format
            if (record.TryGetValue("country", out var country) && country is string countryStr)
            {
                record.TryGetValue("country_name", out var countryName);
                record.TryGetValue("asn", out var asn);
                record.TryGetValue("as_name", out var asName);
                // IPInfo may nest: try "as_organization" too
                record.TryGetValue("as_organization", out var asOrg);

                return new GeoIpResult
                {
                    CountryCode = countryStr.Length > 2 ? countryStr[..2] : countryStr,
                    CountryName = countryName as string,
                    Asn = asn?.ToString(),
                    AsOrganization = (asOrg ?? asName) as string
                };
            }

            // MaxMind GeoLite2 format
            if (record.TryGetValue("country", out var countryObj) && countryObj is Dictionary<string, object?> countryDict)
            {
                countryDict.TryGetValue("iso_code", out var isoCode);
                string? name = null;
                if (countryDict.TryGetValue("names", out var namesObj) && namesObj is Dictionary<string, object?> names)
                    name = names.GetValueOrDefault("en") as string;

                return new GeoIpResult
                {
                    CountryCode = isoCode as string ?? "??",
                    CountryName = name
                };
            }

            return null;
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
    public string? Asn { get; set; }
    public string? AsOrganization { get; set; }
}
