using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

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
        // The firmware card fills in after its own request; a one-off TextContentAsync races it on slow runners
        await Expect(Page.Locator("main")).ToContainTextAsync(new Regex("firmware|version|up.to.date|no firmware", RegexOptions.IgnoreCase));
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
