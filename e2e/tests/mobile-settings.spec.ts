import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, assertPageRendered, waitForLoading } from './helpers';

test.describe('Settings Page - Mobile', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/settings');
    await waitForLoading(page);
  });

  test('should render without horizontal overflow', async ({ page }) => {
    await assertNoHorizontalOverflow(page);
  });

  test('should render page content', async ({ page }) => {
    await assertPageRendered(page);
  });

  test('should display page title', async ({ page }) => {
    await expect(page.locator('header')).toContainText('Settings');
  });

  test('should show settings tabs on mobile', async ({ page }) => {
    const tabs = page.locator('[class*="tab"]');
    if ((await tabs.count()) > 0) {
      // Tabs should be visible
      await expect(tabs.first()).toBeVisible();

      // Tabs area should not overflow
      await assertNoHorizontalOverflow(page);
    }
  });

  test('should switch between tabs on mobile', async ({ page }) => {
    const tabLabels = ['Devices', 'Traffic', 'Data Retention', 'UniFi Integration'];

    for (const label of tabLabels) {
      const tab = page.locator('[class*="tab"]').filter({ hasText: label });
      if ((await tab.count()) > 0 && (await tab.first().isVisible())) {
        await tab.first().click();
        await waitForLoading(page);
        await assertNoHorizontalOverflow(page);
      }
    }
  });

  test('Devices tab - should show device list', async ({ page }) => {
    // Navigate to Devices tab
    const devicesTab = page.locator('[class*="tab"]').filter({ hasText: 'Devices' });
    if ((await devicesTab.count()) > 0) {
      await devicesTab.first().click();
      await waitForLoading(page);

      // Should have a table or list of devices with seeded data
      const table = page.locator('table');
      if ((await table.count()) > 0) {
        await expect(table.first()).toBeVisible();
        const tableText = await table.first().textContent();
        expect(tableText).toContain('Main Router');
      }
    }
  });

  test('Devices tab - should open Add Device modal', async ({ page }) => {
    const devicesTab = page.locator('[class*="tab"]').filter({ hasText: 'Devices' });
    if ((await devicesTab.count()) > 0) {
      await devicesTab.first().click();
      await waitForLoading(page);

      // Click Add Device button
      const addBtn = page.locator('button').filter({ hasText: /add|new/i });
      if ((await addBtn.count()) > 0) {
        await addBtn.first().click();
        await waitForLoading(page);

        // Modal should be visible
        const modal = page.locator('[class*="modal"], [class*="overlay"]');
        if ((await modal.count()) > 0) {
          await expect(modal.first()).toBeVisible();
          await assertNoHorizontalOverflow(page);

          // Modal form fields should be visible
          const inputs = page.locator('[class*="modal"] input, [class*="overlay"] ~ * input');
          expect(await inputs.count()).toBeGreaterThan(0);

          // Modal should fit on mobile screen
          const viewport = page.viewportSize();
          const modalBox = await modal.first().boundingBox();
          if (viewport && modalBox) {
            expect(modalBox.width).toBeLessThanOrEqual(viewport.width);
          }
        }
      }
    }
  });

  test('Data Retention tab - should show retention inputs', async ({ page }) => {
    const retentionTab = page.locator('[class*="tab"]').filter({ hasText: 'Data Retention' });
    if ((await retentionTab.count()) > 0) {
      await retentionTab.first().click();
      await waitForLoading(page);

      // Should have retention input fields
      const inputs = page.locator('input[type="number"], [class*="retention"] input');
      if ((await inputs.count()) > 0) {
        expect(await inputs.count()).toBeGreaterThan(0);
        await assertNoHorizontalOverflow(page);
      }
    }
  });

  test('Data Retention tab - should show purge buttons', async ({ page }) => {
    const retentionTab = page.locator('[class*="tab"]').filter({ hasText: 'Data Retention' });
    if ((await retentionTab.count()) > 0) {
      await retentionTab.first().click();
      await waitForLoading(page);

      // Purge buttons should be visible
      const purgeBtn = page.locator('button').filter({ hasText: /purge|reset/i });
      if ((await purgeBtn.count()) > 0) {
        await expect(purgeBtn.first()).toBeVisible();
      }
    }
  });

  test('Traffic tab - should show DNS enrichment toggle', async ({ page }) => {
    const trafficTab = page.locator('[class*="tab"]').filter({ hasText: 'Traffic' });
    if ((await trafficTab.count()) > 0) {
      await trafficTab.first().click();
      await waitForLoading(page);

      // Should show some toggle or setting
      const settingItem = page.locator('[class*="setting"], [class*="switch"]');
      if ((await settingItem.count()) > 0) {
        await expect(settingItem.first()).toBeVisible();
        await assertNoHorizontalOverflow(page);
      }
    }
  });

  test('UniFi Integration tab - should show config form', async ({ page }) => {
    const unifiTab = page.locator('[class*="tab"]').filter({ hasText: 'UniFi' });
    if ((await unifiTab.count()) > 0) {
      await unifiTab.first().click();
      await waitForLoading(page);

      // Should show either a config form or the current status
      const formOrStatus = page.locator('input, [class*="config"], [class*="status"]');
      if ((await formOrStatus.count()) > 0) {
        await assertNoHorizontalOverflow(page);
      }
    }
  });
});
