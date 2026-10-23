using System.Threading.RateLimiting;
using Microsoft.AspNetCore.Authentication.JwtBearer;
using Microsoft.AspNetCore.DataProtection;
using Microsoft.AspNetCore.RateLimiting;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Options;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Services;
using MikrotikNetwork.Api.Services.Ids;

using MikrotikNetwork.Api.Services.Polling;

var builder = WebApplication.CreateBuilder(args);

// Database
builder.Services.AddDbContext<AppDbContext>(options =>
    options.UseNpgsql(builder.Configuration.GetConnectionString("DefaultConnection")));

// Data Protection (AES-256 credential encryption)
builder.Services.AddDataProtection()
    .PersistKeysToFileSystem(new DirectoryInfo(
        Environment.GetEnvironmentVariable("DPAPI_KEYS_PATH") ?? Path.Combine(AppContext.BaseDirectory, "keys")))
    .SetApplicationName("MikrotikNetwork");
builder.Services.AddSingleton<CredentialProtectionService>();

// HttpClient for UniFi API — SSL validation configured dynamically per-request. Polling runs
// every few seconds, so names resolve through the shared cache rather than once per connection.
builder.Services.AddHttpClient("UnifiApi")
    .ConfigurePrimaryHttpMessageHandler(() => new SocketsHttpHandler
    {
        ConnectCallback = CachedDnsResolver.ConnectAsync,
    });
builder.Services.AddHttpClient("UnifiApiTrustSelfSigned")
    .ConfigurePrimaryHttpMessageHandler(() => new SocketsHttpHandler
    {
        ConnectCallback = CachedDnsResolver.ConnectAsync,
        SslOptions = { RemoteCertificateValidationCallback = (_, _, _, _) => true },
    });
builder.Services.AddHttpClient("FaviconProxy", client => client.Timeout = TimeSpan.FromSeconds(5))
    .ConfigurePrimaryHttpMessageHandler(() => new SocketsHttpHandler
    {
        // Paired with the semaphore in IconsController (also 1) — musl libc's
        // getaddrinfo() is not safe under concurrent resolution of new hosts, so this
        // caps outbound sockets to Google's favicon service at 1, not just "low".
        MaxConnectionsPerServer = 1,
        PooledConnectionLifetime = TimeSpan.FromMinutes(5),
    });
builder.Services.AddHttpClient("WanLookup");
builder.Services.AddHttpClient("CloudflareIntel");
builder.Services.AddHttpClient("ThreatIntel", client =>
{
    client.Timeout = TimeSpan.FromMinutes(2);
    client.DefaultRequestHeaders.UserAgent.ParseAdd("MikroNet-IDS/1.0");
})
    // abuse.ch puts the Auth-Key in the URL path; the default request logging would print it
    .RemoveAllLoggers();
builder.Services.AddMemoryCache();
builder.Services.AddSingleton<ModuleSettings>();
builder.Services.AddSingleton<UnifiApiService>();
builder.Services.AddSingleton<GeoIpService>();
builder.Services.AddSingleton<MacVendorService>();
builder.Services.AddSingleton<IconService>();
builder.Services.AddScoped<CloudflareDomainIntelService>();

// SignalR for real-time updates
builder.Services.AddSignalR();

// Device pollers (extensible — add new IDevicePoller implementations here)
builder.Services.AddSingleton<IDevicePoller, RouterOsPoller>();
builder.Services.AddSingleton<IDevicePoller, TpLinkPoller>();
builder.Services.AddHttpClient("SwOsSwitch").ConfigurePrimaryHttpMessageHandler(() => new SocketsHttpHandler
{
    // SwOS has a minimal HTTP/1.0 server — disable connection pooling
    PooledConnectionLifetime = TimeSpan.Zero,
    MaxConnectionsPerServer = 1,
});
builder.Services.AddSingleton<IDevicePoller, SwOsPoller>();

