import { test, expect, expectFitsViewport, expectNoHorizontalOverflow, expectPageRendered, navigateTo } from './fixtures';

const pages: [name: string, path: string][] = [
  ['Dashboard', '/'],
  ['Clients', '/clients'],
  ['Traffic', '/traffic'],
  ['Map', '/map'],
  ['Settings', '/settings'],
];

// Pages whose tables intentionally scroll horizontally
const scrollingTables = new Set(['Settings', 'Clients']);

for (const [name, path] of pages) {
  test.describe(name, () => {
    test.beforeEach(async ({ page }) => {
      await navigateTo(page, path);
    });

    test('has no horizontal scrollbar', async ({ page }) => {
      await expectNoHorizontalOverflow(page);
    });

    test('renders main content', async ({ page }) => {
      await expectPageRendered(page);
    });

    test('content fits the viewport width', async ({ page }) => {
      await expectFitsViewport(page, page.locator('main'), `${name}: main`);
    });

    test('tables do not overflow', async ({ page }) => {
      test.skip(scrollingTables.has(name), 'tables scroll horizontally on this page');
      const tables = page.locator('table');
      const count = await tables.count();
      for (let i = 0; i < count; i++) await expectFitsViewport(page, tables.nth(i), `${name}: table ${i}`);
    });

    test('touch targets are at least 24px', async ({ page }) => {
      const { small, total } = await page.evaluate(() => {
        const targets = document.querySelectorAll('button, a, [role="button"]');
        const small: string[] = [];
        for (const t of targets) {
          const rect = t.getBoundingClientRect();
          if (rect.width > 0 && rect.height > 0 && (rect.width < 24 || rect.height < 24)) {
            const label = t.getAttribute('aria-label') || t.getAttribute('title') || (t.textContent ?? '').trim().slice(0, 30);
            small.push(`<${t.tagName.toLowerCase()} class="${t.className}"> '${label}' ${Math.round(rect.width)}x${Math.round(rect.height)}`);
          }
        }
        return { small, total: targets.length };
      });

      // Up to 20% of targets may be small
      if (total > 0) {
        const ratio = small.length / total;
        expect(
          ratio,
          `${name}: ${small.length}/${total} (${Math.round(ratio * 100)}%) touch targets under 24px:\n  ${small.join('\n  ')}`,
        ).toBeLessThanOrEqual(0.2);
      }
    });

    test('fonts are readable', async ({ page }) => {
      const tiny = await page.evaluate(() => {
        let count = 0;
        for (const el of document.querySelectorAll('*')) {
          const style = getComputedStyle(el);
          if (el.textContent?.trim() && parseFloat(style.fontSize) < 10 && style.display !== 'none') count++;
        }
        return count;
      });
      expect(tiny, `${name}: ${tiny} text elements with fontSize < 10px`).toBeLessThan(25);
    });
  });
}
