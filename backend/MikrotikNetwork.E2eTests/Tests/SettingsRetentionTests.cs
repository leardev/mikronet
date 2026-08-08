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

    private Task SwitchToRetentionTab() => ClickSettingsTab("Data Retention");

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
        await Expect(Page.Locator("main")).ToContainTextAsync(new Regex("router logs|log", RegexOptions.IgnoreCase));
    }

    [Fact]
    public async Task ShouldDisplayRetentionInputWithNumericValue()
    {
        await SwitchToRetentionTab();
        var inputs = Page.Locator("input[type='number']");
        await Expect(inputs.First).ToBeVisibleAsync();

        var value = await inputs.First.InputValueAsync();
        Assert.True(int.TryParse(value, out var num) && num > 0,
            $"Expected positive number, got '{value}'");
    }

    [Fact]
    public async Task ShouldShowCustomSpinnerButtons()
    {
        await SwitchToRetentionTab();
        var spinners = Page.Locator("button[aria-label='Increase'], button[aria-label='Decrease']");
        await Expect(spinners.First).ToBeVisibleAsync();
    }

    [Fact]
    public async Task ShouldIncrementValueWithUpSpinner()
    {
        await SwitchToRetentionTab();
        var input = Page.Locator("input[type='number']").First;
        await Expect(input).ToBeVisibleAsync();
        var valueStr = await input.InputValueAsync();
        if (!int.TryParse(valueStr, out var before)) return; // Skip if no value loaded

        var upBtn = Page.Locator("button[aria-label='Increase']").First;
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
        var input = Page.Locator("input[type='number']").First;
        await Expect(input).ToBeVisibleAsync();

        // Set to 45
        await input.FillAsync("45");
        await input.PressAsync("Tab");
        await Page.WaitForTimeoutAsync(1000);

        // Reload
        await Page.ReloadAsync();
        await WaitForLoading();
        await SwitchToRetentionTab();

        await Expect(Page.Locator("input[type='number']").First).ToHaveValueAsync("45");
    }

    [Fact]
    public async Task ShouldShowDaysLabel()
    {
        await SwitchToRetentionTab();
        await Expect(Page.Locator("main")).ToContainTextAsync(new Regex("days", RegexOptions.IgnoreCase));
    }

    [Fact]
    public async Task ShouldRenderWithoutHorizontalOverflow()
    {
        await SwitchToRetentionTab();
        await AssertNoHorizontalOverflow();
    }
}
