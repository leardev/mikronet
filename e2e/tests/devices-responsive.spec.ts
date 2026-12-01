import { test, expect, deviceId, waitForContent } from './fixtures';

// Device page tabs at tablet and desktop widths (the device list is covered by PAGES)
const widths = [768, 1024, 1440, 1920];

for (const tab of ['overview', 'health', 'ports', 'vpn', 'routing', 'queues', 'firewall']) {
  test(`${tab} tab fits the viewport at all widths`, async ({ page }) => {
    test.setTimeout(120_000);
    const id = await deviceId(page, 'Main Router');
    const failures: string[] = [];
    for (const width of widths) {
      await page.setViewportSize({ width, height: 1080 });
      await page.goto(`/devices/${id}?tab=${tab}${tab === 'ports' ? '&port=sfp-sfpplus1' : ''}`);
      await waitForContent(page);
      const result = await page.evaluate((vw) => {
        const overflow = document.documentElement.scrollWidth > document.documentElement.clientWidth;
        const main = document.querySelector('main');
        const out: string[] = [];
        if (main) {
          for (const el of main.querySelectorAll('*')) {
            const rect = el.getBoundingClientRect();
            if (rect.width === 0 || rect.right <= vw + 1) continue;
            let clipped = false;
            for (let p = el.parentElement; p && p !== main; p = p.parentElement) {
              const ox = getComputedStyle(p).overflowX;
              if (ox === 'auto' || ox === 'hidden' || ox === 'scroll') { clipped = true; break; }
            }
            if (!clipped) out.push(`${el.tagName.toLowerCase()}.${el.className.toString().slice(0, 40)}`);
          }
        }
        return { overflow, out: [...new Set(out)].slice(0, 5) };
      }, width);
      if (result.overflow) failures.push(`${width}px: horizontal overflow`);
      if (result.out.length) failures.push(`${width}px: ${result.out.join('; ')}`);
    }
    expect(failures, failures.join('\n')).toEqual([]);
  });
}
