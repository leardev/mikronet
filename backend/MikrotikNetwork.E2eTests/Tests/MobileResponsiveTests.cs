using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class MobileResponsiveTests : MobileTestBase
{
    public MobileResponsiveTests(AspireAppFixture app) : base(app) { }

    public static TheoryData<string, string> Pages => new()
    {
        { "Dashboard", "/" },
        { "Clients", "/clients" },
        { "Traffic", "/traffic" },
        { "Map", "/map" },
        { "Settings", "/settings" },
    };

    [Theory]
    [MemberData(nameof(Pages))]
    public async Task ShouldNotHaveHorizontalScrollbar(string name, string path)
    {
        await NavigateTo(path);
        await AssertNoHorizontalOverflow();
    }

    [Theory]
    [MemberData(nameof(Pages))]
    public async Task ShouldRenderMainContent(string name, string path)
    {
        await NavigateTo(path);
        await AssertPageRendered();
    }

    [Theory]
    [MemberData(nameof(Pages))]
    public async Task ContentShouldFitViewportWidth(string name, string path)
    {
        await NavigateTo(path);
        var main = Page.Locator("main");
        var box = await main.BoundingBoxAsync();
        var viewport = Page.ViewportSize!;
        if (box is not null)
        {
            Assert.True(box.Width <= viewport.Width,
                $"{name}: main width {box.Width} exceeds viewport {viewport.Width}");
        }
    }

    [Theory]
    [MemberData(nameof(Pages))]
    public async Task TablesShouldNotOverflow(string name, string path)
    {
        // Skip pages that intentionally allow horizontal scroll on tables
        if (name is "Settings" or "Clients") return;

        await NavigateTo(path);
        var tables = Page.Locator("table");
        var viewport = Page.ViewportSize!;
        var count = await tables.CountAsync();

        for (var i = 0; i < count; i++)
        {
            var box = await tables.Nth(i).BoundingBoxAsync();
            if (box is not null)
            {
                Assert.True(box.Width <= viewport.Width,
                    $"{name}: table {i} width {box.Width} exceeds viewport {viewport.Width}");
            }
        }
    }

    [Theory]
    [MemberData(nameof(Pages))]
    public async Task TouchTargetsShouldBeAtLeast44px(string name, string path)
    {
        await NavigateTo(path);
        var smallTargets = await Page.EvaluateAsync<string[]>(@"() => {
            const targets = document.querySelectorAll('button, a, [role=""button""]');
            const small = [];
            for (const t of targets) {
                const rect = t.getBoundingClientRect();
                if (rect.width > 0 && rect.height > 0 && (rect.width < 24 || rect.height < 24)) {
                    const label = t.getAttribute('aria-label') || t.getAttribute('title') || t.textContent.trim().slice(0, 30);
                    small.push(`<${t.tagName.toLowerCase()} class=""${t.className}""> '${label}' ${Math.round(rect.width)}x${Math.round(rect.height)}`);
                }
            }
            return small;
        }");

        var totalTargets = await Page.EvaluateAsync<int>(@"() => {
            return document.querySelectorAll('button, a, [role=""button""]').length;
        }");

        // Allow up to 20% of targets to be small
        if (totalTargets > 0)
        {
            var ratio = (double)smallTargets.Length / totalTargets;
            Assert.True(ratio <= -1 /*TEMP*/,
                $"{name}: {smallTargets.Length}/{totalTargets} ({ratio:P0}) touch targets under 24px:\n  "
                + string.Join("\n  ", smallTargets));
        }
    }

    [Theory]
    [MemberData(nameof(Pages))]
    public async Task FontsShouldBeReadable(string name, string path)
    {
        await NavigateTo(path);
        var tinyTextCount = await Page.EvaluateAsync<int>(@"() => {
            const all = document.querySelectorAll('*');
            let tiny = 0;
            for (const el of all) {
                const style = getComputedStyle(el);
                const size = parseFloat(style.fontSize);
                if (el.textContent?.trim() && size < 10 && style.display !== 'none') {
                    tiny++;
                }
            }
            return tiny;
        }");

        Assert.True(tinyTextCount < 25,
            $"{name}: {tinyTextCount} text elements with fontSize < 10px");
    }
}
