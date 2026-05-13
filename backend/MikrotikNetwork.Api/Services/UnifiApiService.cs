using System.Net.Http.Headers;
using System.Text.Json;
using System.Text.Json.Serialization;
using MikrotikNetwork.Api.Dtos;

namespace MikrotikNetwork.Api.Services;

public class UnifiApiService(IHttpClientFactory httpClientFactory, ILogger<UnifiApiService> logger)
{
    private const string ApiPrefix = "/proxy/network/integration";
    private const int PageLimit = 200;

    private static readonly JsonSerializerOptions JsonOptions = new()
    {
        PropertyNameCaseInsensitive = true,
        DefaultIgnoreCondition = JsonIgnoreCondition.WhenWritingNull
    };

    public async Task<List<UnifiSiteDto>> GetSitesAsync(string apiHost, string apiKey, bool trustSelfSigned = false)
    {
        using var client = CreateClient(apiHost, apiKey, trustSelfSigned);
        var url = $"{ApiPrefix}/v1/sites?limit={PageLimit}";
        var response = await client.GetAsync(url);
        var body = await response.Content.ReadAsStringAsync();
        logger.LogDebug("GET {Url} → {Status}: {Body}", url, (int)response.StatusCode, Truncate(body));
        response.EnsureSuccessStatusCode();

        var json = JsonSerializer.Deserialize<PaginatedResponse<SiteApiModel>>(body, JsonOptions);
        return json?.Data?.Select(s => new UnifiSiteDto(s.Id ?? "", s.Name ?? s.InternalReference ?? "")).ToList() ?? [];
    }

    public async Task<List<DeviceApiModel>> GetDevicesAsync(string apiHost, string apiKey, string siteId, bool trustSelfSigned = false)
    {
        using var client = CreateClient(apiHost, apiKey, trustSelfSigned);
        var url = $"{ApiPrefix}/v1/sites/{Uri.EscapeDataString(siteId)}/devices?limit={PageLimit}";
        var response = await client.GetAsync(url);
        var body = await response.Content.ReadAsStringAsync();
        logger.LogDebug("GET {Url} → {Status}: {Body}", url, (int)response.StatusCode, Truncate(body));
        response.EnsureSuccessStatusCode();

        var json = JsonSerializer.Deserialize<PaginatedResponse<DeviceApiModel>>(body, JsonOptions);
        logger.LogInformation("UniFi devices: totalCount={Total}, returned={Count}", json?.TotalCount, json?.Data?.Count ?? 0);
        return json?.Data ?? [];
    }

    public async Task<DeviceStatsApiModel?> GetDeviceStatsAsync(string apiHost, string apiKey, string siteId, string deviceId, bool trustSelfSigned = false)
    {
        using var client = CreateClient(apiHost, apiKey, trustSelfSigned);
        var response = await client.GetAsync($"{ApiPrefix}/v1/sites/{Uri.EscapeDataString(siteId)}/devices/{Uri.EscapeDataString(deviceId)}/statistics/latest");
        if (!response.IsSuccessStatusCode) return null;

        return await response.Content.ReadFromJsonAsync<DeviceStatsApiModel>(JsonOptions);
    }

    public async Task<List<ClientApiModel>> GetClientsAsync(string apiHost, string apiKey, string siteId, bool trustSelfSigned = false)
    {
        using var client = CreateClient(apiHost, apiKey, trustSelfSigned);
        var url = $"{ApiPrefix}/v1/sites/{Uri.EscapeDataString(siteId)}/clients?limit={PageLimit}";
        var response = await client.GetAsync(url);
        var body = await response.Content.ReadAsStringAsync();
        logger.LogDebug("GET {Url} → {Status}: {Body}", url, (int)response.StatusCode, Truncate(body));
        response.EnsureSuccessStatusCode();

        var json = JsonSerializer.Deserialize<PaginatedResponse<ClientApiModel>>(body, JsonOptions);
        logger.LogInformation("UniFi clients: totalCount={Total}, returned={Count}", json?.TotalCount, json?.Data?.Count ?? 0);
        return json?.Data ?? [];
    }

    public async Task<ClientDetailApiModel?> GetClientDetailAsync(string apiHost, string apiKey, string siteId, string clientId, bool trustSelfSigned = false)
    {
        using var client = CreateClient(apiHost, apiKey, trustSelfSigned);
        var response = await client.GetAsync($"{ApiPrefix}/v1/sites/{Uri.EscapeDataString(siteId)}/clients/{Uri.EscapeDataString(clientId)}");
        if (!response.IsSuccessStatusCode) return null;

        return await response.Content.ReadFromJsonAsync<ClientDetailApiModel>(JsonOptions);
    }

    public async Task<List<NetworkApiModel>> GetNetworksAsync(string apiHost, string apiKey, string siteId, bool trustSelfSigned = false)
    {
        using var client = CreateClient(apiHost, apiKey, trustSelfSigned);
        var url = $"{ApiPrefix}/v1/sites/{Uri.EscapeDataString(siteId)}/networks?limit={PageLimit}";
        var response = await client.GetAsync(url);
        var body = await response.Content.ReadAsStringAsync();
        logger.LogDebug("GET {Url} → {Status}: {Body}", url, (int)response.StatusCode, Truncate(body));
        response.EnsureSuccessStatusCode();

        var json = JsonSerializer.Deserialize<PaginatedResponse<NetworkApiModel>>(body, JsonOptions);
        logger.LogInformation("UniFi networks: totalCount={Total}, returned={Count}", json?.TotalCount, json?.Data?.Count ?? 0);
        return json?.Data ?? [];
    }

