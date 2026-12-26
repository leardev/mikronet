import type { Page } from '@playwright/test';
import { dialog, expect, navigateTo, openSettingsTab, test } from './fixtures';

const available = {
  enabled: true, status: 'available', currentVersion: '1.1.1', commit: null, latestVersion: '1.2.0',
  releasedAt: '2026-12-21T02:26:37Z', releaseUrl: 'https://github.com/leardev/mikronet/releases/tag/v1.2.0',
  checkedAt: '2026-12-21T03:00:00Z', error: null,
};

const mockStatus = (page: Page, status: object) =>
  page.route('**/api/v1/settings/updates', route => route.fulfill({ json: { ...available, ...status } }));

const updateLink = (page: Page) => page.getByRole('link', { name: 'Update available: v1.2.0' });
const reload = (page: Page) => page.getByRole('button', { name: 'This page is outdated — Reload' });

test('a new release is shown in the sidebar and explained in Settings', async ({ page }) => {
  await mockStatus(page, {});
  await navigateTo(page, '/');
  await expect(reload(page)).toHaveCount(0);
  await updateLink(page).click();
  await expect(page).toHaveURL(/\/settings$/);
  const main = page.locator('main');
  await expect(main).toContainText('Installed: v1.1.1');
  await expect(main).toContainText('MikroNet v1.2.0 is available');
  await expect(main).toContainText("Reloading this page doesn't update MikroNet.");
  await expect(main.getByRole('link', { name: 'Release notes' })).toHaveAttribute('href', available.releaseUrl);
  // Also with the sidebar collapsed to icons
  await page.getByRole('button', { name: 'Collapse sidebar' }).click();
  await expect(updateLink(page)).toBeVisible();
});

test('an outdated page asks for a reload only, not for an update too', async ({ page }) => {
  await mockStatus(page, {});
  await page.route('**/version.json', route => route.fulfill({ json: { buildId: 'another-build' } }));
  const status = page.waitForResponse('**/api/v1/settings/updates');
  await navigateTo(page, '/');
  await status;
  await expect(reload(page)).toBeVisible();
  await expect(updateLink(page)).toHaveCount(0);
});

for (const [status, text] of [
  [{ status: 'current', currentVersion: '1.2.0' }, 'This server is up to date.'],
  [{ status: 'unknown', currentVersion: null }, "This build doesn't know the commit it was made from."],
  [{ status: 'unknown', currentVersion: null, commit: 'abc12345' }, "GitHub doesn't know the commit this build was made from."],
] as const) {
  test(`no update is announced: ${text}`, async ({ page }) => {
    await mockStatus(page, status);
    await openSettingsTab(page, 'General');
    await expect(page.locator('main')).toContainText(text);
    await expect(updateLink(page)).toHaveCount(0);
  });
}

test('viewers see no update hint', async ({ page, loginAsViewer }) => {
  await loginAsViewer();
  let asked = false;
  await page.route('**/api/v1/settings/updates', route => { asked = true; return route.fulfill({ json: available }); });
  await navigateTo(page, '/');
  await expect(page.getByRole('navigation').getByRole('link', { name: 'Devices' })).toBeVisible();
  await expect(updateLink(page)).toHaveCount(0);
  expect(asked).toBe(false);
});

test('a failed check keeps the last result and says how old it is', async ({ page }) => {
  await mockStatus(page, { error: 'GitHub answered with an error (HTTP 500). Try again later.' });
  await openSettingsTab(page, 'General');
  const main = page.locator('main');
  await expect(main.getByRole('alert')).toContainText('HTTP 500');
  await expect(main).toContainText('Last successful check');
  await expect(main).toContainText('MikroNet v1.2.0 is available');
});

test('an alert rule for updates has no threshold or cooldown', async ({ page }) => {
  await openSettingsTab(page, 'Alerts');
  await page.getByRole('button', { name: /Add Rule/ }).click();
  const d = dialog(page, 'Add Alert Rule');
  await expect(d.getByLabel('Cooldown (minutes)')).toBeVisible();
  await d.getByLabel('Event Type').selectOption({ label: 'MikroNet update available' });
  await expect(d).toContainText('Sent once for each new MikroNet release.');
  await expect(d.getByLabel('Threshold (optional)')).toHaveCount(0);
  await expect(d.getByLabel('Cooldown (minutes)')).toHaveCount(0);
});
