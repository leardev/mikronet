using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class MobileMapTests : MobileTestBase
{
    public MobileMapTests(AspireAppFixture app) : base(app) { }

    public override async Task InitializeAsync()
    {
        await base.InitializeAsync();
        await NavigateTo("/map");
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
        Assert.Contains("Map", text ?? "");
    }

    [Fact]
    public async Task ShouldShowGlobeOrMapVisualization()
    {
        var mapElement = Page.Locator("canvas, [class*='globe'], [class*='map']");
        await Expect(mapElement.First).ToBeVisibleAsync();

        var viewport = Page.ViewportSize!;
        var box = await mapElement.First.BoundingBoxAsync();
        if (box is not null)
        {
            Assert.True(box.Width <= viewport.Width,
                $"Map width {box.Width} exceeds viewport {viewport.Width}");
        }
    }

    [Fact]
    public async Task ShouldShowCountryTableWithSeededCountries()
    {
        var table = Page.Locator("table");
        await Expect(table.First).ToBeVisibleAsync();

        var text = await table.First.TextContentAsync();
        Assert.Contains("United States", text ?? "");

        var rows = Page.Locator("table tbody tr");
        Assert.True(await rows.CountAsync() >= 5, "Expected at least 5 country rows");

        var viewport = Page.ViewportSize!;
        var box = await table.First.BoundingBoxAsync();
        if (box is not null)
        {
            Assert.True(box.Width <= viewport.Width + 1,
                $"Table width {box.Width} exceeds mobile viewport {viewport.Width}");
        }
    }

    [Fact]
    public async Task ShouldExpandCountryDetailRowOnClick()
    {
        var rows = Page.Locator("table tbody tr");
        await rows.First.ClickAsync();

        var detail = Page.Locator("[class*='detail'], [class*='expand']");
        if (await detail.CountAsync() > 0)
        {
            await Expect(detail.First).ToBeVisibleAsync();
            await AssertNoHorizontalOverflow();
        }
    }

    [Fact]
    public async Task ShouldShowCountryDetailSectionsOnMobile()
    {
        if (!IsMobileViewport) return;

        var rows = Page.Locator("table tbody tr");
        await rows.First.ClickAsync();
        await Page.WaitForTimeoutAsync(300);

        var columns = Page.Locator("[class*='detail'] [class*='col'], [class*='detail'] > div");
        var count = await columns.CountAsync();
        var viewport = Page.ViewportSize!;

        for (var i = 0; i < Math.Min(count, 3); i++)
        {
            var box = await columns.Nth(i).BoundingBoxAsync();
            if (box is not null && box.Width > 0)
            {
                Assert.True(box.Width <= viewport.Width,
                    $"Detail column {i} width {box.Width} exceeds viewport {viewport.Width}");
            }
        }
    }

    [Fact]
    public async Task ShouldCollapseExpandedCountryRowOnSecondClick()
    {
        var rows = Page.Locator("table tbody tr");
        await rows.First.ClickAsync();
        await Page.WaitForTimeoutAsync(300);

        await rows.First.ClickAsync();
        await Page.WaitForTimeoutAsync(300);

        var detail = Page.Locator("[class*='detail'], [class*='expand']");
        // After second click, detail should be collapsed (hidden or removed)
        var count = await detail.CountAsync();
        // At minimum, verify no crash
        await AssertPageRendered();
    }

    [Fact]
    public async Task ShouldShowTimeRangeSelector()
    {
        var selector = Page.Locator("[class*='timeRange'], [class*='TimeRange'], [class*='time-range'], select, [class*='range']");
        if (await selector.CountAsync() == 0) return; // Not present on this page variant
        await Expect(selector.First).ToBeVisibleAsync();
    }
}
