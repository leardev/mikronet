import { test, expect, clickSettingsTab, expectNoHorizontalOverflow, expectPageRendered, navigateTo } from './fixtures';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/settings');
});

test('shows the Audit Log tab', async ({ page }) => {
  await expect(page.getByRole('tab', { name: 'Audit Log', exact: true })).toBeVisible();
});

test('switches to the Audit Log tab', async ({ page }) => {
  await clickSettingsTab(page, 'Audit Log');
  await expectNoHorizontalOverflow(page);
});

test('renders content', async ({ page }) => {
  await clickSettingsTab(page, 'Audit Log');
  await expect(page.locator('main')).toContainText(/audit|log|entries|no audit/i);
});

test('renders pagination or the empty state', async ({ page }) => {
  await clickSettingsTab(page, 'Audit Log');
  await expectPageRendered(page);
});

test('renders without horizontal overflow', async ({ page }) => {
  await clickSettingsTab(page, 'Audit Log');
  await expectNoHorizontalOverflow(page);
});