// Background services
builder.Services.AddSingleton<DevicePollingService>();
builder.Services.AddHostedService(sp => sp.GetRequiredService<DevicePollingService>());
builder.Services.AddHostedService<MmdbUpdateService>();
builder.Services.AddHostedService<DataRetentionService>();
builder.Services.AddHostedService<FirmwareCheckService>();
builder.Services.AddHostedService<DnsSyslogListener>();
builder.Services.AddSingleton<AlertService>();
builder.Services.AddHostedService(sp => sp.GetRequiredService<AlertService>());
builder.Services.AddSingleton<ThreatIntelService>();
builder.Services.AddSingleton<IThreatIntelLookup>(sp => sp.GetRequiredService<ThreatIntelService>());
builder.Services.AddHostedService(sp => sp.GetRequiredService<ThreatIntelService>());
builder.Services.AddSingleton<ClientDirectory>();
builder.Services.AddSingleton<IdsRuleStore>();
builder.Services.AddSingleton<IdsService>();
builder.Services.AddHostedService(sp => sp.GetRequiredService<IdsService>());
builder.Services.AddSingleton<WatchdogDnsResolver>();
builder.Services.AddSingleton<WatchdogService>();
builder.Services.AddHostedService(sp => sp.GetRequiredService<WatchdogService>());
builder.Services.AddSingleton<RouterLogStreamService>();
builder.Services.AddHostedService(sp => sp.GetRequiredService<RouterLogStreamService>());
builder.Services.AddSingleton<NetworkReportService>();
builder.Services.AddHostedService(sp => sp.GetRequiredService<NetworkReportService>());

// Authentication — dynamic JWT Bearer (reads OIDC config from DB)
builder.Services.AddScoped<DynamicJwtBearerEvents>();
builder.Services.AddSingleton<IConfigureOptions<JwtBearerOptions>, DynamicJwtBearerOptionsSetup>();
builder.Services.AddAuthentication(JwtBearerDefaults.AuthenticationScheme)
    .AddJwtBearer();
builder.Services.AddAuthorization(options =>
{
    options.AddPolicy(AuthConstants.AdminPolicy, policy =>
        policy.RequireRole(AuthConstants.AdminRole));
    options.AddPolicy(AuthConstants.ViewerPolicy, policy =>
        policy.RequireRole(AuthConstants.ViewerRole, AuthConstants.AdminRole));
});

// Controllers
builder.Services.AddControllers();

// OpenAPI / Swagger
builder.Services.AddOpenApi();

// Rate limiting — per-client IP (disabled in test mode to allow E2E test throughput)
var isTestMode = !string.IsNullOrEmpty(
    builder.Configuration["TestJwtKey"] ?? Environment.GetEnvironmentVariable("TEST_JWT_KEY"));

builder.Services.AddRateLimiter(options =>
{
    options.RejectionStatusCode = StatusCodes.Status429TooManyRequests;
    options.AddPolicy("PerClient", httpContext =>
        isTestMode
            ? RateLimitPartition.GetNoLimiter<string>("test")
            : RateLimitPartition.GetFixedWindowLimiter(
                partitionKey: httpContext.Connection.RemoteIpAddress?.ToString() ?? "unknown",
                factory: _ => new FixedWindowRateLimiterOptions
                {
                    PermitLimit = 200,
                    Window = TimeSpan.FromMinutes(1),
                    QueueLimit = 0,
                }));
    options.GlobalLimiter = isTestMode
        ? PartitionedRateLimiter.Create<HttpContext, string>(
            _ => RateLimitPartition.GetNoLimiter<string>("test"))
        : PartitionedRateLimiter.Create<HttpContext, string>(httpContext =>
            RateLimitPartition.GetFixedWindowLimiter(
                partitionKey: httpContext.Connection.RemoteIpAddress?.ToString() ?? "unknown",
                factory: _ => new FixedWindowRateLimiterOptions
                {
                    PermitLimit = 600,
                    Window = TimeSpan.FromMinutes(1),
                    QueueLimit = 0,
                }));
});

// CORS — configurable origin (defaults to dev server)
var allowedOrigins = builder.Configuration.GetSection("Cors:Origins").Get<string[]>()
    ?? [Environment.GetEnvironmentVariable("CORS_ORIGIN") ?? "http://localhost:5173"];
builder.Services.AddCors(options =>
{
    options.AddDefaultPolicy(policy =>
    {
        policy.WithOrigins(allowedOrigins)
              .AllowAnyHeader()
              .AllowAnyMethod()
              .AllowCredentials();
    });
});

var app = builder.Build();

// Load application signature mappings for traffic classification
var signaturesPath = Path.Combine(AppContext.BaseDirectory, "Data", "app-signatures.json");
if (!File.Exists(signaturesPath))
    signaturesPath = Path.Combine(Directory.GetCurrentDirectory(), "Data", "app-signatures.json");
ApplicationClassifier.LoadSignatures(signaturesPath);

// Load icon domain mappings
var iconService = app.Services.GetRequiredService<IconService>();
iconService.LoadMappings(signaturesPath);

