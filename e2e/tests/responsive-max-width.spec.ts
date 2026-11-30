import { test, expect, waitForContent } from './fixtures';

const pages: [name: string, path: string][] = [
  ['Dashboard', '/'],
  ['Clients', '/clients'],
  ['Devices', '/devices'],
  ['Traffic', '/traffic'],
  ['DNS', '/dns'],
  ['Map', '/map'],
  ['Logs', '/logs'],
  ['Topology', '/topology'],
  ['Settings', '/settings'],
];

const widths = [768, 1024, 1280, 1440, 1920];
const elementCheckWidths = new Set([768, 1024, 1440]);
const gridCheckWidth = 768;

for (const [name, path] of pages) {
  // Loads the page fresh at each width (layout must be right on first render, not only after a
  // resize) and runs every layout check against that load.
  test(`${name} layout fits the viewport at all widths`, async ({ page }) => {
    test.setTimeout(180_000);
    const failures: string[] = [];

    for (const width of widths) {
      await page.setViewportSize({ width, height: 1080 });
      await page.goto(path);
      await waitForContent(page);

      const { scrollWidth, clientWidth } = await page.evaluate(() => ({
        scrollWidth: document.documentElement.scrollWidth,
        clientWidth: document.documentElement.clientWidth,
      }));
      if (scrollWidth > clientWidth)
        failures.push(`${name} at ${width}px: horizontal overflow detected (scrollWidth=${scrollWidth}, clientWidth=${width})`);

      const mainWidth = await page.evaluate(() => {
        const m = document.querySelector('main');
        return m ? m.getBoundingClientRect().width : -1;
      });
      if (mainWidth > width) failures.push(`${name} at ${width}px: main content width (${mainWidth}px) exceeds viewport width`);

      if (elementCheckWidths.has(width)) {
        const overflowing = await page.evaluate((vw) => {
          const main = document.querySelector('main');
          if (!main) return [];
          function isInsideOverflowContainer(el: Element) {
            let parent = el.parentElement;
            while (parent && parent !== main) {
              const ox = window.getComputedStyle(parent).overflowX;
              if (ox === 'auto' || ox === 'hidden' || ox === 'scroll') return true;
              parent = parent.parentElement;
            }
            return false;
          }
          const results: string[] = [];
          for (const el of main.querySelectorAll('*')) {
            const rect = el.getBoundingClientRect();
            if (rect.width > 0 && rect.right > vw + 1) {
              if (isInsideOverflowContainer(el)) continue;
              const cls = el.className?.toString().slice(0, 60) || '';
              results.push(`${el.tagName.toLowerCase()}.${cls} (width=${Math.round(rect.width)}, right=${Math.round(rect.right)})`);
            }
          }
          return [...new Set(results)].slice(0, 5);
        }, width);
        if (overflowing.length > 0)
          failures.push(`${name} at ${width}px: elements exceed viewport: ${overflowing.join('; ')}`);
      }

      if (width === gridCheckWidth) {
        // Grid/flex containers should wrap or stack: no card/grid item may overflow its parent
        const overflows = await page.evaluate(() => {
          let count = 0;
          const containers = document.querySelectorAll('[class*="grid"], [class*="stats"], [class*="columns"]');
          for (const container of containers) {
            const parentRect = container.getBoundingClientRect();
            for (const child of container.children) {
              const childRect = child.getBoundingClientRect();
              if (childRect.width > 0 && childRect.right > parentRect.right + 2) count++;
            }
          }
          return count;
        });
        if (overflows > 0)
          failures.push(`${name} at ${width}px: ${overflows} child element(s) overflow their grid/stats container`);
      }
    }

    expect(failures, failures.join('\n')).toEqual([]);
  });
}
