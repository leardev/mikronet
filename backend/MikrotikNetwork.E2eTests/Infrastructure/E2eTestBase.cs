namespace MikrotikNetwork.E2eTests.Infrastructure;

/// <summary>
/// Base class for all e2e tests. Provides page creation, auth, and common assertions.
/// </summary>
public abstract class E2eTestBase : IAsyncLifetime, IClassFixture<AspireAppFixture>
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
        var options = GetContextOptions();
        // CI runners have no GPU: WebGL is software-rendered, and the map's animated globe alone kept
        // the main thread busy enough to time out clicks. With reduced motion the app stops animating.
        options.ReducedMotion ??= ReducedMotion.Reduce;
        Context = await App.Browser.NewContextAsync(options);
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
        var token = await App.GetTokenAsync("e2e-admin", "admin");

        // Seeded before the app's scripts run, so the first page load is already signed in;
        // a token set later (AuthenticateAsViewer) is left alone
        await Context.AddInitScriptAsync(
            $"if (!localStorage.getItem('test_jwt_token')) localStorage.setItem('test_jwt_token', '{token}')");
        await Page.GotoAsync("/");
    }

    protected async Task AuthenticateAsViewer()
    {
        var token = await App.GetTokenAsync("e2e-viewer", "viewer");
        await Page.EvaluateAsync($"localStorage.setItem('test_jwt_token', '{token}')");
        await Page.ReloadAsync();
    }

    protected async Task WaitForLoading(float timeoutMs = 10000)
    {
        // Wait for any spinners/skeletons to disappear; swallow timeout in case of persistent
        // loading states (e.g. Devices page with no real device connected in CI)
        try
        {
            await Page.WaitForFunctionAsync(@"() => {
                const spinners = document.querySelectorAll('[class*=""spinner""], [class*=""skeleton""], [class*=""loading""]');
                return spinners.length === 0 || [...spinners].every(el => getComputedStyle(el).display === 'none');
            }", null, new PageWaitForFunctionOptions { Timeout = timeoutMs });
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
        var tab = Page.GetByRole(AriaRole.Tab, new() { Name = name, Exact = true });
        await tab.ClickAsync();
        await Expect(tab).ToHaveAttributeAsync("aria-selected", "true");
    }

    protected async Task NavigateMobile(string linkName)
    {
        // The hamburger toggles, so it is only clicked while the menu is closed, and then the test
        // waits for the open state. A blind second click after a fixed delay closes the menu again
        // whenever a busy runner handles the first click late, leaving the links off-screen.
        const string openSelector = "[class*='sidebarMobileOpen']";
        var hamburger = Page.Locator("header button").First;
        if (await Page.Locator(openSelector).CountAsync() == 0)
        {
            // Force in case the sidebar overlay is covering it
            await hamburger.ClickAsync(new() { Force = true });
            try
            {
                await Page.WaitForSelectorAsync(openSelector, new() { Timeout = 5000 });
            }
            catch (TimeoutException)
            {
                // The click itself was lost (not merely slow): try once more
                await hamburger.ClickAsync(new() { Force = true });
                await Page.WaitForSelectorAsync(openSelector);
            }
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