    public async Task<List<WifiBroadcastApiModel>> GetWifiBroadcastsAsync(string apiHost, string apiKey, string siteId, bool trustSelfSigned = false)
    {
        using var client = CreateClient(apiHost, apiKey, trustSelfSigned);
        var url = $"{ApiPrefix}/v1/sites/{Uri.EscapeDataString(siteId)}/wifi/broadcasts?limit={PageLimit}";
        var response = await client.GetAsync(url);
        var body = await response.Content.ReadAsStringAsync();
        logger.LogDebug("GET {Url} → {Status}: {Body}", url, (int)response.StatusCode, Truncate(body));
        response.EnsureSuccessStatusCode();

        var json = JsonSerializer.Deserialize<PaginatedResponse<WifiBroadcastApiModel>>(body, JsonOptions);
        logger.LogInformation("UniFi WiFi broadcasts: totalCount={Total}, returned={Count}", json?.TotalCount, json?.Data?.Count ?? 0);
        return json?.Data ?? [];
    }

    public async Task<string> TestConnectionAsync(string apiHost, string apiKey, bool trustSelfSigned = false)
    {
        try
        {
            var sites = await GetSitesAsync(apiHost, apiKey, trustSelfSigned);
            return sites.Count > 0 ? "Connected" : "Error";
        }
        catch (Exception ex)
        {
            logger.LogWarning(ex, "UniFi connection test failed for {Host}", apiHost);
            return "Error";
        }
    }

    private HttpClient CreateClient(string apiHost, string apiKey, bool trustSelfSigned = false)
    {
        var clientName = trustSelfSigned ? "UnifiApiTrustSelfSigned" : "UnifiApi";
        var client = httpClientFactory.CreateClient(clientName);
        client.BaseAddress = new Uri(apiHost.TrimEnd('/'));
        client.Timeout = TimeSpan.FromSeconds(10);
        client.DefaultRequestHeaders.Accept.Add(new MediaTypeWithQualityHeaderValue("application/json"));
        client.DefaultRequestHeaders.Add("X-API-Key", apiKey);
        return client;
    }

    private static string Truncate(string s, int max = 2000) =>
        s.Length <= max ? s : s[..max] + "…";

    // === API response models (UniFi Network API v10.1.84) ===

    public class PaginatedResponse<T>
    {
        public int Offset { get; set; }
        public int Limit { get; set; }
        public int Count { get; set; }
        public int TotalCount { get; set; }
        public List<T>? Data { get; set; }
    }

    public class SiteApiModel
    {
        public string? Id { get; set; }
        public string? InternalReference { get; set; }
        public string? Name { get; set; }
    }

    public class DeviceApiModel
    {
        public string? Id { get; set; }
        public string? MacAddress { get; set; }
        public string? IpAddress { get; set; }
        public string? Name { get; set; }
        public string? Model { get; set; }
        public string? State { get; set; }
        public bool? Supported { get; set; }
        public string? FirmwareVersion { get; set; }
        public bool? FirmwareUpdatable { get; set; }
        public List<string>? Features { get; set; }
        public List<string>? Interfaces { get; set; }
    }

    public class DeviceStatsApiModel
    {
        public long? UptimeSec { get; set; }
        public string? LastHeartbeatAt { get; set; }
        public double? CpuUtilizationPct { get; set; }
        public double? MemoryUtilizationPct { get; set; }
        public UplinkStats? Uplink { get; set; }
    }

    public class UplinkStats
    {
        public long? TxRateBps { get; set; }
        public long? RxRateBps { get; set; }
    }

    public class ClientApiModel
    {
        public string? Type { get; set; }
        public string? Id { get; set; }
        public string? Name { get; set; }
        public string? ConnectedAt { get; set; }
        public string? IpAddress { get; set; }
        public string? MacAddress { get; set; }
    }

    public class ClientDetailApiModel
    {
        public string? Type { get; set; }
        public string? Id { get; set; }
        public string? Name { get; set; }
        public string? ConnectedAt { get; set; }
        public string? IpAddress { get; set; }
        public string? MacAddress { get; set; }
        public string? UplinkDeviceId { get; set; }
        public string? WifiTechnology { get; set; }
        public int? Channel { get; set; }
        public int? Rssi { get; set; }
        public int? Signal { get; set; }
        public long? TxBytes { get; set; }
        public long? RxBytes { get; set; }
        public long? TxRate { get; set; }
        public long? RxRate { get; set; }
        public int? WiredRateMbps { get; set; }
        public long? Uptime { get; set; }
    }

    public class NetworkApiModel
    {
        public string? Management { get; set; }
        public string? Id { get; set; }
        public string? Name { get; set; }
        public bool? Enabled { get; set; }
        public int? VlanId { get; set; }
        public bool? Default { get; set; }
    }

    public class WifiBroadcastApiModel
    {
        public string? Type { get; set; }
        public string? Id { get; set; }
        public string? Name { get; set; }
        public bool? Enabled { get; set; }
        public bool? HideName { get; set; }
        public bool? ClientIsolationEnabled { get; set; }
        public SecurityConfigModel? SecurityConfiguration { get; set; }
        public BroadcastDeviceFilterModel? BroadcastingDeviceFilter { get; set; }
        public List<double>? BroadcastingFrequenciesGHz { get; set; }
    }

    public class SecurityConfigModel
    {
        public string? Type { get; set; }
    }

    public class BroadcastDeviceFilterModel
    {
        public string? Type { get; set; }
    }
}
