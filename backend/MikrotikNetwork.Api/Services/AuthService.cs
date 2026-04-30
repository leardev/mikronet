using System.IdentityModel.Tokens.Jwt;
using System.Security.Claims;
using System.Text;
using Microsoft.AspNetCore.Authentication;
using Microsoft.AspNetCore.Authentication.JwtBearer;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Options;
using Microsoft.IdentityModel.Tokens;
using MikrotikNetwork.Api.Data;

namespace MikrotikNetwork.Api.Services;

/// <summary>
/// Manages OIDC configuration stored in AppSettings and provides dynamic JWT validation.
/// When no OIDC provider is configured, authentication is bypassed (bootstrap mode).
/// </summary>
public static class AuthConstants
{
    public const string AdminPolicy = "Admin";
    public const string ViewerPolicy = "Viewer";
    public const string AdminRole = "admin";
    public const string ViewerRole = "viewer";

    // AppSetting keys
    public const string OidcEnabledKey = "oidc.enabled";
    public const string OidcAuthorityKey = "oidc.authority";
    public const string OidcClientIdKey = "oidc.clientId";
    public const string OidcAdminGroupsKey = "oidc.adminGroups";
    public const string OidcViewerGroupsKey = "oidc.viewerGroups";
    public const string OidcGroupsClaimKey = "oidc.groupsClaim";
}

/// <summary>
/// DTO for OIDC configuration.
/// </summary>
public record OidcConfigDto(
    bool Enabled,
    string? Authority,
    string? ClientId,
    string? AdminGroups,
    string? ViewerGroups,
    string GroupsClaim
);

public record OidcConfigUpdateDto(
    bool? Enabled,
    string? Authority,
    string? ClientId,
    string? AdminGroups,
    string? ViewerGroups,
    string? GroupsClaim
);

/// <summary>
/// Dynamically configures JWT Bearer options by reading OIDC settings from the database.
/// This allows the OIDC provider to be configured at runtime via the Settings UI.
/// </summary>
public class DynamicJwtBearerEvents : JwtBearerEvents
{
    public override async Task TokenValidated(TokenValidatedContext context)
    {
        var db = context.HttpContext.RequestServices.GetRequiredService<AppDbContext>();
        var settings = await db.AppSettings
            .Where(s => s.Key.StartsWith("oidc."))
            .ToDictionaryAsync(s => s.Key, s => s.Value);

        var groupsClaim = settings.GetValueOrDefault(AuthConstants.OidcGroupsClaimKey, "groups");
        var adminGroupsCsv = settings.GetValueOrDefault(AuthConstants.OidcAdminGroupsKey, "");
        var viewerGroupsCsv = settings.GetValueOrDefault(AuthConstants.OidcViewerGroupsKey, "");

        var adminGroups = adminGroupsCsv.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries).ToHashSet(StringComparer.OrdinalIgnoreCase);
        var viewerGroups = viewerGroupsCsv.Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries).ToHashSet(StringComparer.OrdinalIgnoreCase);

        var identity = context.Principal?.Identity as ClaimsIdentity;
        if (identity == null) return;

        // Extract groups from the configured claim
        var userGroups = identity.FindAll(groupsClaim).Select(c => c.Value).ToList();
        // Also check the standard "groups" claim if different
        if (groupsClaim != "groups")
            userGroups.AddRange(identity.FindAll("groups").Select(c => c.Value));

        // Map groups to roles
        var isAdmin = userGroups.Any(g => adminGroups.Contains(g));
        var isViewer = userGroups.Any(g => viewerGroups.Contains(g));

        if (isAdmin)
            identity.AddClaim(new Claim(ClaimTypes.Role, AuthConstants.AdminRole));
        if (isViewer || isAdmin) // admins are also viewers
            identity.AddClaim(new Claim(ClaimTypes.Role, AuthConstants.ViewerRole));

        await base.TokenValidated(context);
    }
}

/// <summary>
/// Options monitor that dynamically reconfigures JWT Bearer authentication
/// based on the OIDC settings stored in the database.
/// </summary>
public class DynamicJwtBearerOptionsSetup : IConfigureNamedOptions<JwtBearerOptions>
{
    private readonly IServiceProvider _serviceProvider;
    private readonly IConfiguration _configuration;

    public DynamicJwtBearerOptionsSetup(IServiceProvider serviceProvider, IConfiguration configuration)
    {
        _serviceProvider = serviceProvider;
        _configuration = configuration;
    }

    public void Configure(string? name, JwtBearerOptions options)
    {
        if (name != JwtBearerDefaults.AuthenticationScheme) return;
        Configure(options);
    }

