using MikrotikNetwork.E2eTests.Infrastructure;

namespace MikrotikNetwork.E2eTests.Tests;

[Collection(E2eTestCollection.Name)]
public class MobileScrollAndOverflowTests : MobileTestBase
{
    public MobileScrollAndOverflowTests(AspireAppFixture app) : base(app) { }

    public static TheoryData<string, string> Pages => new()
    {
        { "Dashboard", "/" },
        { "Clients", "/clients" },
        { "Traffic", "/traffic" },
        { "Map", "/map" },
        { "Topology", "/topology" },
        { "DNS", "/dns" },
        { "Latency", "/latency" },
        { "Settings", "/settings" },
    };

    [Theory]
    [MemberData(nameof(Pages))]
    public async Task ShouldScrollFromTopToBottomWithoutInterruption(string name, string path)
    {
        await NavigateTo(path);

        // Verify the page has scrollable content or fits in viewport
        var result = await Page.EvaluateAsync<ScrollTestResult>(@"async () => {
            // Scroll to top first
            window.scrollTo(0, 0);
            await new Promise(r => setTimeout(r, 100));

            const docHeight = Math.max(
                document.body.scrollHeight,
                document.documentElement.scrollHeight
            );
            const viewportHeight = window.innerHeight;
            const maxScroll = docHeight - viewportHeight;

            if (maxScroll <= 0) {
                // Page fits within viewport — no scrolling needed
                return { success: true, reachedBottom: true, blockedAt: -1, maxScroll: 0, finalScroll: 0 };
            }

            // Scroll incrementally from top to bottom
            const step = Math.max(50, viewportHeight / 4);
            let lastScrollY = 0;
            let stuckCount = 0;
            let blockedAt = -1;

            for (let target = step; target <= maxScroll + step; target += step) {
                window.scrollTo(0, Math.min(target, maxScroll));
                await new Promise(r => setTimeout(r, 50));

                const currentScroll = window.scrollY || window.pageYOffset;
                if (currentScroll === lastScrollY && target <= maxScroll) {
                    stuckCount++;
                    if (stuckCount >= 3) {
                        blockedAt = currentScroll;
                        break;
                    }
                } else {
                    stuckCount = 0;
                }
                lastScrollY = currentScroll;
            }

            const finalScroll = window.scrollY || window.pageYOffset;
            const reachedBottom = finalScroll >= maxScroll - 5;

            return { success: reachedBottom, reachedBottom, blockedAt, maxScroll, finalScroll };
        }");

        Assert.True(result.Success,
            $"{name}: Scroll blocked at {result.BlockedAt}px. " +
            $"Expected to reach {result.MaxScroll}px but stopped at {result.FinalScroll}px");
    }

    [Theory]
    [MemberData(nameof(Pages))]
    public async Task NoElementShouldExtendBeyondViewportWidth(string name, string path)
    {
        await NavigateTo(path);

        var overflow = await Page.EvaluateAsync<OverflowTestResult>(@"() => {
            const viewportWidth = document.documentElement.clientWidth;
            const offenders = [];

            // Check document-level horizontal overflow (the page itself can be scrolled sideways)
            const docOverflow = document.documentElement.scrollWidth > viewportWidth + 2;

            // Check visible elements for extending beyond viewport, but skip elements
            // inside scroll containers (tables/svgs with overflow-x: auto/scroll are fine)
            function isInsideScrollContainer(el) {
                let parent = el.parentElement;
                while (parent && parent !== document.documentElement) {
                    const style = getComputedStyle(parent);
                    if (style.overflowX === 'auto' || style.overflowX === 'scroll') return true;
                    parent = parent.parentElement;
                }
                return false;
            }

            const all = document.querySelectorAll('*');
            for (const el of all) {
                const rect = el.getBoundingClientRect();
                if (rect.width === 0 || rect.height === 0) continue;
                const style = getComputedStyle(el);
                if (style.display === 'none' || style.visibility === 'hidden') continue;

                // Only flag elements that extend past right edge AND are not in a scroll container
                if (rect.left >= 0 && rect.right > viewportWidth + 2) {
                    if (isInsideScrollContainer(el)) continue;
                    const tag = el.tagName.toLowerCase();
                    const cls = el.className?.toString().substring(0, 60) || '';
                    offenders.push(`${tag}.${cls} (left:${Math.round(rect.left)}, right:${Math.round(rect.right)}, width:${Math.round(rect.width)})`);
                    if (offenders.length >= 5) break;
                }
            }

            return { hasOverflow: docOverflow || offenders.length > 0, viewportWidth, offenders };
        }");

        Assert.False(overflow.HasOverflow,
            $"{name}: Elements extend beyond viewport ({overflow.ViewportWidth}px). " +
            $"Offenders: {string.Join("; ", overflow.Offenders)}");
    }

    [Theory]
    [MemberData(nameof(Pages))]
    public async Task TouchScrollShouldWorkSmoothly(string name, string path)
    {
        await NavigateTo(path);

        // Verify no element has overflow:hidden that would block touch scroll on the main content
        var blockers = await Page.EvaluateAsync<int>(@"() => {
            let count = 0;
            const main = document.querySelector('main');
            if (!main) return 0;

            let el = main;
            while (el && el !== document.documentElement) {
                const style = getComputedStyle(el);
                // overflow:hidden on a parent that's smaller than its content blocks scroll
                if (style.overflow === 'hidden' || style.overflowY === 'hidden') {
                    if (el.scrollHeight > el.clientHeight + 5) {
                        count++;
                    }
                }
                el = el.parentElement;
            }
            return count;
        }");

        Assert.True(blockers == 0,
            $"{name}: Found {blockers} ancestor(s) of main with overflow:hidden that clip scrollable content");
    }

    private class ScrollTestResult
    {
        public bool Success { get; set; }
        public bool ReachedBottom { get; set; }
        public double BlockedAt { get; set; }
        public double MaxScroll { get; set; }
        public double FinalScroll { get; set; }
    }

    private class OverflowTestResult
    {
        public bool HasOverflow { get; set; }
        public double ViewportWidth { get; set; }
        public string[] Offenders { get; set; } = [];
    }
}
