using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class MobileDashboardTests : MobileTestBase
{
    public MobileDashboardTests(AspireAppFixture app) : base(app) { }

    public override async Task InitializeAsync()
    {
        await base.InitializeAsync();
        await NavigateTo("/");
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
        Assert.Contains("Dashboard", text ?? "");
    }

    [Fact]
    public async Task ShouldShowDeviceTableWithSeededDevices()
    {
        var main = Page.Locator("main");
        var text = await main.TextContentAsync();
        Assert.Contains("Main Router", text ?? "");
        Assert.Contains("Core Switch", text ?? "");
    }

    [Fact]
    public async Task ShouldShowLatencyCardsWithSeededHosts()
    {
        var main = Page.Locator("main");
        var text = await main.TextContentAsync();
        Assert.Contains("Google", text ?? "");
        Assert.Contains("Cloudflare", text ?? "");
    }

    [Fact]
    public async Task ShouldDisplayStatsCardsResponsively()
    {
        var cards = Page.Locator("[class*='card'], [class*='stat']");
        var viewport = Page.ViewportSize!;

        var count = await cards.CountAsync();
        for (var i = 0; i < Math.Min(count, 5); i++)
        {
            var box = await cards.Nth(i).BoundingBoxAsync();
            if (box is not null)
            {
                Assert.True(box.Width <= viewport.Width,
                    $"Card {i} width {box.Width} exceeds viewport {viewport.Width}");
            }
        }
    }
}
