import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, waitForLoading } from './helpers';

test.describe('Dashboard - Firmware Card', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/');
    await waitForLoading(page);
  });

  test('should render firmware section on dashboard', async ({ page }) => {
    const main = page.locator('main');
    const text = await main.textContent();
    // Firmware card should be visible (even with "no firmware data" message)
    expect(text).toMatch(/firmware|version|up.to.date|no firmware/i);
  });

  test('should render without horizontal overflow', async ({ page }) => {
    await assertNoHorizontalOverflow(page);
  });

  test('firmware card should fit in viewport', async ({ page }) => {
    // Find the firmware-related card
    const firmwareSection = page.locator('[class*="firmware"], [class*="Firmware"]');
    if ((await firmwareSection.count()) > 0) {
      const box = await firmwareSection.first().boundingBox();
      const viewport = page.viewportSize();
      if (box && viewport) {
        expect(box.width).toBeLessThanOrEqual(viewport.width + 2);
      }
    }
  });
});
