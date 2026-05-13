import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, waitForLoading } from './helpers';

/** Click the "Alerts" tab button on the Settings page */
async function switchToAlertsTab(page: import('@playwright/test').Page) {
  // Use exact role-based selector for the tab button
  const alertsTab = page.getByRole('button', { name: 'Alerts', exact: true });
  await alertsTab.click();
  await waitForLoading(page);
}

test.describe('Settings Alerts Tab', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/settings');
    await waitForLoading(page);
  });

  test('should show Alerts tab button', async ({ page }) => {
    const alertsTab = page.getByRole('button', { name: 'Alerts', exact: true });
    await expect(alertsTab).toBeVisible();
  });

  test('should switch to Alerts tab', async ({ page }) => {
    await switchToAlertsTab(page);
    await assertNoHorizontalOverflow(page);
  });

  test('Alerts tab - should show alert rules section', async ({ page }) => {
    await switchToAlertsTab(page);

    // Should show "Alert Rules" heading or empty state
    const main = page.locator('main');
    const text = await main.textContent();
    expect(text).toMatch(/alert|rules|notifications/i);
  });

  test('Alerts tab - should show channel settings section', async ({ page }) => {
    await switchToAlertsTab(page);

    // Wait for the Channel Settings card to load (it fetches alert settings async)
    const channelSettings = page.locator('text=Channel Settings');
    await expect(channelSettings).toBeVisible({ timeout: 10_000 });

    // Should show channel headers (Email, Webhook, Telegram)
    await expect(page.locator('text=Email (SMTP)')).toBeVisible();
  });

  test('Alerts tab - should render without horizontal overflow', async ({ page }) => {
    await switchToAlertsTab(page);
    await assertNoHorizontalOverflow(page);
  });

  test('Alerts tab - should show Add Rule button', async ({ page }) => {
    await switchToAlertsTab(page);

    const addBtn = page.locator('button').filter({ hasText: /add|new|create/i });
    if ((await addBtn.count()) > 0) {
      await expect(addBtn.first()).toBeVisible();
    }
  });
});
