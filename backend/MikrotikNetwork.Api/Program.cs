using Microsoft.AspNetCore.Authentication.JwtBearer;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Options;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Services;

var builder = WebApplication.CreateBuilder(args);

// Database
builder.Services.AddDbContext<AppDbContext>(options =>
    options.UseNpgsql(builder.Configuration.GetConnectionString("DefaultConnection")));

// HttpClient for UniFi API
builder.Services.AddHttpClient("UnifiApi")
    .ConfigurePrimaryHttpMessageHandler(() => new HttpClientHandler
    {
        ServerCertificateCustomValidationCallback = HttpClientHandler.DangerousAcceptAnyServerCertificateValidator
    });
builder.Services.AddHttpClient("FaviconProxy");
builder.Services.AddMemoryCache();
builder.Services.AddSingleton<UnifiApiService>();
builder.Services.AddSingleton<GeoIpService>();
builder.Services.AddSingleton<MacVendorService>();
builder.Services.AddSingleton<IconService>();

// Background services
builder.Services.AddSingleton<DevicePollingService>();
builder.Services.AddHostedService(sp => sp.GetRequiredService<DevicePollingService>());
builder.Services.AddHostedService<MmdbUpdateService>();
builder.Services.AddHostedService<DataRetentionService>();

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

// CORS — allow frontend dev server
builder.Services.AddCors(options =>
{
    options.AddDefaultPolicy(policy =>
    {
        policy.WithOrigins("http://localhost:5173")
              .AllowAnyHeader()
              .AllowAnyMethod();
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
    db.Database.Migrate();

    // Seed demo data for E2E tests when SEED_DEMO_DATA=true
    if (string.Equals(Environment.GetEnvironmentVariable("SEED_DEMO_DATA"), "true", StringComparison.OrdinalIgnoreCase))
    {
        DemoSeedService.Seed(db);
    }

    // Reclassify traffic entries that still have raw protocol/port labels (e.g. "TCP/3260")
    var unresolved = db.TrafficEntries
        .Where(t => t.Port != null && t.Application == t.Protocol + "/" + t.Port)
        .ToList();
    if (unresolved.Count > 0)
    {
        var updated = 0;
        foreach (var entry in unresolved)
        {
            var newApp = ApplicationClassifier.Classify(entry.Protocol, entry.Port, entry.DestinationIp);
            if (newApp != entry.Application)
            {
                entry.Application = newApp;
                updated++;
            }
        }
        if (updated > 0)
        {
            db.SaveChanges();
            Console.WriteLine($"[Startup] Reclassified {updated} traffic entries with updated port mappings");
        }
    }
}

app.UseCors();

// OpenAPI endpoint (always available — useful for debugging and agent context)
app.MapOpenApi();

app.UseHttpsRedirection();

// Authentication & authorization pipeline
app.UseAuthentication();
app.UseMiddleware<BootstrapAuthorizationMiddleware>();
app.UseAuthorization();

app.MapControllers();

app.Run();
