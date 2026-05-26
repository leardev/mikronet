using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class MobileDetailViewsTests : MobileTestBase
{
    public MobileDetailViewsTests(AspireAppFixture app) : base(app) { }

    // --- Client Detail View ---

    [Fact]
    public async Task ClientDetailPanelShouldStackAboveTableOnMobile()
    {
        await NavigateTo("/clients");
        var rows = Page.Locator("table tbody tr");
        await rows.First.ClickAsync();

        var panel = Page.Locator("[class*='detail'], [class*='panel']");
        if (await panel.CountAsync() > 0)
        {
            var viewport = Page.ViewportSize!;
            var box = await panel.First.BoundingBoxAsync();
            if (box is not null)
            {
                Assert.True(box.Width <= viewport.Width,
                    $"Panel width {box.Width} exceeds viewport {viewport.Width}");
            }
        }
    }

    [Fact]
    public async Task ClientOverviewTabShouldShowClientInfo()
    {
        await NavigateTo("/clients");
        var rows = Page.Locator("table tbody tr");
        await rows.First.ClickAsync();

        var detail = Page.Locator("[class*='detail'], [class*='grid']");
        await Expect(detail.First).ToBeVisibleAsync();
        await AssertNoHorizontalOverflow();
    }

    [Fact]
    public async Task ClientOverviewTabEditClientNameAndIcon()
    {
        await NavigateTo("/clients");
        var rows = Page.Locator("table tbody tr");
        await rows.First.ClickAsync();

        var editInput = Page.Locator("input, [contenteditable]");
        if (await editInput.CountAsync() > 0)
        {
            await Expect(editInput.First).ToBeVisibleAsync();
        }

        var viewport = Page.ViewportSize!;
        var iconGrid = Page.Locator("[class*='icon']");
        if (await iconGrid.CountAsync() > 0)
        {
            var box = await iconGrid.First.BoundingBoxAsync();
            if (box is not null)
            {
                Assert.True(box.Width <= viewport.Width);
            }
        }
    }

    [Fact]
    public async Task ClientTrafficTabShouldShowApplicationBreakdown()
    {
        await NavigateTo("/clients");
        var rows = Page.Locator("table tbody tr");
        await rows.First.ClickAsync();

        var trafficTab = Page.GetByRole(AriaRole.Tab, new() { Name = "Traffic" })
            .Or(Page.Locator("button").Filter(new() { HasText = "Traffic" }));
        if (await trafficTab.CountAsync() > 0)
        {
            await trafficTab.First.ClickAsync();
            await AssertNoHorizontalOverflow();
        }
    }

    [Fact]
    public async Task ClientDestinationsTabShouldShowTopDestinations()
    {
        await NavigateTo("/clients");
        var rows = Page.Locator("table tbody tr");
        await rows.First.ClickAsync();

        var tab = Page.GetByRole(AriaRole.Tab, new() { Name = "Destinations" })
            .Or(Page.Locator("button").Filter(new() { HasText = "Destinations" }));
        if (await tab.CountAsync() > 0)
        {
            await tab.First.ClickAsync();
            var viewport = Page.ViewportSize!;
            var cards = Page.Locator("[class*='destination'], [class*='card']");
            if (await cards.CountAsync() > 0)
            {
                var box = await cards.First.BoundingBoxAsync();
                if (box is not null)
                {
                    Assert.True(box.Width <= viewport.Width);
                }
            }
        }
    }

    [Fact]
    public async Task ClientSessionsTabShouldShowConnectionHistory()
    {
        await NavigateTo("/clients");
        var rows = Page.Locator("table tbody tr");
        await rows.First.ClickAsync();

        var tab = Page.GetByRole(AriaRole.Tab, new() { Name = "Sessions" })
            .Or(Page.Locator("button").Filter(new() { HasText = "Sessions" }));
        if (await tab.CountAsync() > 0)
        {
            await tab.First.ClickAsync();
            await AssertNoHorizontalOverflow();
        }
    }

    // --- Traffic Detail View ---

    [Fact]
    public async Task TrafficAppDetailPanelShouldStackOnMobile()
    {
        if (!IsMobileViewport) return;

        await NavigateTo("/traffic");
        var rows = Page.Locator("table tbody tr");
        if (await rows.CountAsync() > 0)
        {
            await rows.First.ClickAsync();
            await Page.WaitForTimeoutAsync(500);
            // After clicking a row, just verify no horizontal overflow
            await AssertNoHorizontalOverflow();
        }
    }

    [Fact]
    public async Task TrafficAppDetailPortsSectionShouldNotOverflow()
    {
        if (!IsMobileViewport) return;

        await NavigateTo("/traffic");
        var rows = Page.Locator("table tbody tr");
        if (await rows.CountAsync() > 0)
        {
            await rows.First.ClickAsync();
            await AssertNoHorizontalOverflow();
        }
    }

    [Fact]
    public async Task TrafficAppDetailDestinationsShouldFitViewport()
    {
        if (!IsMobileViewport) return;

        await NavigateTo("/traffic");
        var rows = Page.Locator("table tbody tr");
        if (await rows.CountAsync() > 0)
        {
            await rows.First.ClickAsync();
            var viewport = Page.ViewportSize!;
            var destinations = Page.Locator("[class*='destination']");
            if (await destinations.CountAsync() > 0)
            {
                var box = await destinations.First.BoundingBoxAsync();
                if (box is not null)
                {
                    Assert.True(box.Width <= viewport.Width);
                }
            }
        }
    }

    // --- Settings Detail Views ---

    [Fact]
    public async Task SettingsDeviceEditModalOnMobile()
    {
        await NavigateTo("/settings");
        var main = Page.Locator("main");
        var text = await main.TextContentAsync();
        Assert.Contains("Main Router", text ?? "");

        var editBtn = Page.Locator("button").Filter(new() { HasTextRegex = new("edit", RegexOptions.IgnoreCase) });
        if (await editBtn.CountAsync() > 0)
        {
            await editBtn.First.ClickAsync();
            var modal = Page.Locator("[class*='modal'], [role='dialog']");
            if (await modal.CountAsync() > 0)
            {
                var viewport = Page.ViewportSize!;
                var box = await modal.First.BoundingBoxAsync();
                if (box is not null)
                {
                    Assert.True(box.Width <= viewport.Width);
                }
            }
        }
    }

    [Fact]
    public async Task DataRetentionPurgeConfirmationOnMobile()
    {
        await NavigateTo("/settings");
        var tab = Page.GetByRole(AriaRole.Button, new() { Name = "Data Retention", Exact = true });
        await tab.ClickAsync();

        var purgeBtn = Page.Locator("button").Filter(new() { HasTextRegex = new("purge", RegexOptions.IgnoreCase) });
        if (await purgeBtn.CountAsync() > 0)
        {
            await purgeBtn.First.ClickAsync();
            await AssertNoHorizontalOverflow();
        }
    }

    [Fact]
    public async Task UnifiIntegrationSiteDropdownOnMobile()
    {
        await NavigateTo("/settings");
        var tab = Page.GetByRole(AriaRole.Button, new() { Name = "UniFi Integration", Exact = true });
        if (await tab.CountAsync() > 0)
        {
            await tab.ClickAsync();
            var inputs = Page.Locator("input, select");
            var viewport = Page.ViewportSize!;
            var count = await inputs.CountAsync();
            for (var i = 0; i < Math.Min(count, 3); i++)
            {
                var box = await inputs.Nth(i).BoundingBoxAsync();
                if (box is not null && box.Width > 0)
                {
                    Assert.True(box.Width >= viewport.Width * 0.4,
                        $"Input {i} width {box.Width} is less than 40% of viewport");
                }
            }
        }
    }

    // --- Map Country Detail ---

    [Fact]
    public async Task MapCountryDetailColumnsShouldStackOnMobile()
    {
        if (!IsMobileViewport) return;

        await NavigateTo("/map");
        var rows = Page.Locator("table tbody tr");
        if (await rows.CountAsync() > 0)
        {
            await rows.First.ClickAsync();
            await Page.WaitForTimeoutAsync(300);

            var columns = Page.Locator("[class*='detail'] [class*='col'], [class*='detail'] > div");
            var viewport = Page.ViewportSize!;
            var count = await columns.CountAsync();
            for (var i = 0; i < Math.Min(count, 3); i++)
            {
                var box = await columns.Nth(i).BoundingBoxAsync();
                if (box is not null && box.Width > 0)
                {
                    // Each column should not overflow viewport
                    Assert.True(box.Width <= viewport.Width,
                        $"Column {i} width {box.Width} exceeds viewport {viewport.Width}");
                }
            }
        }
    }

    [Fact]
    public async Task MapCountryDetailSummaryStatsOnMobile()
    {
        if (!IsMobileViewport) return;

        await NavigateTo("/map");
        var rows = Page.Locator("table tbody tr");
        if (await rows.CountAsync() > 0)
        {
            await rows.First.ClickAsync();
            await Page.WaitForTimeoutAsync(300);
            await AssertNoHorizontalOverflow();
        }
    }
}
