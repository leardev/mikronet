using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class ThemeToggleTests : DesktopTestBase
{
    public ThemeToggleTests(AspireAppFixture app) : base(app) { }

    public override async Task InitializeAsync()
    {
        await base.InitializeAsync();
        await NavigateTo("/");
    }

    [Fact]
    public async Task ShouldHaveThemeToggleButton()
    {
        var toggle = Page.GetByRole(AriaRole.Button, new() { NameRegex = new("light mode|dark mode", RegexOptions.IgnoreCase) });
        await Expect(toggle).ToBeVisibleAsync();
    }

    [Fact]
    public async Task ClickingThemeToggleShouldChangeDataThemeAttribute()
    {
        var before = await Page.Locator("html").GetAttributeAsync("data-theme");

        var toggle = Page.GetByRole(AriaRole.Button, new() { NameRegex = new("light mode|dark mode", RegexOptions.IgnoreCase) });
        await toggle.ClickAsync();

        var after = await Page.Locator("html").GetAttributeAsync("data-theme");
        Assert.NotEqual(before, after);
    }

    [Fact]
    public async Task LightThemeShouldChangeBackgroundColor()
    {
        var bgBefore = await Page.EvaluateAsync<string>("() => getComputedStyle(document.body).backgroundColor");

        var toggle = Page.GetByRole(AriaRole.Button, new() { NameRegex = new("light mode|dark mode", RegexOptions.IgnoreCase) });
        await toggle.ClickAsync();

        var bgAfter = await Page.EvaluateAsync<string>("() => getComputedStyle(document.body).backgroundColor");
        Assert.NotEqual(bgBefore, bgAfter);
    }

    [Fact]
    public async Task ThemePreferenceShouldPersistOnReload()
    {
        var toggle = Page.GetByRole(AriaRole.Button, new() { NameRegex = new("light mode|dark mode", RegexOptions.IgnoreCase) });
        await toggle.ClickAsync();

        var themeAfterToggle = await Page.Locator("html").GetAttributeAsync("data-theme");

        await Page.ReloadAsync();
        await WaitForLoading();

        var themeAfterReload = await Page.Locator("html").GetAttributeAsync("data-theme");
        Assert.Equal(themeAfterToggle, themeAfterReload);
    }

    [Fact]
    public async Task ShouldRenderWithoutHorizontalOverflowInBothThemes()
    {
        await AssertNoHorizontalOverflow();

        var toggle = Page.GetByRole(AriaRole.Button, new() { NameRegex = new("light mode|dark mode", RegexOptions.IgnoreCase) });
        await toggle.ClickAsync();

        await AssertNoHorizontalOverflow();
    }
}
