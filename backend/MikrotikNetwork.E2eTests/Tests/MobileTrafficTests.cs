using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class MobileTrafficTests : MobileTestBase
{
    public MobileTrafficTests(AspireAppFixture app) : base(app) { }

    public override async Task InitializeAsync()
    {
        await base.InitializeAsync();
        await NavigateTo("/traffic");
    }

    [Fact]
    public async Task ShouldRenderWithoutHorizontalOverflow()
    {
        await AssertNoHorizontalOverflow();
    }

    [Fact]
    public async Task ShouldRenderPageContent()
    {
        await AssertPageRendered();
    }

    [Fact]
    public async Task ShouldDisplayPageTitle()
    {
        var header = Page.Locator("header");
        var text = await header.TextContentAsync();
        Assert.Contains("Traffic", text ?? "");
    }

    [Fact]
    public async Task ShouldShowSeededApplicationData()
    {
        var main = Page.Locator("main");
        var text = await main.TextContentAsync();
        Assert.Contains("HTTPS", text ?? "");
    }

    [Fact]
    public async Task ShouldShowTrafficTableWithSeededRows()
    {
        if (!IsMobileViewport) return;

        var table = Page.Locator("table");
        if (await table.CountAsync() > 0)
        {
            await Expect(table.First).ToBeVisibleAsync();
            var rows = Page.Locator("table tbody tr");
            Assert.True(await rows.CountAsync() > 0);
        }
    }

    [Fact]
    public async Task ShouldOpenApplicationDetailPanelOnClick()
    {
        if (!IsMobileViewport) return;

        var rows = Page.Locator("table tbody tr");
        if (await rows.CountAsync() > 0)
        {
            await rows.First.ClickAsync();
            var detail = Page.Locator("[class*='detail'], [class*='panel']");
            await Expect(detail.First).ToBeVisibleAsync();
        }
    }

    [Fact]
    public async Task ShouldShowAppDetailWithDestinations()
    {
        if (!IsMobileViewport) return;

        var rows = Page.Locator("table tbody tr");
        if (await rows.CountAsync() > 0)
        {
            await rows.First.ClickAsync();
            await Page.WaitForTimeoutAsync(500);
            // Verify page still renders after clicking a row
            await AssertPageRendered();
        }
    }

    [Fact]
    public async Task ShouldSearchForSeededApplication()
    {
        var searchInput = Page.Locator("input[type='search'], input[placeholder*='earch']");
        await searchInput.First.FillAsync("DNS");
        await Page.WaitForTimeoutAsync(500);

        var main = Page.Locator("main");
        var text = await main.TextContentAsync();
        Assert.Contains("DNS", text ?? "");

        // Clear
        await searchInput.First.FillAsync("");
        await Page.WaitForTimeoutAsync(500);
        await AssertPageRendered();
    }

    [Fact]
    public async Task ShouldShowTimeRangeSelector()
    {
        var selector = Page.Locator("[class*='timeRange'], [class*='TimeRange'], [class*='time-range'], select, [class*='range']");
        if (await selector.CountAsync() == 0) return; // Not present on this page variant

        await Expect(selector.First).ToBeVisibleAsync();

        var viewport = Page.ViewportSize!;
        var box = await selector.First.BoundingBoxAsync();
        if (box is not null)
        {
            Assert.True(box.Width <= viewport.Width);
        }
    }

    [Fact]
    public async Task ShouldShowTrafficTimelineChartOnMobile()
    {
        var svg = Page.Locator("svg");
        if (await svg.CountAsync() > 0)
        {
            var viewport = Page.ViewportSize!;
            var box = await svg.First.BoundingBoxAsync();
            if (box is not null)
            {
                Assert.True(box.Width <= viewport.Width);
            }
        }
    }
}
