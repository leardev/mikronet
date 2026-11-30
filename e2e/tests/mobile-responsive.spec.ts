import { PAGES, expect, expectFitsViewport, expectNoHorizontalOverflow, expectPageRendered, navigateTo, test } from './fixtures';

for (const [name, path] of PAGES) {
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

    test('wide tables scroll inside the viewport', async ({ page }) => {
      // A table may be wider than the screen only inside a horizontal scroll container that fits it
      const offenders = await page.evaluate(() => {
        const vw = document.documentElement.clientWidth;
        const out: string[] = [];
        document.querySelectorAll('table').forEach((table, i) => {
          const rect = table.getBoundingClientRect();
          if (rect.width === 0 || (rect.left >= -1 && rect.right <= vw + 1)) return;
          for (let el = table.parentElement; el && el !== document.body; el = el.parentElement) {
            const overflowX = getComputedStyle(el).overflowX;
            if (overflowX === 'auto' || overflowX === 'scroll') {
              const box = el.getBoundingClientRect();
              if (box.left >= -1 && box.right <= vw + 1) return;
              out.push(`table ${i}: scroll container is ${Math.round(box.width)}px wide (viewport ${vw})`);
              return;
            }
          }
          out.push(`table ${i}: ${Math.round(rect.width)}px wide without a scroll container (viewport ${vw})`);
        });
        return out;
      });
      expect(offenders, `${name}: ${offenders.join('; ')}`).toEqual([]);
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
          // Labels on the zoomable topology canvas scale with the zoom level
          if (el.closest('.react-flow__viewport')) continue;
          const style = getComputedStyle(el);
          if (el.textContent?.trim() && parseFloat(style.fontSize) < 10 && style.display !== 'none') count++;
        }
        return count;
      });
      expect(tiny, `${name}: ${tiny} text elements with fontSize < 10px`).toBeLessThan(25);
    });
  });
}
