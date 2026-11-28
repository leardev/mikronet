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
        // The firmware card fills in after its own request, which takes a while on a slow CI runner.
        // Case is spelled out in the pattern rather than relying on RegexOptions reaching the browser:
        // with the flag, CI still reported no match for a page showing "Firmware Status".
        await Expect(Page.Locator("main")).ToContainTextAsync(
            new Regex("[Ff]irmware|[Vv]ersion|[Uu]p.to.date"), new() { Timeout = 15_000 });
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
