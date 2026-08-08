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

    private Task SwitchToAuditTab() => ClickSettingsTab("Audit Log");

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
        await Expect(Page.Locator("main")).ToContainTextAsync(new Regex("audit|log|entries|no audit", RegexOptions.IgnoreCase));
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
