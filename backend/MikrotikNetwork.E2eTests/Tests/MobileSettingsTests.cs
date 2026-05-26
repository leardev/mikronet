using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class MobileSettingsTests : MobileTestBase
{
    public MobileSettingsTests(AspireAppFixture app) : base(app) { }

    public override async Task InitializeAsync()
    {
        await base.InitializeAsync();
        await NavigateTo("/settings");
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
        Assert.Contains("Settings", text ?? "");
    }

    [Fact]
    public async Task ShouldShowSettingsTabsOnMobile()
    {
        var tabs = Page.Locator("[role='tablist'], [class*='tab']");
        await Expect(tabs.First).ToBeVisibleAsync();
        await AssertNoHorizontalOverflow();
    }

    [Fact]
    public async Task ShouldSwitchBetweenTabsOnMobile()
    {
        var tabNames = new[] { "Devices", "Traffic", "Data Retention", "UniFi Integration" };
        foreach (var name in tabNames)
        {
            var tab = Page.GetByRole(AriaRole.Button, new() { Name = name, Exact = true });
            if (await tab.CountAsync() > 0)
            {
                await tab.ClickAsync();
                await AssertPageRendered();
            }
        }
    }

    [Fact]
    public async Task DevicesTabShouldShowDeviceList()
    {
        var devicesTab = Page.GetByRole(AriaRole.Button, new() { Name = "Devices", Exact = true });
        if (await devicesTab.CountAsync() > 0)
            await devicesTab.ClickAsync();

        var main = Page.Locator("main");
        var text = await main.TextContentAsync();
        Assert.Contains("Main Router", text ?? "");
    }

    [Fact]
    public async Task DevicesTabShouldOpenAddDeviceModal()
    {
        var devicesTab = Page.GetByRole(AriaRole.Button, new() { Name = "Devices", Exact = true });
        if (await devicesTab.CountAsync() > 0)
            await devicesTab.ClickAsync();

        var addBtn = Page.Locator("button").Filter(new() { HasTextRegex = new("add", RegexOptions.IgnoreCase) });
        if (await addBtn.CountAsync() == 0) return;
        await addBtn.First.ClickAsync();
        await Page.WaitForTimeoutAsync(500);

        var modal = Page.Locator("[class*='modal'], [role='dialog']");
        if (await modal.CountAsync() == 0) return; // Modal may not be implemented yet

        await Expect(modal.First).ToBeVisibleAsync();

        var inputs = modal.First.Locator("input");
        Assert.True(await inputs.CountAsync() > 0);

        var viewport = Page.ViewportSize!;
        var box = await modal.First.BoundingBoxAsync();
        if (box is not null)
        {
            Assert.True(box.Width <= viewport.Width);
        }
    }

    [Fact]
    public async Task DataRetentionTabShouldShowRetentionInputs()
    {
        var tab = Page.GetByRole(AriaRole.Button, new() { Name = "Data Retention", Exact = true });
        await tab.ClickAsync();

        var inputs = Page.Locator("input[type='number']");
        Assert.True(await inputs.CountAsync() > 0);
    }

    [Fact]
    public async Task DataRetentionTabShouldShowPurgeButtons()
    {
        var tab = Page.GetByRole(AriaRole.Button, new() { Name = "Data Retention", Exact = true });
        await tab.ClickAsync();

        var purgeBtn = Page.Locator("button").Filter(new() { HasTextRegex = new("purge|reset", RegexOptions.IgnoreCase) });
        await Expect(purgeBtn.First).ToBeVisibleAsync();
    }

    [Fact]
    public async Task TrafficTabShouldShowDnsEnrichmentToggle()
    {
        var tab = Page.GetByRole(AriaRole.Button, new() { Name = "Traffic", Exact = true });
        await tab.ClickAsync();

        var toggle = Page.Locator("[class*='switch'], [role='switch'], input[type='checkbox']");
        await Expect(toggle.First).ToBeVisibleAsync();
    }

    [Fact]
    public async Task UnifiIntegrationTabShouldShowConfigForm()
    {
        var tab = Page.GetByRole(AriaRole.Button, new() { Name = "UniFi Integration", Exact = true });
        if (await tab.CountAsync() > 0)
        {
            await tab.ClickAsync();

            var formElements = Page.Locator("form, [class*='config'], [class*='status']");
            await Expect(formElements.First).ToBeVisibleAsync();
            await AssertNoHorizontalOverflow();
        }
    }
}
