namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Background service that downloads and periodically refreshes the IPinfo Lite MMDB database.
/// Requires the "GeoIp:Token" configuration value (set via IPINFO_TOKEN env variable).
/// </summary>
public class MmdbUpdateService(
    IConfiguration config,
    GeoIpService geoIpService,
    ILogger<MmdbUpdateService> logger) : BackgroundService
{
    private static readonly TimeSpan UpdateInterval = TimeSpan.FromDays(7);
    private static readonly TimeSpan DownloadTimeout = TimeSpan.FromMinutes(5);

    protected override async Task ExecuteAsync(CancellationToken stoppingToken)
    {
        // Delay briefly to let the app finish starting
        await Task.Delay(TimeSpan.FromSeconds(2), stoppingToken);

        while (!stoppingToken.IsCancellationRequested)
        {
            await TryDownloadAsync(stoppingToken);

            await Task.Delay(UpdateInterval, stoppingToken);
        }
    }

    private async Task TryDownloadAsync(CancellationToken ct)
    {
        var dbPath = config["GeoIp:MmdbPath"];
        var token = config["GeoIp:Token"];

        if (string.IsNullOrEmpty(dbPath))
        {
            logger.LogWarning("GeoIp:MmdbPath not configured — skipping MMDB download");
            return;
        }

        if (string.IsNullOrEmpty(token))
        {
            logger.LogWarning("GeoIp:Token (IPINFO_TOKEN) not configured — skipping MMDB download");
            return;
        }

        // Skip download if file exists and was updated less than 7 days ago
        if (File.Exists(dbPath))
        {
            var age = DateTime.UtcNow - File.GetLastWriteTimeUtc(dbPath);
            if (age < UpdateInterval)
            {
                logger.LogInformation("MMDB database is {Age:F1} days old — next update in {Remaining:F1} days",
                    age.TotalDays, (UpdateInterval - age).TotalDays);
                return;
            }

            logger.LogInformation("MMDB database is {Age:F1} days old — updating", age.TotalDays);
        }

        var dir = Path.GetDirectoryName(dbPath);
        if (dir != null) Directory.CreateDirectory(dir);

        // Prefer the IPv6-only endpoint, falling back to the dual-stack one if unreachable
        string[] urls =
        [
            $"https://v6.ipinfo.io/data/ipinfo_lite.mmdb?token={token}",
            $"https://ipinfo.io/data/ipinfo_lite.mmdb?token={token}"
        ];

        using var http = new HttpClient { Timeout = DownloadTimeout };

        for (var i = 0; i < urls.Length; i++)
        {
            var url = urls[i];
            var isLastAttempt = i == urls.Length - 1;

            try
            {
                logger.LogInformation("Downloading IPinfo Lite MMDB from {Host}...", new Uri(url).Host);

                using var response = await http.GetAsync(url, ct);
                response.EnsureSuccessStatusCode();

                var tempPath = dbPath + ".tmp";
                await using (var stream = await response.Content.ReadAsStreamAsync(ct))
                await using (var fileStream = File.Create(tempPath))
                {
                    await stream.CopyToAsync(fileStream, ct);
                }

                File.Move(tempPath, dbPath, overwrite: true);
                logger.LogInformation("IPinfo Lite MMDB downloaded to {Path}", dbPath);

                geoIpService.ReloadDatabase();
                return;
            }
            catch (Exception ex) when (!isLastAttempt)
            {
                logger.LogWarning(ex, "Failed to download IPinfo Lite MMDB from {Host} — retrying via fallback", new Uri(url).Host);
            }
            catch (Exception ex)
            {
                logger.LogWarning(ex, "Failed to download IPinfo Lite MMDB");
            }
        }
    }
}
