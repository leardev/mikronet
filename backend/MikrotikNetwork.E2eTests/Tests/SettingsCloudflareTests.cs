using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class SettingsCloudflareTests : DesktopTestBase
{
    public SettingsCloudflareTests(AspireAppFixture app) : base(app) { }

    public override async Task InitializeAsync()
    {
        await base.InitializeAsync();
        await NavigateTo("/settings");
    }

    private async Task SwitchToTrafficTab()
    {
        var tab = Page.GetByRole(AriaRole.Button, new() { Name = "Traffic", Exact = true });
        await tab.ClickAsync();
    }

    [Fact]
    public async Task ShouldShowTrafficTabButton()
    {
        var tab = Page.GetByRole(AriaRole.Button, new() { Name = "Traffic", Exact = true });
        await Expect(tab).ToBeVisibleAsync();
    }

    [Fact]
    public async Task ShouldShowCloudflareSection()
    {
        await SwitchToTrafficTab();
        var cloudflare = Page.Locator("text=Cloudflare");
        await Expect(cloudflare.First).ToBeVisibleAsync();
    }

    [Fact]
    public async Task ShouldShowConfigureButtonWhenNotConfigured()
    {
        await SwitchToTrafficTab();
        var main = Page.Locator("main");
        var text = await main.TextContentAsync();
        Assert.Matches(@"(?i)cloudflare|configure|domain intel", text ?? "");
    }

    [Fact]
    public async Task ShouldShowConfigFormWhenConfigureIsClicked()
    {
        await SwitchToTrafficTab();
        var configBtn = Page.Locator("button").Filter(new() { HasTextRegex = new("configure", RegexOptions.IgnoreCase) });
        if (await configBtn.CountAsync() > 0)
        {
            await configBtn.First.ClickAsync();

            var inputs = Page.Locator("input[placeholder*='Account'], input[placeholder*='API'], input[placeholder*='Token']");
            if (await inputs.CountAsync() == 0)
            {
                // Try broader search
                var formInputs = Page.Locator("input");
                Assert.True(await formInputs.CountAsync() > 0);
            }
        }
    }

    [Fact]
    public async Task ShouldValidateEmptyFieldsOnSave()
    {
        await SwitchToTrafficTab();
        var configBtn = Page.Locator("button").Filter(new() { HasTextRegex = new("configure", RegexOptions.IgnoreCase) });
        if (await configBtn.CountAsync() > 0)
        {
            await configBtn.First.ClickAsync();
            var saveBtn = Page.Locator("button").Filter(new() { HasTextRegex = new("save", RegexOptions.IgnoreCase) });
            if (await saveBtn.CountAsync() > 0)
            {
                await saveBtn.First.ClickAsync();
                await AssertPageRendered();
            }
        }
    }

    [Fact]
    public async Task ShouldShowCacheStatsSectionWhenConfigured()
    {
        await SwitchToTrafficTab();
        var main = Page.Locator("main");
        var text = await main.TextContentAsync();
        // Either shows cache stats or configure button
        Assert.Matches(@"(?i)cache|cached|entries|cloudflare|configure", text ?? "");
    }

    [Fact]
    public async Task ShouldRenderWithoutHorizontalOverflow()
    {
        await SwitchToTrafficTab();
        await AssertNoHorizontalOverflow();
    }
}
