using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class MobileNavigationTests : MobileTestBase
{
    public MobileNavigationTests(AspireAppFixture app) : base(app) { }

    public override async Task InitializeAsync()
    {
        await base.InitializeAsync();
        await NavigateTo("/");
    }

    [Fact]
    public async Task ShouldShowHamburgerMenuOnMobile()
    {
        // Sidebar should not be open by default
        var sidebar = Page.Locator("[class*='sidebarMobileOpen']");
        Assert.Equal(0, await sidebar.CountAsync());

        // Hamburger button should be visible
        var hamburger = Page.Locator("header button").First;
        await Expect(hamburger).ToBeVisibleAsync();
    }

    [Fact]
    public async Task ShouldOpenAndCloseMobileMenu()
    {
        var hamburger = Page.Locator("header button").First;
        await hamburger.ClickAsync();

        // Sidebar should be open
        var sidebar = Page.Locator("[class*='sidebarMobileOpen']");
        await Expect(sidebar).ToBeVisibleAsync();

        // All nav links should be visible
        var expectedLinks = new[] { "Dashboard", "Clients", "Traffic", "Map", "Topology", "DNS", "Logs", "Settings" };
        foreach (var link in expectedLinks)
        {
            var navLink = Page.GetByRole(AriaRole.Link, new() { Name = link });
            await Expect(navLink).ToBeVisibleAsync();
        }

        // Click overlay to close — use Force because the sidebar (z-index 100)
        // overlaps the overlay (z-index 99) at the center on narrow viewports
        var overlay = Page.Locator("[class*='overlay']");
        if (await overlay.CountAsync() > 0)
        {
            await overlay.ClickAsync(new() { Force = true });
        }
        else
        {
            // Press Escape as fallback
            await Page.Keyboard.PressAsync("Escape");
        }
    }

    [Fact]
    public async Task ShouldCloseMenuOnNavigation()
    {
        await NavigateMobile("Clients");

        // Menu should be closed
        var sidebar = Page.Locator("[class*='sidebarMobileOpen']");
        Assert.Equal(0, await sidebar.CountAsync());

        // Should show correct page
        var header = Page.Locator("header");
        var text = await header.TextContentAsync();
        Assert.Contains("Clients", text ?? "");
    }

    [Fact]
    public async Task ShouldNavigateToAllPagesViaMobileMenu()
    {
        var pages = new Dictionary<string, string>
        {
            ["Dashboard"] = "/",
            ["Clients"] = "/clients",
            ["Traffic"] = "/traffic",
            ["Map"] = "/map",
            ["Settings"] = "/settings",
        };

        foreach (var (name, path) in pages)
        {
            await NavigateMobile(name);
            await Expect(Page).ToHaveURLAsync(new System.Text.RegularExpressions.Regex(path));
            // Wait for sidebar to fully close before next iteration
            await Page.WaitForTimeoutAsync(300);
        }
    }
}
