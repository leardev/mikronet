using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class AuthRolesTests : E2eTestBase
{
    public AuthRolesTests(AspireAppFixture app) : base(app) { }

    [Fact]
    public async Task AdminCanAccessSettings()
    {
        var response = await Page.APIRequest.GetAsync(
            $"{App.BackendUrl}/api/v1/settings",
            new APIRequestContextOptions
            {
                Headers = await GetAuthHeaders("admin")
            });

        Assert.Equal(200, response.Status);
        var body = await response.TextAsync();
        Assert.Contains("dnsEnrichment", body);
    }

    [Fact]
    public async Task ViewerCannotAccessSettings()
    {
        var response = await Page.APIRequest.GetAsync(
            $"{App.BackendUrl}/api/v1/settings",
            new APIRequestContextOptions
            {
                Headers = await GetAuthHeaders("viewer")
            });

        Assert.Equal(403, response.Status);
    }

    [Fact]
    public async Task UnauthenticatedCannotAccessSettings()
    {
        var response = await Page.APIRequest.GetAsync(
            $"{App.BackendUrl}/api/v1/settings");

        Assert.Equal(401, response.Status);
    }

    [Fact]
    public async Task ViewerCanAccessDashboard()
    {
        var response = await Page.APIRequest.GetAsync(
            $"{App.BackendUrl}/api/v1/dashboard",
            new APIRequestContextOptions
            {
                Headers = await GetAuthHeaders("viewer")
            });

        Assert.Equal(200, response.Status);
    }

    [Fact]
    public async Task AdminCanAccessDashboard()
    {
        var response = await Page.APIRequest.GetAsync(
            $"{App.BackendUrl}/api/v1/dashboard",
            new APIRequestContextOptions
            {
                Headers = await GetAuthHeaders("admin")
            });

        Assert.Equal(200, response.Status);
    }

    [Fact]
    public async Task UnauthenticatedCannotAccessDashboard()
    {
        var response = await Page.APIRequest.GetAsync(
            $"{App.BackendUrl}/api/v1/dashboard");

        Assert.Equal(401, response.Status);
    }

    [Fact]
    public async Task ViewerCannotAccessOidcConfig()
    {
        var response = await Page.APIRequest.PutAsync(
            $"{App.BackendUrl}/api/v1/auth/oidc-config",
            new APIRequestContextOptions
            {
                Headers = await GetAuthHeaders("viewer"),
                DataObject = new { }
            });

        Assert.Equal(403, response.Status);
    }

    [Fact]
    public async Task AdminCanAccessOidcConfigAdmin()
    {
        var response = await Page.APIRequest.GetAsync(
            $"{App.BackendUrl}/api/v1/auth/oidc-config/admin",
            new APIRequestContextOptions
            {
                Headers = await GetAuthHeaders("admin")
            });

        Assert.Equal(200, response.Status);
        var body = await response.TextAsync();
        Assert.Contains("enabled", body);
        Assert.Contains("groupsClaim", body);
    }

    [Fact]
    public async Task AnyoneCanAccessAuthStatus()
    {
        var response = await Page.APIRequest.GetAsync(
            $"{App.BackendUrl}/api/v1/auth/status");

        Assert.Equal(200, response.Status);
        var body = await response.TextAsync();
        Assert.Contains("authEnabled", body);
    }

    [Fact]
    public async Task AuthStatusReflectsAdminRole()
    {
        var response = await Page.APIRequest.GetAsync(
            $"{App.BackendUrl}/api/v1/auth/status",
            new APIRequestContextOptions
            {
                Headers = await GetAuthHeaders("admin")
            });

        var body = await response.TextAsync();
        Assert.Contains("\"authenticated\"", body);
        Assert.Contains("\"admin\"", body);
        Assert.Contains("e2e-admin", body);
    }

    [Fact]
    public async Task AuthStatusReflectsViewerRole()
    {
        var response = await Page.APIRequest.GetAsync(
            $"{App.BackendUrl}/api/v1/auth/status",
            new APIRequestContextOptions
            {
                Headers = await GetAuthHeaders("viewer")
            });

        var body = await response.TextAsync();
        Assert.Contains("\"authenticated\"", body);
        Assert.Contains("\"viewer\"", body);
        Assert.Contains("e2e-viewer", body);
    }

    [Fact]
    public async Task AdminSeesSettingsInNav()
    {
        await NavigateTo("/");
        var settingsLink = Page.GetByRole(AriaRole.Link, new() { Name = "Settings" });
        await Expect(settingsLink).ToBeVisibleAsync(new() { Timeout = 5000 });
    }

    [Fact]
    public async Task ViewerDoesNotSeeSettingsInNav()
    {
        await AuthenticateAsViewer();
        await NavigateTo("/");

        var settingsLinks = Page.GetByRole(AriaRole.Link, new() { Name = "Settings" });
        Assert.Equal(0, await settingsLinks.CountAsync());
    }

    private async Task<Dictionary<string, string>> GetAuthHeaders(string role)
    {
        var username = role == "admin" ? "e2e-admin" : "e2e-viewer";
        var response = await Page.APIRequest.PostAsync(
            $"{App.BackendUrl}/api/v1/auth/test-token",
            new APIRequestContextOptions
            {
                DataObject = new { username, role }
            });

        var body = await response.JsonAsync();
        var token = body?.GetProperty("token").GetString()!;
        return new Dictionary<string, string>
        {
            ["Authorization"] = $"Bearer {token}"
        };
    }
}
