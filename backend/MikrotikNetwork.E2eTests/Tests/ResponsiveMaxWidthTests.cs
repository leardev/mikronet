using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

public class ResponsiveMaxWidthTests : DesktopTestBase
{
    public ResponsiveMaxWidthTests(AspireAppFixture app) : base(app) { }

    public static TheoryData<string, string> AllPages => new()
    {
        { "Dashboard", "/" },
        { "Clients", "/clients" },
        { "Devices", "/devices" },
        { "Traffic", "/traffic" },
        { "DNS", "/dns" },
        { "Map", "/map" },
        { "Logs", "/logs" },
        { "Topology", "/topology" },
        { "Settings", "/settings" },
    };

    private static readonly int[] Widths = [768, 1024, 1280, 1440, 1920];
    private static readonly HashSet<int> ElementCheckWidths = [768, 1024, 1440];
    private const int GridCheckWidth = 768;

    /// <summary>
    /// Loads the page fresh at each width (layout must be right on first render, not only after a
    /// resize) and runs every layout check against that load.
    /// </summary>
    [Theory]
    [MemberData(nameof(AllPages))]
    public async Task LayoutFitsViewportAtAllWidths(string name, string path)
    {
        var failures = new List<string>();

        foreach (var width in Widths)
        {
            await Page.SetViewportSizeAsync(width, 1080);
            await Page.GotoAsync(path);
            await WaitForContent();

            var scrollWidth = await Page.EvaluateAsync<int>("() => document.documentElement.scrollWidth");
            var clientWidth = await Page.EvaluateAsync<int>("() => document.documentElement.clientWidth");
            if (scrollWidth > clientWidth)
                failures.Add($"{name} at {width}px: horizontal overflow detected (scrollWidth={scrollWidth}, clientWidth={width})");

            var mainWidth = await Page.EvaluateAsync<double>(
                "() => { const m = document.querySelector('main'); return m ? m.getBoundingClientRect().width : -1; }");
            if (mainWidth > width)
                failures.Add($"{name} at {width}px: main content width ({mainWidth}px) exceeds viewport width");

            if (ElementCheckWidths.Contains(width))
            {
                var overflowingElements = await Page.EvaluateAsync<string[]>(@"(vw) => {
                    const main = document.querySelector('main');
                    if (!main) return [];
                    function isInsideOverflowContainer(el) {
                        let parent = el.parentElement;
                        while (parent && parent !== main) {
                            const style = window.getComputedStyle(parent);
                            const ox = style.overflowX;
                            if (ox === 'auto' || ox === 'hidden' || ox === 'scroll') return true;
                            parent = parent.parentElement;
                        }
                        return false;
                    }
                    const results = [];
                    for (const el of main.querySelectorAll('*')) {
                        const rect = el.getBoundingClientRect();
                        if (rect.width > 0 && rect.right > vw + 1) {
                            if (isInsideOverflowContainer(el)) continue;
                            const tag = el.tagName.toLowerCase();
                            const cls = el.className?.toString().slice(0, 60) || '';
                            results.push(`${tag}.${cls} (width=${Math.round(rect.width)}, right=${Math.round(rect.right)})`);
                        }
                    }
                    return [...new Set(results)].slice(0, 5);
                }", width);
                if (overflowingElements.Length > 0)
                    failures.Add($"{name} at {width}px: elements exceed viewport: {string.Join("; ", overflowingElements)}");
            }

            if (width == GridCheckWidth)
            {
                // Grid/flex containers should wrap or stack: no card/grid item may overflow its parent
                var overflows = await Page.EvaluateAsync<int>(@"() => {
                    let count = 0;
                    const containers = document.querySelectorAll('[class*=""grid""], [class*=""stats""], [class*=""columns""]');
                    for (const container of containers) {
                        const parentRect = container.getBoundingClientRect();
                        for (const child of container.children) {
                            const childRect = child.getBoundingClientRect();
                            if (childRect.width > 0 && childRect.right > parentRect.right + 2) {
                                count++;
                            }
                        }
                    }
                    return count;
                }");
                if (overflows > 0)
                    failures.Add($"{name} at {width}px: {overflows} child element(s) overflow their grid/stats container");
            }
        }

        Assert.True(failures.Count == 0, string.Join(Environment.NewLine, failures));
    }

    private async Task WaitForContent()
    {
        try
        {
            await Page.WaitForLoadStateAsync(LoadState.NetworkIdle,
                new PageWaitForLoadStateOptions { Timeout = 8000 });
        }
        catch (TimeoutException) { /* polling pages may never reach NetworkIdle */ }

        await WaitForLoading(5000);
    }
}
