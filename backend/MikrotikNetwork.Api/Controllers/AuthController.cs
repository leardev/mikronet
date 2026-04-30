using System.IdentityModel.Tokens.Jwt;
using System.Security.Claims;
using System.Text;
using Microsoft.AspNetCore.Authorization;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using Microsoft.IdentityModel.Tokens;
using MikrotikNetwork.Api.Data;
using MikrotikNetwork.Api.Models;
using MikrotikNetwork.Api.Services;

namespace MikrotikNetwork.Api.Controllers;

[ApiController]
[Route("api/v1/[controller]")]
public class AuthController(AppDbContext db, IConfiguration configuration) : ControllerBase
{
    /// <summary>
    /// Returns the current authentication status and user info.
    /// Always accessible (no auth required).
    /// </summary>
    [HttpGet("status")]
    [AllowAnonymous]
    public async Task<ActionResult<AuthStatusDto>> GetStatus()
    {
        var settings = await db.AppSettings
            .Where(s => s.Key.StartsWith("oidc."))
            .ToDictionaryAsync(s => s.Key, s => s.Value);

        var oidcEnabled = settings.GetValueOrDefault(AuthConstants.OidcEnabledKey) == "true";
        var testJwtKey = configuration["TestJwtKey"] ?? Environment.GetEnvironmentVariable("TEST_JWT_KEY");
        var authRequired = oidcEnabled || !string.IsNullOrEmpty(testJwtKey);

        var isAuthenticated = User.Identity?.IsAuthenticated == true;
        var username = User.FindFirst(ClaimTypes.Name)?.Value
                       ?? User.FindFirst("preferred_username")?.Value
                       ?? User.FindFirst("name")?.Value;
        var isAdmin = User.IsInRole(AuthConstants.AdminRole);
        var isViewer = User.IsInRole(AuthConstants.ViewerRole);

        string role;
        if (isAdmin) role = AuthConstants.AdminRole;
        else if (isViewer) role = AuthConstants.ViewerRole;
        else if (!authRequired) role = AuthConstants.AdminRole; // bootstrap mode
        else role = "none";

        return Ok(new AuthStatusDto(
            AuthEnabled: authRequired,
            Authenticated: isAuthenticated || !authRequired,
            Username: username,
            Role: role,
            Authority: settings.GetValueOrDefault(AuthConstants.OidcAuthorityKey),
            ClientId: settings.GetValueOrDefault(AuthConstants.OidcClientIdKey)
        ));
    }

    /// <summary>
    /// Returns OIDC configuration for the frontend login flow.
    /// Always accessible so the frontend can discover the OIDC provider.
    /// </summary>
    [HttpGet("oidc-config")]
    [AllowAnonymous]
    public async Task<ActionResult<OidcFrontendConfigDto>> GetOidcConfig()
    {
        var settings = await db.AppSettings
            .Where(s => s.Key.StartsWith("oidc."))
            .ToDictionaryAsync(s => s.Key, s => s.Value);

        var enabled = settings.GetValueOrDefault(AuthConstants.OidcEnabledKey) == "true";
        var authority = settings.GetValueOrDefault(AuthConstants.OidcAuthorityKey);
        var clientId = settings.GetValueOrDefault(AuthConstants.OidcClientIdKey);

        return Ok(new OidcFrontendConfigDto(
            Enabled: enabled,
            Authority: authority,
            ClientId: clientId
        ));
    }

