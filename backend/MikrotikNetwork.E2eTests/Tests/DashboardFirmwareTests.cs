using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class DashboardFirmwareTests : DesktopTestBase
{
    public DashboardFirmwareTests(AspireAppFixture app) : base(app) { }

    public override async Task InitializeAsync()
    {
        await base.InitializeAsync();
        await NavigateTo("/");
    }

    [Fact]
    public async Task ShouldRenderFirmwareSection()
    {
        var main = Page.Locator("main");
        var text = await main.TextContentAsync();
        Assert.Matches(@"(?i)firmware|version|up.to.date|no firmware", text ?? "");
    }

    [Fact]
    public async Task ShouldRenderWithoutHorizontalOverflow()
    {
        await AssertNoHorizontalOverflow();
    }

    [Fact]
    public async Task FirmwareCardShouldFitInViewport()
    {
        var card = Page.Locator("[class*='firmware']");
        if (await card.CountAsync() > 0)
        {
            var box = await card.First.BoundingBoxAsync();
            var viewport = Page.ViewportSize!;
            Assert.True(box!.Width <= viewport.Width,
                $"Firmware card width {box.Width} exceeds viewport {viewport.Width}");
        }
    }
}
