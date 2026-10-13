using Aspire.Hosting;
using Microsoft.Extensions.Logging;

namespace MikrotikNetwork.E2eTests.Infrastructure;

/// <summary>
/// Shared fixture that starts the Aspire-orchestrated app stack once per test collection.
/// Provides Playwright browser instances and the frontend base URL.
/// </summary>
public class AspireAppFixture : IAsyncLifetime
{
    private DistributedApplication? _app;
    private IPlaywright? _playwright;

    public IBrowser Browser { get; private set; } = null!;
    public string FrontendUrl { get; private set; } = string.Empty;
    public string BackendUrl { get; private set; } = string.Empty;
    public string TestJwtKey => "e2e-test-signing-key-mikrotik-network-2025";

    public async Task InitializeAsync()
    {
        using var cts = new CancellationTokenSource(TimeSpan.FromMinutes(5));

        // Start the Aspire AppHost
        var appHost = await DistributedApplicationTestingBuilder
            .CreateAsync<Projects.MikrotikNetwork_AppHost>(cancellationToken: cts.Token);

        appHost.Services.AddLogging(logging =>
        {
            logging.SetMinimumLevel(LogLevel.Debug);
            logging.AddFilter("Aspire.", LogLevel.Information);
        });

        _app = await appHost.BuildAsync(cts.Token);
        await _app.StartAsync(cts.Token);

        // Wait for resources to be healthy
        await _app.ResourceNotifications
            .WaitForResourceHealthyAsync("backend", cts.Token)
            .WaitAsync(TimeSpan.FromSeconds(120));

        await _app.ResourceNotifications
            .WaitForResourceHealthyAsync("frontend", cts.Token)
            .WaitAsync(TimeSpan.FromSeconds(120));

        // Resolve URLs
        FrontendUrl = _app.GetEndpoint("frontend", "http").ToString().TrimEnd('/');
        BackendUrl = _app.GetEndpoint("backend", "http").ToString().TrimEnd('/');

        // Start Playwright
        _playwright = await Playwright.CreateAsync();
        if (Environment.GetEnvironmentVariable("PW_WS") is { } ws) { Browser = await _playwright.Chromium.ConnectAsync(ws); return; } // TEMP-DEBUG
        Browser = await _playwright.Chromium.LaunchAsync(new BrowserTypeLaunchOptions
        {
            Headless = true
        });
    }

    public async Task DisposeAsync()
    {
        if (Browser is not null)
            await Browser.CloseAsync();

        _playwright?.Dispose();

        if (_app is not null)
            await _app.StopAsync();

        if (_app is IAsyncDisposable disposable)
            await disposable.DisposeAsync();
    }
}
