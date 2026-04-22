using Microsoft.EntityFrameworkCore;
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
builder.Services.AddSingleton<UnifiApiService>();
builder.Services.AddSingleton<GeoIpService>();
builder.Services.AddSingleton<MacVendorService>();

// Background services
builder.Services.AddHostedService<DevicePollingService>();

// Controllers
builder.Services.AddControllers();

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

// Auto-migrate in development
if (app.Environment.IsDevelopment())
{
    using var scope = app.Services.CreateScope();
    var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();
    db.Database.Migrate();
}

app.UseCors();
app.UseHttpsRedirection();
app.MapControllers();

// Download GeoIP database if missing (before services that need it start)
var geoIpPath = app.Configuration["GeoIp:MmdbPath"];
if (!string.IsNullOrEmpty(geoIpPath))
{
    var geoLogger = app.Services.GetRequiredService<ILoggerFactory>().CreateLogger("GeoIpDownload");
    await GeoIpService.EnsureDatabaseAsync(geoIpPath, geoLogger);
}

app.Run();