    public void Configure(JwtBearerOptions options)
    {
        // Read OIDC config from DB synchronously on startup / first request
        using var scope = _serviceProvider.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<AppDbContext>();

        Dictionary<string, string> settings;
        try
        {
            settings = db.AppSettings
                .Where(s => s.Key.StartsWith("oidc."))
                .ToDictionary(s => s.Key, s => s.Value);
        }
        catch
        {
            // DB may not be ready yet during startup
            settings = new();
        }

        var enabled = settings.GetValueOrDefault(AuthConstants.OidcEnabledKey) == "true";
        var authority = settings.GetValueOrDefault(AuthConstants.OidcAuthorityKey);
        var clientId = settings.GetValueOrDefault(AuthConstants.OidcClientIdKey);

        var testJwtKey = _configuration["TestJwtKey"]
                         ?? Environment.GetEnvironmentVariable("TEST_JWT_KEY");

        if (enabled && !string.IsNullOrEmpty(authority))
        {
            options.Authority = authority;
            options.Audience = clientId;
            options.RequireHttpsMetadata = false; // Allow HTTP for local dev
            options.TokenValidationParameters = new TokenValidationParameters
            {
                ValidateIssuer = true,
                ValidIssuer = authority,
                ValidateAudience = !string.IsNullOrEmpty(clientId),
                ValidAudience = clientId,
                ValidateLifetime = true,
                RoleClaimType = ClaimTypes.Role,
            };

            // If TEST_JWT_KEY is also set, accept both OIDC and test tokens
            if (!string.IsNullOrEmpty(testJwtKey))
            {
                var key = new SymmetricSecurityKey(Encoding.UTF8.GetBytes(testJwtKey.PadRight(32)));
                options.TokenValidationParameters.ValidIssuers = [authority, "test-issuer"];
                options.TokenValidationParameters.IssuerSigningKeys =
                [
                    key
                ];
                // Allow both OIDC (remote) and test (local key) validation
                options.TokenValidationParameters.ValidateIssuerSigningKey = true;
                // Must disable the metadata-based key resolution for test tokens
                options.Configuration = null;
                options.MetadataAddress = $"{authority}/.well-known/openid-configuration";
            }
        }
        else if (!string.IsNullOrEmpty(testJwtKey))
        {
            // Test-only mode: validate tokens signed with the test key
            var key = new SymmetricSecurityKey(Encoding.UTF8.GetBytes(testJwtKey.PadRight(32)));
            options.TokenValidationParameters = new TokenValidationParameters
            {
                ValidateIssuer = true,
                ValidIssuer = "test-issuer",
                ValidateAudience = true,
                ValidAudience = "test-audience",
                ValidateLifetime = true,
                IssuerSigningKey = key,
                ValidateIssuerSigningKey = true,
                RoleClaimType = ClaimTypes.Role,
            };
        }

        options.EventsType = typeof(DynamicJwtBearerEvents);
    }
}

/// <summary>
/// Authorization handler that bypasses authorization when OIDC is not configured (bootstrap mode).
/// Once OIDC is enabled, normal policy evaluation applies.
/// </summary>
public class BootstrapAuthorizationMiddleware
{
    private readonly RequestDelegate _next;

    public BootstrapAuthorizationMiddleware(RequestDelegate next)
    {
        _next = next;
    }

    public async Task InvokeAsync(HttpContext context)
    {
        // If user is already authenticated, proceed normally
        if (context.User.Identity?.IsAuthenticated == true)
        {
            await _next(context);
            return;
        }

        // Check if OIDC is configured or TEST_JWT_KEY is set
        var config = context.RequestServices.GetRequiredService<IConfiguration>();
        var testJwtKey = config["TestJwtKey"] ?? Environment.GetEnvironmentVariable("TEST_JWT_KEY");

        if (!string.IsNullOrEmpty(testJwtKey))
        {
            // Test mode with JWT key — auth is required
            await _next(context);
            return;
        }

        var db = context.RequestServices.GetRequiredService<AppDbContext>();
        var oidcEnabled = await db.AppSettings
            .Where(s => s.Key == AuthConstants.OidcEnabledKey)
            .Select(s => s.Value)
            .FirstOrDefaultAsync();

        if (oidcEnabled != "true")
        {
            // Bootstrap mode: no OIDC configured, grant full access
            var claims = new[]
            {
                new Claim(ClaimTypes.Role, AuthConstants.AdminRole),
                new Claim(ClaimTypes.Role, AuthConstants.ViewerRole),
                new Claim(ClaimTypes.Name, "bootstrap-user"),
            };
            context.User = new ClaimsPrincipal(new ClaimsIdentity(claims, "Bootstrap"));
        }

        await _next(context);
    }
}
