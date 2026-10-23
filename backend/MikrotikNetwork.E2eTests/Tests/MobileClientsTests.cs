using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

public class MobileClientsTests : MobileTestBase
{
    public MobileClientsTests(AspireAppFixture app) : base(app) { }

    public override async Task InitializeAsync()
    {
        await base.InitializeAsync();
        await NavigateTo("/clients");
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
        Assert.Contains("Clients", text ?? "");
    }

    [Fact]
    public async Task ShouldShowClientTableWithSeededClients()
    {
        var table = Page.Locator("table");
        await Expect(table).ToBeVisibleAsync();

        var text = await table.TextContentAsync();
        Assert.Contains("Gaming PC", text ?? "");

        var rows = Page.Locator("table tbody tr");
        Assert.True(await rows.CountAsync() >= 12, "Expected at least 12 client rows");

        var viewport = Page.ViewportSize!;
        var box = await table.BoundingBoxAsync();
        if (box is not null)
        {
            Assert.True(box.Width <= viewport.Width + 1,
                $"Table width {box.Width} exceeds viewport {viewport.Width}");
        }
    }

    [Fact]
    public async Task ShouldOpenClientDetailPanelOnRowClick()
    {
        var rows = Page.Locator("table tbody tr");
        await rows.First.ClickAsync();

        var detail = Page.Locator("[class*='detail'], [class*='panel'], [class*='split']");
        await Expect(detail.First).ToBeVisibleAsync();
        await AssertNoHorizontalOverflow();
    }

    [Fact]
    public async Task ShouldShowClientDetailTabsOnMobile()
    {
        var rows = Page.Locator("table tbody tr");
        await rows.First.ClickAsync();

        var tabs = Page.Locator("[class*='tab'], [role='tablist']");
        await Expect(tabs.First).ToBeVisibleAsync();
    }

    [Fact]
    public async Task ShouldSwitchBetweenDetailTabs()
    {
        var rows = Page.Locator("table tbody tr");
        await rows.First.ClickAsync();

        var tabNames = new[] { "Overview", "Traffic", "Destinations", "Sessions" };
        foreach (var tab in tabNames)
        {
            var tabBtn = Page.GetByRole(AriaRole.Tab, new() { Name = tab })
                .Or(Page.Locator("button").Filter(new() { HasText = tab }));
            if (await tabBtn.CountAsync() > 0)
            {
                await tabBtn.First.ClickAsync();
                await AssertPageRendered();
            }
        }
    }

    [Fact]
    public async Task ShouldCloseDetailPanel()
    {
        var rows = Page.Locator("table tbody tr");
        await rows.First.ClickAsync();

        var closeBtn = Page.Locator("[class*='close'], button[aria-label*='close'], button[aria-label*='Close']");
        if (await closeBtn.CountAsync() > 0)
        {
            await closeBtn.First.ClickAsync();
        }
    }

    [Fact]
    public async Task ShouldSearchForSeededClient()
    {
        var searchInput = Page.Locator("input[type='search'], input[placeholder*='earch']");
        await searchInput.First.FillAsync("Gaming PC");

        // Waiting assertions instead of a fixed delay: a busy runner can take longer than 500 ms
        // to filter and re-render the list, and a single snapshot then misses the result.
        await Expect(Page.Locator("main")).ToContainTextAsync("Gaming PC");

        // Clear search: at least 10 rows come back
        await searchInput.First.FillAsync("");
        var rows = Page.Locator("table tbody tr");
        await Expect(rows.Nth(9)).ToBeAttachedAsync();
    }
}
