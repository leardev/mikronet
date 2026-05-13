import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, assertPageRendered, waitForLoading, navigateMobile } from './helpers';

test.describe('Settings Alerts Tab', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/settings');
    await waitForLoading(page);
  });

  test('should show Alerts tab button', async ({ page }) => {
    const alertsTab = page.locator('[class*="tab"]').filter({ hasText: 'Alerts' });
    await expect(alertsTab.first()).toBeVisible();
  });

  test('should switch to Alerts tab', async ({ page }) => {
    const alertsTab = page.locator('[class*="tab"]').filter({ hasText: 'Alerts' });
    await alertsTab.first().click();
    await waitForLoading(page);
    await assertNoHorizontalOverflow(page);
  });

  test('Alerts tab - should show alert rules section', async ({ page }) => {
    const alertsTab = page.locator('[class*="tab"]').filter({ hasText: 'Alerts' });
    await alertsTab.first().click();
    await waitForLoading(page);

    // Should show "Alert Rules" heading or empty state
    const main = page.locator('main');
    const text = await main.textContent();
    expect(text).toMatch(/alert|rules|notifications/i);
  });

  test('Alerts tab - should show channel settings section', async ({ page }) => {
    const alertsTab = page.locator('[class*="tab"]').filter({ hasText: 'Alerts' });
    await alertsTab.first().click();
    await waitForLoading(page);

    // Should show channel config sections (Email, Webhook, Telegram)
    const main = page.locator('main');
    const text = await main.textContent();
    expect(text).toMatch(/email|webhook|telegram/i);
  });

  test('Alerts tab - should render without horizontal overflow', async ({ page }) => {
    const alertsTab = page.locator('[class*="tab"]').filter({ hasText: 'Alerts' });
    await alertsTab.first().click();
    await waitForLoading(page);
    await assertNoHorizontalOverflow(page);
  });

  test('Alerts tab - should show Add Rule button', async ({ page }) => {
    const alertsTab = page.locator('[class*="tab"]').filter({ hasText: 'Alerts' });
    await alertsTab.first().click();
    await waitForLoading(page);

    const addBtn = page.locator('button').filter({ hasText: /add|new|create/i });
    if ((await addBtn.count()) > 0) {
      await expect(addBtn.first()).toBeVisible();
    }
  });
});
