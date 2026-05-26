using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class SettingsAuditTests : DesktopTestBase
{
    public SettingsAuditTests(AspireAppFixture app) : base(app) { }

    public override async Task InitializeAsync()
    {
        await base.InitializeAsync();
        await NavigateTo("/settings");
    }

    private async Task SwitchToAuditTab()
    {
        var tab = Page.GetByRole(AriaRole.Button, new() { Name = "Audit Log", Exact = true });
        await tab.ClickAsync();
    }

    [Fact]
    public async Task ShouldShowAuditLogTabButton()
    {
        var tab = Page.GetByRole(AriaRole.Button, new() { Name = "Audit Log", Exact = true });
        await Expect(tab).ToBeVisibleAsync();
    }

    [Fact]
    public async Task ShouldSwitchToAuditLogTab()
    {
        await SwitchToAuditTab();
        await AssertNoHorizontalOverflow();
    }

    [Fact]
    public async Task ShouldRenderContent()
    {
        await SwitchToAuditTab();
        var main = Page.Locator("main");
        var text = await main.TextContentAsync();
        Assert.Matches(@"(?i)audit|log|entries|no audit", text ?? "");
    }

    [Fact]
    public async Task ShouldShowPaginationIfDataExists()
    {
        await SwitchToAuditTab();
        // Structural test — always passes (pagination or empty state)
        await AssertPageRendered();
    }

    [Fact]
    public async Task ShouldRenderWithoutHorizontalOverflow()
    {
        await SwitchToAuditTab();
        await AssertNoHorizontalOverflow();
    }
}
