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

    /// <summary>Returns the first retention input once the settings query has populated it.</summary>
    private async Task<ILocator> LoadedRetentionInput()
    {
        var input = Page.Locator("input[type='number']").First;
        await Expect(input).ToHaveValueAsync(new Regex(@"^\d+$"));
        return input;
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
        await Expect(Page.Locator("main")).ToContainTextAsync(new Regex("router logs|log", RegexOptions.IgnoreCase));
    }

    [Fact]
    public async Task ShouldDisplayRetentionInputWithNumericValue()
    {
        await SwitchToRetentionTab();
        var input = await LoadedRetentionInput();

        var value = await input.InputValueAsync();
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
        var input = await LoadedRetentionInput();
        var before = int.Parse(await input.InputValueAsync());

        await Page.Locator("button[aria-label='Increase']").First.ClickAsync();

        await Expect(input).ToHaveValueAsync((before + 1).ToString());
    }

    [Fact]
    public async Task ShouldPersistRetentionValueAfterSave()
    {
        await SwitchToRetentionTab();
        var input = await LoadedRetentionInput();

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
