using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class SettingsAlertsTests : DesktopTestBase
{
    public SettingsAlertsTests(AspireAppFixture app) : base(app) { }

    public override async Task InitializeAsync()
    {
        await base.InitializeAsync();
        await NavigateTo("/settings");
    }

    private Task SwitchToAlertsTab() => ClickSettingsTab("Alerts");

    [Fact]
    public async Task ShouldShowAlertsTabButton()
    {
        var tab = Page.GetByRole(AriaRole.Button, new() { Name = "Alerts", Exact = true });
        await Expect(tab).ToBeVisibleAsync();
    }

    [Fact]
    public async Task ShouldSwitchToAlertsTab()
    {
        await SwitchToAlertsTab();
        await AssertNoHorizontalOverflow();
    }

    [Fact]
    public async Task ShouldShowAlertRulesSection()
    {
        await SwitchToAlertsTab();
        await Expect(Page.Locator("main")).ToContainTextAsync(new Regex("alert|rules|notifications", RegexOptions.IgnoreCase));
    }

    [Fact]
    public async Task ShouldShowChannelSettingsSection()
    {
        await SwitchToAlertsTab();
        var heading = Page.Locator("text=Channel Settings");
        await Expect(heading).ToBeVisibleAsync();

        var smtp = Page.Locator("text=Email (SMTP)");
        await Expect(smtp).ToBeVisibleAsync();
    }

    [Fact]
    public async Task ShouldRenderWithoutHorizontalOverflow()
    {
        await SwitchToAlertsTab();
        await AssertNoHorizontalOverflow();
    }

    [Fact]
    public async Task ShouldShowAddRuleButton()
    {
        await SwitchToAlertsTab();
        var addBtn = Page.Locator("button").Filter(new() { HasTextRegex = new("add|new|create", RegexOptions.IgnoreCase) });
        await Expect(addBtn.First).ToBeVisibleAsync();
    }
}
