using System.Collections.Concurrent;
using System.Net.Http.Json;
using System.Text.Json;
using Aspire.Hosting;
using Microsoft.Extensions.Logging;

namespace MikrotikNetwork.E2eTests.Infrastructure;

/// <summary>
/// Gives each test class access to the app stack. Test classes run in parallel (one xUnit collection
/// each), so the Aspire stack, browser and test tokens live in a single shared instance that is
/// started by the first class and torn down when the last one finishes.
/// </summary>
public class AspireAppFixture : IAsyncLifetime
{
    private static readonly SemaphoreSlim Gate = new(1, 1);
    // A failed start is shared too, so the remaining classes fail fast instead of retrying it
    private static Task<SharedStack>? _starting;
    private static SharedStack? _shared;
    private static int _users;

    private SharedStack Stack => _shared ?? throw new InvalidOperationException("App stack is not running");

    public IBrowser Browser => Stack.Browser;
    public string FrontendUrl => Stack.FrontendUrl;
    public string BackendUrl => Stack.BackendUrl;

    /// <summary>JWT for a test user; issued once per user and role.</summary>
    public Task<string> GetTokenAsync(string username, string role) => Stack.GetTokenAsync(username, role);

    public async Task InitializeAsync()
    {
        await Gate.WaitAsync();
        try
        {
            _starting ??= SharedStack.StartAsync();
            _shared = await _starting;
            _users++;
        }
        finally { Gate.Release(); }
    }

    public async Task DisposeAsync()
    {
        await Gate.WaitAsync();
        try
        {
            if (--_users > 0 || _shared is null) return;
            await _shared.DisposeAsync();
            _shared = null;
            _starting = null;
        }
        finally { Gate.Release(); }
    }

    private sealed class SharedStack : IAsyncDisposable
    {
        private readonly ConcurrentDictionary<(string, string), Lazy<Task<string>>> _tokens = new();
        private DistributedApplication _app = null!;
        private IPlaywright _playwright = null!;
        private HttpClient _http = null!;

        public IBrowser Browser { get; private set; } = null!;
        public string FrontendUrl { get; private set; } = string.Empty;
        public string BackendUrl { get; private set; } = string.Empty;

        public static async Task<SharedStack> StartAsync()
        {
            using var cts = new CancellationTokenSource(TimeSpan.FromMinutes(5));
            var stack = new SharedStack();

            // Browser start overlaps with the app stack start
            var browserTask = StartBrowserAsync(stack);

            var appHost = await DistributedApplicationTestingBuilder.CreateAsync<Projects.MikrotikNetwork_AppHost>(
                ["--Frontend:Mode=preview"], cts.Token);
            appHost.Services.AddLogging(logging =>
            {
                logging.SetMinimumLevel(LogLevel.Debug);
                logging.AddFilter("Aspire.", LogLevel.Information);
            });

            stack._app = await appHost.BuildAsync(cts.Token);
            await stack._app.StartAsync(cts.Token);

            await stack._app.ResourceNotifications.WaitForResourceHealthyAsync("backend", cts.Token);
            // The frontend resource builds the production bundle before it starts serving
            await stack._app.ResourceNotifications.WaitForResourceHealthyAsync("frontend", cts.Token);

            stack.FrontendUrl = stack._app.GetEndpoint("frontend", "http").ToString().TrimEnd('/');
            stack.BackendUrl = stack._app.GetEndpoint("backend", "http").ToString().TrimEnd('/');
            stack._http = new HttpClient { BaseAddress = new Uri(stack.BackendUrl) };

            await browserTask;
            return stack;
        }

        private static async Task StartBrowserAsync(SharedStack stack)
        {
            stack._playwright = await Playwright.CreateAsync();
            stack.Browser = await stack._playwright.Chromium.LaunchAsync(new BrowserTypeLaunchOptions { Headless = true });
        }

        public Task<string> GetTokenAsync(string username, string role) =>
            _tokens.GetOrAdd((username, role), key => new Lazy<Task<string>>(() => FetchTokenAsync(key.Item1, key.Item2))).Value;

        private async Task<string> FetchTokenAsync(string username, string role)
        {
            const int maxAttempts = 3;
            for (var attempt = 1; ; attempt++)
            {
                try
                {
                    using var response = await _http.PostAsJsonAsync("/api/v1/auth/test-token", new { username, role });
                    if (!response.IsSuccessStatusCode)
                        throw new InvalidOperationException(
                            $"test-token returned HTTP {(int)response.StatusCode}: {await response.Content.ReadAsStringAsync()}");
                    var body = await response.Content.ReadFromJsonAsync<JsonElement>();
                    return body.GetProperty("token").GetString()
                        ?? throw new InvalidOperationException("test-token response had no 'token' field");
                }
                catch (Exception) when (attempt < maxAttempts)
                {
                    await Task.Delay(TimeSpan.FromSeconds(2 * attempt));
                }
            }
        }

        public async ValueTask DisposeAsync()
        {
            _http?.Dispose();
            if (Browser is not null) await Browser.CloseAsync();
            _playwright?.Dispose();
            if (_app is not null)
            {
                await _app.StopAsync();
                await _app.DisposeAsync();
            }
        }
    }
}