    /// <summary>
    /// Returns the full OIDC configuration (admin only).
    /// </summary>
    [HttpGet("oidc-config/admin")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<OidcConfigDto>> GetAdminOidcConfig()
    {
        var settings = await db.AppSettings
            .Where(s => s.Key.StartsWith("oidc."))
            .ToDictionaryAsync(s => s.Key, s => s.Value);

        return Ok(new OidcConfigDto(
            Enabled: settings.GetValueOrDefault(AuthConstants.OidcEnabledKey) == "true",
            Authority: settings.GetValueOrDefault(AuthConstants.OidcAuthorityKey),
            ClientId: settings.GetValueOrDefault(AuthConstants.OidcClientIdKey),
            AdminGroups: settings.GetValueOrDefault(AuthConstants.OidcAdminGroupsKey),
            ViewerGroups: settings.GetValueOrDefault(AuthConstants.OidcViewerGroupsKey),
            GroupsClaim: settings.GetValueOrDefault(AuthConstants.OidcGroupsClaimKey, "groups")
        ));
    }

    /// <summary>
    /// Updates the OIDC configuration (admin only).
    /// </summary>
    [HttpPut("oidc-config")]
    [Authorize(Policy = AuthConstants.AdminPolicy)]
    public async Task<ActionResult<OidcConfigDto>> UpdateOidcConfig(OidcConfigUpdateDto dto)
    {
        if (dto.Enabled.HasValue)
            await UpsertAsync(AuthConstants.OidcEnabledKey, dto.Enabled.Value ? "true" : "false");
        if (dto.Authority != null)
            await UpsertAsync(AuthConstants.OidcAuthorityKey, dto.Authority);
        if (dto.ClientId != null)
            await UpsertAsync(AuthConstants.OidcClientIdKey, dto.ClientId);
        if (dto.AdminGroups != null)
            await UpsertAsync(AuthConstants.OidcAdminGroupsKey, dto.AdminGroups);
        if (dto.ViewerGroups != null)
            await UpsertAsync(AuthConstants.OidcViewerGroupsKey, dto.ViewerGroups);
        if (dto.GroupsClaim != null)
            await UpsertAsync(AuthConstants.OidcGroupsClaimKey, dto.GroupsClaim);

        await db.SaveChangesAsync();

        var settings = await db.AppSettings
            .Where(s => s.Key.StartsWith("oidc."))
            .ToDictionaryAsync(s => s.Key, s => s.Value);

        return Ok(new OidcConfigDto(
            Enabled: settings.GetValueOrDefault(AuthConstants.OidcEnabledKey) == "true",
            Authority: settings.GetValueOrDefault(AuthConstants.OidcAuthorityKey),
            ClientId: settings.GetValueOrDefault(AuthConstants.OidcClientIdKey),
            AdminGroups: settings.GetValueOrDefault(AuthConstants.OidcAdminGroupsKey),
            ViewerGroups: settings.GetValueOrDefault(AuthConstants.OidcViewerGroupsKey),
            GroupsClaim: settings.GetValueOrDefault(AuthConstants.OidcGroupsClaimKey, "groups")
        ));
    }

    /// <summary>
    /// Generates a test JWT token. Only available when TEST_JWT_KEY is set (E2E testing).
    /// </summary>
    [HttpPost("test-token")]
    [AllowAnonymous]
    public ActionResult<TestTokenResponseDto> GenerateTestToken([FromBody] TestTokenRequestDto request)
    {
        var testJwtKey = configuration["TestJwtKey"] ?? Environment.GetEnvironmentVariable("TEST_JWT_KEY");
        if (string.IsNullOrEmpty(testJwtKey))
            return NotFound();

        var key = new SymmetricSecurityKey(Encoding.UTF8.GetBytes(testJwtKey.PadRight(32)));
        var creds = new SigningCredentials(key, SecurityAlgorithms.HmacSha256);

        var claims = new List<Claim>
        {
            new(ClaimTypes.Name, request.Username ?? "test-user"),
            new("preferred_username", request.Username ?? "test-user"),
        };

        // Add group claims
        if (request.Groups != null)
        {
            foreach (var group in request.Groups)
                claims.Add(new Claim("groups", group));
        }

        // Add role claims directly (for test convenience)
        if (request.Role != null)
        {
            claims.Add(new Claim(ClaimTypes.Role, request.Role));
            // Admin also gets viewer
            if (request.Role == AuthConstants.AdminRole)
                claims.Add(new Claim(ClaimTypes.Role, AuthConstants.ViewerRole));
        }

        var token = new JwtSecurityToken(
            issuer: "test-issuer",
            audience: "test-audience",
            claims: claims,
            expires: DateTime.UtcNow.AddHours(1),
            signingCredentials: creds
        );

        return Ok(new TestTokenResponseDto(new JwtSecurityTokenHandler().WriteToken(token)));
    }

    private async Task UpsertAsync(string key, string value)
    {
        var existing = await db.AppSettings.FindAsync(key);
        if (existing != null)
            existing.Value = value;
        else
            db.AppSettings.Add(new AppSetting { Key = key, Value = value });
    }
}

// DTOs for auth endpoints
public record AuthStatusDto(
    bool AuthEnabled,
    bool Authenticated,
    string? Username,
    string Role,
    string? Authority,
    string? ClientId
);

public record OidcFrontendConfigDto(
    bool Enabled,
    string? Authority,
    string? ClientId
);

public record TestTokenRequestDto(
    string? Username,
    string? Role,
    string[]? Groups
);

public record TestTokenResponseDto(string Token);
