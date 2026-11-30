import { test, expect, clickSettingsTab, expectNoHorizontalOverflow, navigateTo } from './fixtures';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/settings');
});

test('shows the Alerts tab', async ({ page }) => {
  await expect(page.getByRole('tab', { name: 'Alerts', exact: true })).toBeVisible();
});

test('switches to the Alerts tab', async ({ page }) => {
  await clickSettingsTab(page, 'Alerts');
  await expectNoHorizontalOverflow(page);
});

test('shows the alert rules section', async ({ page }) => {
  await clickSettingsTab(page, 'Alerts');
  await expect(page.locator('main')).toContainText(/alert|rules|notifications/i);
});

test('shows the channel settings section', async ({ page }) => {
  await clickSettingsTab(page, 'Alerts');
  await expect(page.locator('text=Channel Settings')).toBeVisible();
  await expect(page.locator('text=Email (SMTP)')).toBeVisible();
});

test('renders without horizontal overflow', async ({ page }) => {
  await clickSettingsTab(page, 'Alerts');
  await expectNoHorizontalOverflow(page);
});

test('shows an add rule button', async ({ page }) => {
  await clickSettingsTab(page, 'Alerts');
  await expect(page.locator('button').filter({ hasText: /add|new|create/i }).first()).toBeVisible();
});
