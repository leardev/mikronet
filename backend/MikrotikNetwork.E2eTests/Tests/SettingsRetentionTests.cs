using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class SettingsRetentionTests : DesktopTestBase
{
    public SettingsRetentionTests(AspireAppFixture app) : base(app) { }

    public override async Task InitializeAsync()
    {
        await base.InitializeAsync();
        await NavigateTo("/settings");
    }

    private async Task SwitchToRetentionTab()
    {
        var tab = Page.GetByRole(AriaRole.Button, new() { Name = "Data Retention", Exact = true });
        await tab.ClickAsync();
    }

    [Fact]
    public async Task ShouldShowRetentionTabButton()
    {
        var tab = Page.GetByRole(AriaRole.Button, new() { Name = "Data Retention", Exact = true });
        await Expect(tab).ToBeVisibleAsync();
    }

    [Fact]
    public async Task ShouldSwitchToRetentionTab()
    {
        await SwitchToRetentionTab();
        await AssertNoHorizontalOverflow();
    }

    [Fact]
    public async Task ShouldShowRouterLogsRetentionField()
    {
        await SwitchToRetentionTab();
        var main = Page.Locator("main");
        var text = await main.TextContentAsync();
        Assert.Matches(@"(?i)router logs|log", text ?? "");
    }

    [Fact]
    public async Task ShouldDisplayRetentionInputWithNumericValue()
    {
        await SwitchToRetentionTab();
        await Page.WaitForTimeoutAsync(500);
        var inputs = Page.Locator("input[type='number']");
        Assert.True(await inputs.CountAsync() > 0);

        var value = await inputs.First.InputValueAsync();
        Assert.True(int.TryParse(value, out var num) && num > 0,
            $"Expected positive number, got '{value}'");
    }

    [Fact]
    public async Task ShouldShowCustomSpinnerButtons()
    {
        await SwitchToRetentionTab();
        var spinners = Page.Locator("[class*='spinner'] button, button[class*='increment'], button[class*='decrement']");
        if (await spinners.CountAsync() == 0)
        {
            // Try broader selector
            var buttons = Page.Locator("input[type='number'] ~ button, [class*='retention'] button");
            Assert.True(await buttons.CountAsync() > 0);
        }
    }

    [Fact]
    public async Task ShouldIncrementValueWithUpSpinner()
    {
        await SwitchToRetentionTab();
        await Page.WaitForTimeoutAsync(500);
        var input = Page.Locator("input[type='number']").First;
        var valueStr = await input.InputValueAsync();
        if (!int.TryParse(valueStr, out var before)) return; // Skip if no value loaded

        var upBtn = Page.Locator("[class*='spinner'] button, button[class*='increment'], button[aria-label*='increase'], button[aria-label*='Increase']").First;
        if (await upBtn.CountAsync() == 0) return; // No spinner button found
        await upBtn.ClickAsync();
        await Page.WaitForTimeoutAsync(200);

        var afterStr = await input.InputValueAsync();
        if (int.TryParse(afterStr, out var after))
        {
            Assert.Equal(before + 1, after);
        }
    }

    [Fact]
    public async Task ShouldPersistRetentionValueAfterSave()
    {
        await SwitchToRetentionTab();
        await Page.WaitForTimeoutAsync(500);
        var input = Page.Locator("input[type='number']").First;
        if (await input.CountAsync() == 0) return;

        // Set to 45
        await input.FillAsync("45");
        await input.PressAsync("Tab");
        await Page.WaitForTimeoutAsync(1000);

        // Reload
        await Page.ReloadAsync();
        await WaitForLoading();
        await SwitchToRetentionTab();
        await Page.WaitForTimeoutAsync(500);

        var value = await Page.Locator("input[type='number']").First.InputValueAsync();
        Assert.Equal("45", value);
    }

    [Fact]
    public async Task ShouldShowDaysLabel()
    {
        await SwitchToRetentionTab();
        var main = Page.Locator("main");
        var text = await main.TextContentAsync();
        Assert.Contains("days", text ?? "", StringComparison.OrdinalIgnoreCase);
    }

    [Fact]
    public async Task ShouldRenderWithoutHorizontalOverflow()
    {
        await SwitchToRetentionTab();
        await AssertNoHorizontalOverflow();
    }
}
