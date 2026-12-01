import { test, expect, deviceId, expectNoHorizontalOverflow, navigateTo } from './fixtures';

// Every device tab on the phone: no page overflow, tables scroll inside their box, touch targets
for (const tab of ['overview', 'health', 'ports', 'vpn', 'routing', 'queues', 'firewall']) {
  test(`${tab} tab fits the phone`, async ({ page }) => {
    const id = await deviceId(page, 'Main Router');
    await navigateTo(page, `/devices/${id}?tab=${tab}`);
    await expect(page.locator('main h1')).toHaveText('Main Router');
    await page.waitForTimeout(500);
    await expectNoHorizontalOverflow(page);
    const { small, total } = await page.evaluate(() => {
      const targets = [...document.querySelectorAll('main button, main a, main [role="button"]')];
      const small = targets.filter(t => {
        const r = t.getBoundingClientRect();
        return r.width > 0 && r.height > 0 && (r.width < 24 || r.height < 24);
      }).map(t => t.getAttribute('aria-label') || t.textContent?.trim().slice(0, 30));
      return { small, total: targets.length };
    });
    expect(small.length / Math.max(total, 1), `small targets: ${small.join(', ')}`).toBeLessThanOrEqual(0.2);
  });
}