// Auto-migrate on startup
using (var scope = app.Services.CreateScope())
{
    var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
    db.Database.SetCommandTimeout(TimeSpan.FromMinutes(5));
    db.Database.Migrate();
    db.Database.SetCommandTimeout(null); // restore default

    // Seed demo data for E2E tests when SEED_DEMO_DATA=true
    if (string.Equals(Environment.GetEnvironmentVariable("SEED_DEMO_DATA"), "true", StringComparison.OrdinalIgnoreCase))
    {
        DemoSeedService.Seed(db);
    }

    // Background services must not run a first cycle with every module on before the switches are read
    app.Services.GetRequiredService<ModuleSettings>().Set(await ModuleSettings.LoadAsync(db));
}

// Reclassify traffic entries that still have raw protocol/port labels (e.g. "TCP/3260").
// Runs in the background instead of blocking startup: TrafficEntries has grown to tens of
// millions of rows (~20GB+), and this reclassification is a data-quality touch-up that isn't
// required before the app can start accepting requests. Use distinct protocol/port combos +
// server-side ExecuteUpdate to avoid loading all rows into memory.
_ = Task.Run(async () =>
{
    try
    {
        if (!app.Services.GetRequiredService<ModuleSettings>().Current.WritesTrafficEntries) return;
        using var scope = app.Services.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();

        var unresolvedCombos = await db.TrafficEntries
            .Where(t => t.Port != null && t.Application == t.Protocol + "/" + t.Port)
            .Select(t => new { t.Protocol, t.Port })
            .Distinct()
            .ToListAsync();
        if (unresolvedCombos.Count > 0)
        {
            var updated = 0;
            foreach (var combo in unresolvedCombos)
            {
                var oldApp = combo.Protocol + "/" + combo.Port;
                var newApp = ApplicationClassifier.Classify(combo.Protocol, combo.Port);
                if (newApp != oldApp)
                {
                    var count = await db.TrafficEntries
                        .Where(t => t.Application == oldApp)
                        .ExecuteUpdateAsync(s => s.SetProperty(t => t.Application, newApp));
                    updated += count;
                }
            }
            if (updated > 0)
            {
                Console.WriteLine($"[Startup] Reclassified {updated} traffic entries with updated port mappings");
            }
        }
    }
    catch (Exception ex)
    {
        Console.WriteLine($"[Startup] Background traffic reclassification failed: {ex.Message}");
    }
});

app.UseCors();

// Security headers
app.Use(async (context, next) =>
{
    context.Response.Headers["X-Content-Type-Options"] = "nosniff";
    context.Response.Headers["X-Frame-Options"] = "DENY";
    context.Response.Headers["Referrer-Policy"] = "strict-origin-when-cross-origin";
    context.Response.Headers["Permissions-Policy"] = "camera=(), microphone=(), geolocation=()";
    await next();
});

// Rate limiting
app.UseRateLimiter();

// OpenAPI endpoint (always available — useful for debugging and agent context)
app.MapOpenApi();

app.UseHttpsRedirection();

// Authentication & authorization pipeline
app.UseAuthentication();
app.UseMiddleware<BootstrapAuthorizationMiddleware>();
app.UseAuthorization();

app.MapControllers();
app.MapHub<NetworkHub>("/hubs/network");

// Migrate legacy Base64 credentials to DPAPI on startup
using (var migrationScope = app.Services.CreateScope())
{
    var credService = app.Services.GetRequiredService<CredentialProtectionService>();
    var migDb = migrationScope.ServiceProvider.GetRequiredService<AppDbContext>();

    var devicesToMigrate = migDb.Devices.Where(d => !d.EncryptedPassword.StartsWith("DPAPI:")).ToList();
    foreach (var d in devicesToMigrate)
        d.EncryptedPassword = credService.MigrateLegacy(d.EncryptedPassword);

    var configsToMigrate = migDb.UnifiConfigs.Where(c => !c.EncryptedApiKey.StartsWith("DPAPI:")).ToList();
    foreach (var c in configsToMigrate)
        c.EncryptedApiKey = credService.MigrateLegacy(c.EncryptedApiKey);

    if (devicesToMigrate.Count > 0 || configsToMigrate.Count > 0)
    {
        migDb.SaveChanges();
        Console.WriteLine($"[Startup] Migrated {devicesToMigrate.Count} device passwords and {configsToMigrate.Count} API keys from Base64 to DPAPI encryption");
    }
}

app.Run();
