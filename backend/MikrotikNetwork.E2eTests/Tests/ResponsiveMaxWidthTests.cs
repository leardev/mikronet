using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class ResponsiveMaxWidthTests : IAsyncLifetime
{
    private readonly AspireAppFixture _app;
    private IBrowserContext _context = null!;
    private IPage _page = null!;

    public ResponsiveMaxWidthTests(AspireAppFixture app)
    {
        _app = app;
    }

    public async Task InitializeAsync()
    {
        _context = await _app.Browser.NewContextAsync(new BrowserNewContextOptions
        {
            BaseURL = _app.FrontendUrl,
            IgnoreHTTPSErrors = true,
            ViewportSize = new ViewportSize { Width = 1920, Height = 1080 },
        });
        _page = await _context.NewPageAsync();

        // Authenticate
        var token = await FetchTestTokenAsync("e2e-admin", "admin");
        await _page.GotoAsync("/");
        await _page.EvaluateAsync($"localStorage.setItem('test_jwt_token', '{token}')");
        await _page.ReloadAsync();
    }

    private async Task<string> FetchTestTokenAsync(string username, string role)
    {
        const int maxAttempts = 3;
        Exception? lastEx = null;
        for (int attempt = 1; attempt <= maxAttempts; attempt++)
        {
            try
            {
                var response = await _page.APIRequest.PostAsync(
                    $"{_app.BackendUrl}/api/v1/auth/test-token",
                    new APIRequestContextOptions
                    {
                        DataObject = new { username, role }
                    });
                if (!response.Ok)
                {
                    var text = await response.TextAsync();
                    throw new InvalidOperationException($"test-token returned HTTP {response.Status}: {text}");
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
        throw new InvalidOperationException($"Failed to obtain test token after {maxAttempts} attempts", lastEx);
    }

    public async Task DisposeAsync()
    {
        await _page.CloseAsync();
        await _context.DisposeAsync();
    }

    public static TheoryData<string, string> AllPages => new()
    {
        { "Dashboard", "/" },
        { "Clients", "/clients" },
        { "Devices", "/devices" },
        { "Traffic", "/traffic" },
        { "DNS", "/dns" },
        { "Map", "/map" },
        { "Logs", "/logs" },
        { "Topology", "/topology" },
        { "Settings", "/settings" },
    };

    public static TheoryData<int> Viewports => new()
    {
        { 768 },
        { 1024 },
        { 1280 },
        { 1440 },
        { 1920 },
    };

    [Theory]
    [MemberData(nameof(AllPages))]
    public async Task NoHorizontalOverflowAtAllWidths(string name, string path)
    {
        int[] widths = [768, 1024, 1280, 1440, 1920];

        foreach (var width in widths)
        {
            await _page.SetViewportSizeAsync(width, 1080);
            await _page.GotoAsync(path);
            await WaitForContent();

            var hasOverflow = await _page.EvaluateAsync<bool>(@"() => {
                return document.documentElement.scrollWidth > document.documentElement.clientWidth;
            }");

            Assert.False(hasOverflow,
                $"{name} at {width}px: horizontal overflow detected (scrollWidth={await _page.EvaluateAsync<int>("() => document.documentElement.scrollWidth")}, clientWidth={width})");
        }
    }

    [Theory]
    [MemberData(nameof(AllPages))]
    public async Task MainContentRespectsMaxWidth(string name, string path)
    {
        int[] widths = [768, 1024, 1280, 1440, 1920];

        foreach (var width in widths)
        {
            await _page.SetViewportSizeAsync(width, 1080);
            await _page.GotoAsync(path);
            await WaitForContent();

            double mainWidth;
            try
            {
                mainWidth = await _page.EvaluateAsync<double>(
                    "() => { const m = document.querySelector('main'); return m ? m.getBoundingClientRect().width : -1; }");
            }
            catch (Exception)
            {
                continue;
            }
            if (mainWidth < 0) continue;

            Assert.True(mainWidth <= width,
                $"{name} at {width}px: main content width ({mainWidth}px) exceeds viewport width");
        }
    }

    [Theory]
    [MemberData(nameof(AllPages))]
    public async Task NoElementsExceedViewportWidth(string name, string path)
    {
        int[] widths = [768, 1024, 1440];

        foreach (var width in widths)
        {
            await _page.SetViewportSizeAsync(width, 1080);
            await _page.GotoAsync(path);
            await WaitForContent();

            // Find elements that exceed viewport, skipping those inside overflow containers
            var overflowingElements = await _page.EvaluateAsync<string[]>(@"(vw) => {
                const main = document.querySelector('main');
                if (!main) return [];
                function isInsideOverflowContainer(el) {
                    let parent = el.parentElement;
                    while (parent && parent !== main) {
                        const style = window.getComputedStyle(parent);
                        const ox = style.overflowX;
                        if (ox === 'auto' || ox === 'hidden' || ox === 'scroll') return true;
                        parent = parent.parentElement;
                    }
                    return false;
                }
                const results = [];
                for (const el of main.querySelectorAll('*')) {
                    const rect = el.getBoundingClientRect();
                    if (rect.width > 0 && rect.right > vw + 1) {
                        if (isInsideOverflowContainer(el)) continue;
                        const tag = el.tagName.toLowerCase();
                        const cls = el.className?.toString().slice(0, 60) || '';
                        results.push(`${tag}.${cls} (width=${Math.round(rect.width)}, right=${Math.round(rect.right)})`);
                    }
                }
                return [...new Set(results)].slice(0, 5);
            }", width);

            Assert.True(overflowingElements.Length == 0,
                $"{name} at {width}px: elements exceed viewport: {string.Join("; ", overflowingElements)}");
        }
    }

    [Theory]
    [MemberData(nameof(AllPages))]
    public async Task CardsAndGridsAdaptToWidth(string name, string path)
    {
        // At 768px, grid/flex containers should wrap or stack
        await _page.SetViewportSizeAsync(768, 1080);
        await _page.GotoAsync(path);
        await WaitForContent();

        // Check that no card/grid item overflows its parent
        var overflows = await _page.EvaluateAsync<int>(@"() => {
            let count = 0;
            const containers = document.querySelectorAll('[class*=""grid""], [class*=""stats""], [class*=""columns""]');
            for (const container of containers) {
                const parentRect = container.getBoundingClientRect();
                for (const child of container.children) {
                    const childRect = child.getBoundingClientRect();
                    if (childRect.width > 0 && childRect.right > parentRect.right + 2) {
                        count++;
                    }
                }
            }
            return count;
        }");

        Assert.True(overflows == 0,
            $"{name} at 768px: {overflows} child element(s) overflow their grid/stats container");
    }

    private async Task WaitForContent()
    {
        try
        {
            await _page.WaitForLoadStateAsync(LoadState.NetworkIdle,
                new PageWaitForLoadStateOptions { Timeout = 8000 });
        }
        catch (TimeoutException) { /* polling pages may never reach NetworkIdle */ }

        // Wait for spinners/skeletons to disappear; ignore timeout (e.g. no-device loading state in CI)
        try
        {
            await _page.WaitForFunctionAsync(@"() => {
                const spinners = document.querySelectorAll('[class*=""spinner""], [class*=""skeleton""], [class*=""loading""]');
                return spinners.length === 0 || [...spinners].every(el => getComputedStyle(el).display === 'none');
            }", null, new PageWaitForFunctionOptions { Timeout = 5000 });
        }
        catch (TimeoutException) { /* page may have persistent loading indicators (e.g. no device connected) */ }
    }
}
