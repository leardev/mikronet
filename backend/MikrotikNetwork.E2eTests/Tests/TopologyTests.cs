using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class TopologyTests : DesktopTestBase
{
    public TopologyTests(AspireAppFixture app) : base(app) { }

    public override async Task InitializeAsync()
    {
        await base.InitializeAsync();
        await NavigateTo("/topology");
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
        var main = Page.Locator("main");
        var text = await main.TextContentAsync();
        Assert.Matches(@"(?i)topology|network", text ?? "");
    }

    [Fact]
    public async Task ShouldShowSvgCanvasForTopologyGraph()
    {
        var svg = Page.Locator("svg");
        await Expect(svg.First).ToBeVisibleAsync();
    }

    [Fact]
    public async Task ShouldShowDeviceNodesFromSeededData()
    {
        var main = Page.Locator("main");
        var text = await main.TextContentAsync();
        Assert.Contains("Router", text ?? "");
    }

    [Fact]
    public async Task ShouldBeNavigableFromSidebar()
    {
        await NavigateTo("/");
        var topologyLink = Page.GetByRole(AriaRole.Link, new() { Name = "Topology" });
        await topologyLink.ClickAsync();
        await WaitForLoading();
        await Expect(Page).ToHaveURLAsync(new System.Text.RegularExpressions.Regex("/topology"));
    }
}
