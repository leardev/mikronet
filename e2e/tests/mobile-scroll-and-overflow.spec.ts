import { test, expect, navigateTo } from './fixtures';

const pages: [name: string, path: string][] = [
  ['Dashboard', '/'],
  ['Clients', '/clients'],
  ['Traffic', '/traffic'],
  ['Map', '/map'],
  ['Topology', '/topology'],
  ['DNS', '/dns'],
  ['Latency', '/latency'],
  ['Settings', '/settings'],
];

for (const [name, path] of pages) {
  test.describe(name, () => {
    test.beforeEach(async ({ page }) => {
      await navigateTo(page, path);
    });

    test('scrolls from top to bottom without interruption', async ({ page }) => {
      const result = await page.evaluate(async () => {
        window.scrollTo(0, 0);
        await new Promise((r) => setTimeout(r, 100));

        const docHeight = Math.max(document.body.scrollHeight, document.documentElement.scrollHeight);
        const viewportHeight = window.innerHeight;
        const maxScroll = docHeight - viewportHeight;

        // The page fits within the viewport: no scrolling needed
        if (maxScroll <= 0) return { success: true, blockedAt: -1, maxScroll: 0, finalScroll: 0 };

        // Scroll incrementally from top to bottom
        const step = Math.max(50, viewportHeight / 4);
        let lastScrollY = 0;
        let stuckCount = 0;
        let blockedAt = -1;

        for (let target = step; target <= maxScroll + step; target += step) {
          window.scrollTo(0, Math.min(target, maxScroll));
          await new Promise((r) => setTimeout(r, 50));

          const currentScroll = window.scrollY;
          if (currentScroll === lastScrollY && target <= maxScroll) {
            if (++stuckCount >= 3) {
              blockedAt = currentScroll;
              break;
            }
          } else {
            stuckCount = 0;
          }
          lastScrollY = currentScroll;
        }

        const finalScroll = window.scrollY;
        return { success: finalScroll >= maxScroll - 5, blockedAt, maxScroll, finalScroll };
      });

      expect(
        result.success,
        `${name}: Scroll blocked at ${result.blockedAt}px. Expected to reach ${result.maxScroll}px but stopped at ${result.finalScroll}px`,
      ).toBe(true);
    });

    test('no element extends beyond the viewport width', async ({ page }) => {
      const overflow = await page.evaluate(() => {
        const viewportWidth = document.documentElement.clientWidth;
        const offenders: string[] = [];

        // The page itself can be scrolled sideways
        const docOverflow = document.documentElement.scrollWidth > viewportWidth + 2;

        // Elements inside scroll containers (tables/svgs with overflow-x: auto/scroll) are fine
        function isInsideScrollContainer(el: Element) {
          let parent = el.parentElement;
          while (parent && parent !== document.documentElement) {
            const style = getComputedStyle(parent);
            if (style.overflowX === 'auto' || style.overflowX === 'scroll') return true;
            parent = parent.parentElement;
          }
          return false;
        }

        for (const el of document.querySelectorAll('*')) {
          const rect = el.getBoundingClientRect();
          if (rect.width === 0 || rect.height === 0) continue;
          const style = getComputedStyle(el);
          if (style.display === 'none' || style.visibility === 'hidden') continue;

          if (rect.left >= 0 && rect.right > viewportWidth + 2) {
            if (isInsideScrollContainer(el)) continue;
            const cls = el.className?.toString().substring(0, 60) || '';
            offenders.push(
              `${el.tagName.toLowerCase()}.${cls} (left:${Math.round(rect.left)}, right:${Math.round(rect.right)}, width:${Math.round(rect.width)})`,
            );
            if (offenders.length >= 5) break;
          }
        }

        return { hasOverflow: docOverflow || offenders.length > 0, viewportWidth, offenders };
      });

      expect(
        overflow.hasOverflow,
        `${name}: Elements extend beyond viewport (${overflow.viewportWidth}px). Offenders: ${overflow.offenders.join('; ')}`,
      ).toBe(false);
    });

    test('touch scrolling is not clipped', async ({ page }) => {
      // No ancestor of main may have overflow:hidden while being smaller than its content
      const blockers = await page.evaluate(() => {
        let count = 0;
        let el: Element | null = document.querySelector('main');
        while (el && el !== document.documentElement) {
          const style = getComputedStyle(el);
          if ((style.overflow === 'hidden' || style.overflowY === 'hidden') && el.scrollHeight > el.clientHeight + 5) count++;
          el = el.parentElement;
        }
        return count;
      });

      expect(blockers, `${name}: Found ${blockers} ancestor(s) of main with overflow:hidden that clip scrollable content`).toBe(0);
    });
  });
}
