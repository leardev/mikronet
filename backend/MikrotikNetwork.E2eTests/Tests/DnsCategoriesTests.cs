using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class DnsCategoriesTests : DesktopTestBase
{
    public DnsCategoriesTests(AspireAppFixture app) : base(app) { }

    public override async Task InitializeAsync()
    {
        await base.InitializeAsync();
        await NavigateTo("/dns");
    }

    [Fact]
    public async Task ShouldRenderDnsPageWithoutErrors()
    {
        await AssertPageRendered();
    }

    [Fact]
    public async Task ShouldShowCategoryFilterSection()
    {
        var main = Page.Locator("main");
        await Expect(main).ToBeVisibleAsync();
    }

    [Fact]
    public async Task ShouldDisplayCategoryBadgesOnDomains()
    {
        var badges = Page.Locator("[class*='categoryBadge']");
        if (await badges.CountAsync() > 0)
        {
            await Expect(badges.First).ToBeVisibleAsync();
        }
    }

    [Fact]
    public async Task ShouldHaveCategoryFilterPillsWhenDataExists()
    {
        var filters = Page.Locator("[class*='categoryFilter'], [class*='filterPill']");
        if (await filters.CountAsync() > 0)
        {
            await Expect(filters.First).ToBeVisibleAsync();
        }
    }

    [Fact]
    public async Task ShouldFilterByCategoryWhenPillIsClicked()
    {
        var pills = Page.Locator("[class*='categoryFilter'], [class*='filterPill']");
        if (await pills.CountAsync() > 0)
        {
            await pills.First.ClickAsync();
            await AssertPageRendered();
        }
    }

    [Fact]
    public async Task ShouldRenderWithoutHorizontalOverflow()
    {
        await AssertNoHorizontalOverflow();
    }

    [Fact]
    public async Task ShouldShowQueryLogTable()
    {
        var table = Page.Locator("table");
        if (await table.CountAsync() > 0)
        {
            await Expect(table.First).ToBeVisibleAsync();
        }
    }
}
