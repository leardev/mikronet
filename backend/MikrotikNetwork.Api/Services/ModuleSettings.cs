using Microsoft.EntityFrameworkCore;
using MikrotikNetwork.Api.Data;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Sections of the app that can be switched off. A disabled module is hidden in the UI and the
/// background services stop collecting and storing the data only it needs.
/// </summary>
public static class AppModules
{
    public const string Clients = "clients";
    public const string Traffic = "traffic";
    public const string Connections = "connections";
    public const string Security = "security";
    public const string Map = "map";
    public const string Topology = "topology";
    public const string Dns = "dns";
    public const string Watchdog = "watchdog";
    public const string Logs = "logs";
    public const string Reports = "reports";

    public static readonly IReadOnlyList<string> All =
        [Clients, Traffic, Connections, Security, Map, Topology, Dns, Watchdog, Logs, Reports];

    public static string SettingKey(string module) => $"module.{module}.enabled";
}

/// <summary>Which modules are on, plus the data-collection decisions derived from that.</summary>
public sealed record ModuleState(IReadOnlySet<string> Disabled)
{
    public static readonly ModuleState AllEnabled = new(new HashSet<string>());

    public bool IsEnabled(string module) => !Disabled.Contains(module);

    public bool Clients => IsEnabled(AppModules.Clients);
    public bool Traffic => IsEnabled(AppModules.Traffic);
    public bool Connections => IsEnabled(AppModules.Connections);
    public bool Security => IsEnabled(AppModules.Security);
    public bool Map => IsEnabled(AppModules.Map);
    public bool Topology => IsEnabled(AppModules.Topology);
    public bool Dns => IsEnabled(AppModules.Dns);
    public bool Watchdog => IsEnabled(AppModules.Watchdog);
    public bool Logs => IsEnabled(AppModules.Logs);
    public bool Reports => IsEnabled(AppModules.Reports);

    /// <summary>The router's connection table feeds client rates, traffic history, live connections, IDS and geo data.</summary>
    public bool NeedsConnectionTable => Clients || Traffic || Connections || Security || Map || Reports;

    /// <summary>
    /// Per-flow details (geo, peer domain names, application classification). Clients alone only
    /// need per-client byte counts, so this is everything that looks at individual flows.
    /// </summary>
    public bool NeedsFlowDetails => Traffic || Connections || Security || Map || Reports;

    /// <summary>TrafficEntries back the traffic page, the map's country drill-down and the reports.</summary>
    public bool WritesTrafficEntries => Traffic || Map || Reports;

    public bool NeedsRouterLogStream => Logs || Security;

    public static ModuleState FromSettings(IReadOnlyDictionary<string, string> settings) =>
        new(AppModules.All
            .Where(m => settings.TryGetValue(AppModules.SettingKey(m), out var v) && v == "false")
            .ToHashSet(StringComparer.Ordinal));
}

/// <summary>
/// Cached module switches. Background loops read <see cref="Current"/> on every cycle, so the
/// state is re-read from the database at most every few seconds and immediately after a change.
/// </summary>
public sealed class ModuleSettings(IServiceScopeFactory scopeFactory, ILogger<ModuleSettings> logger)
{
    private static readonly TimeSpan MaxAge = TimeSpan.FromSeconds(10);

    private readonly SemaphoreSlim _refreshGate = new(1, 1);
    private volatile ModuleState _current = ModuleState.AllEnabled;
    private long _loadedAtTicks;

    /// <summary>The last loaded state without waiting; may be a few seconds old.</summary>
    public ModuleState Current
    {
        get
        {
            // Synchronous callers (UDP/log handlers) still trigger a background refresh when stale
            if (IsStale()) _ = GetAsync();
            return _current;
        }
    }

    public void Set(ModuleState state)
    {
        _current = state;
        Interlocked.Exchange(ref _loadedAtTicks, DateTime.UtcNow.Ticks);
    }

    public async ValueTask<ModuleState> GetAsync(CancellationToken ct = default)
    {
        if (!IsStale()) return _current;
        if (!await _refreshGate.WaitAsync(0, ct)) return _current;
        try
        {
            if (!IsStale()) return _current;
            using var scope = scopeFactory.CreateScope();
            var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
            Set(await LoadAsync(db, ct));
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            // Keep the previous state; retry after MaxAge
            logger.LogWarning(ex, "Module settings refresh failed");
            Interlocked.Exchange(ref _loadedAtTicks, DateTime.UtcNow.Ticks);
        }
        finally
        {
            _refreshGate.Release();
        }
        return _current;
    }

    public static async Task<ModuleState> LoadAsync(AppDbContext db, CancellationToken ct = default)
    {
        var settings = await db.AppSettings
            .Where(s => s.Key.StartsWith("module."))
            .ToDictionaryAsync(s => s.Key, s => s.Value, ct);
        return ModuleState.FromSettings(settings);
    }

    private bool IsStale() => DateTime.UtcNow.Ticks - Interlocked.Read(ref _loadedAtTicks) > MaxAge.Ticks;
}
