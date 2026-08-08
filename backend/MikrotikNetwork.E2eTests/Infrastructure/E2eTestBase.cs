namespace MikrotikNetwork.E2eTests.Infrastructure;

/// <summary>
/// Base class for all e2e tests. Provides page creation, auth, and common assertions.
/// </summary>
public abstract class E2eTestBase : IAsyncLifetime
{
    protected readonly AspireAppFixture App;
    protected IPage Page { get; private set; } = null!;
    protected IBrowserContext Context { get; private set; } = null!;

    protected E2eTestBase(AspireAppFixture app)
    {
        App = app;
    }

    public virtual async Task InitializeAsync()
    {
        Context = await App.Browser.NewContextAsync(GetContextOptions());
        Page = await Context.NewPageAsync();
        await Authenticate();
    }

    public virtual async Task DisposeAsync()
    {
        await Page.CloseAsync();
        await Context.DisposeAsync();
    }

    protected virtual BrowserNewContextOptions GetContextOptions() => new()
    {
        BaseURL = App.FrontendUrl,
        IgnoreHTTPSErrors = true,
    };

    protected async Task Authenticate()
    {
        var token = await FetchTestToken("e2e-admin", "admin");

        // Navigate to frontend and inject token into localStorage
        await Page.GotoAsync("/");
        await Page.EvaluateAsync($"localStorage.setItem('test_jwt_token', '{token}')");
        await Page.ReloadAsync();
    }

    protected async Task AuthenticateAsViewer()
    {
        var token = await FetchTestToken("e2e-viewer", "viewer");
        await Page.EvaluateAsync($"localStorage.setItem('test_jwt_token', '{token}')");
        await Page.ReloadAsync();
    }

    private async Task<string> FetchTestToken(string username, string role)
    {
        const int maxAttempts = 3;
        Exception? lastEx = null;

        for (int attempt = 1; attempt <= maxAttempts; attempt++)
        {
            try
            {
                var response = await Page.APIRequest.PostAsync(
                    $"{App.BackendUrl}/api/v1/auth/test-token",
                    new APIRequestContextOptions
                    {
                        DataObject = new { username, role }
                    });

                if (!response.Ok)
                {
                    var text = await response.TextAsync();
                    throw new InvalidOperationException(
                        $"test-token returned HTTP {response.Status}: {text}");
                }

                var body = await response.JsonAsync();
                return body?.GetProperty("token").GetString()
                    ?? throw new InvalidOperationException("test-token response had no 'token' field");
            }
            catch (Exception ex) when (attempt < maxAttempts)
            {
                lastEx = ex;
                await Task.Delay(TimeSpan.FromSeconds(2 * attempt));
            }
        }

        throw new InvalidOperationException(
            $"Failed to obtain test token after {maxAttempts} attempts", lastEx);
    }

    protected async Task WaitForLoading()
    {
        // Wait for any spinners/skeletons to disappear; swallow timeout in case of persistent
        // loading states (e.g. Devices page with no real device connected in CI)
        try
        {
            await Page.WaitForFunctionAsync(@"() => {
                const spinners = document.querySelectorAll('[class*=""spinner""], [class*=""skeleton""], [class*=""loading""]');
                return spinners.length === 0 || [...spinners].every(el => getComputedStyle(el).display === 'none');
            }", null, new PageWaitForFunctionOptions { Timeout = 10000 });
        }
        catch (TimeoutException) { /* ignore — page may have persistent loading indicators */ }
    }

    protected async Task NavigateTo(string path)
    {
        await Page.GotoAsync(path);
        await WaitForLoading();
    }

    /// <summary>
    /// Clicks a Settings tab button and waits until it is actually active. The tab lives in the URL
    /// query string, so the router update is applied asynchronously and the new panel is not in the
    /// DOM immediately after the click returns.
    /// </summary>
    protected async Task ClickSettingsTab(string name)
    {
        var tab = Page.GetByRole(AriaRole.Button, new() { Name = name, Exact = true });
        await tab.ClickAsync();
        await Expect(tab).ToHaveClassAsync(new Regex("tabActive"));
    }

    protected async Task NavigateMobile(string linkName)
    {
        // Open hamburger menu (use Force in case sidebar overlay is covering it)
        var hamburger = Page.Locator("header button").First;
        await hamburger.ClickAsync(new() { Force = true });
        await Page.WaitForTimeoutAsync(300);

        // Ensure sidebar is open
        var openSidebar = Page.Locator("[class*='sidebarMobileOpen']");
        if (await openSidebar.CountAsync() == 0)
        {
            // Sidebar didn't open, try clicking again
            await hamburger.ClickAsync(new() { Force = true });
            await Page.WaitForTimeoutAsync(300);
        }

        // Click the link
        await Page.GetByRole(AriaRole.Link, new() { Name = linkName }).ClickAsync();
        await WaitForLoading();
        await Page.WaitForTimeoutAsync(300);
    }

    protected async Task AssertNoHorizontalOverflow()
    {
        var hasOverflow = await Page.EvaluateAsync<bool>(@"() => {
            return document.documentElement.scrollWidth > document.documentElement.clientWidth;
        }");
        Assert.False(hasOverflow, "Page has horizontal overflow");
    }

    protected async Task AssertPageRendered()
    {
        var main = Page.Locator("main");
        await Expect(main).ToBeVisibleAsync();
        var text = await main.TextContentAsync();
        Assert.False(string.IsNullOrWhiteSpace(text), "Main element has no text content");
    }

    /// <summary>
    /// Case-insensitive substring assertion. Passing a <see cref="Regex"/> with
    /// <see cref="RegexOptions.IgnoreCase"/> alone is not enough: the .NET client always sends
    /// <c>ignoreCase: false</c> when no options object is supplied, and the browser-side matcher
    /// then strips the "i" flag again. The assertion option must be set explicitly.
    /// </summary>
    protected static Task ExpectToContainTextIgnoreCase(ILocator locator, string pattern) =>
        Expect(locator).ToContainTextAsync(
            new Regex(pattern, RegexOptions.IgnoreCase),
            new() { IgnoreCase = true });

    protected static ILocatorAssertions Expect(ILocator locator) =>
        Assertions.Expect(locator);

    protected static IPageAssertions Expect(IPage page) =>
        Assertions.Expect(page);
}
