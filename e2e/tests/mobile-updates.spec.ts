import { bottomNav, expect, expectNoHorizontalOverflow, navigateTo, sheet, test } from './fixtures';

const available = {
  enabled: true, status: 'available', currentVersion: '1.1.1', commit: null, latestVersion: '1.2.0',
  releasedAt: '2026-12-21T02:26:37Z', releaseUrl: 'https://github.com/leardev/mikronet/releases/tag/v1.2.0',
  checkedAt: '2026-12-21T03:00:00Z', error: null,
};

test.beforeEach(async ({ page }) => {
  await page.route('**/api/v1/settings/updates', route => route.fulfill({ json: available }));
});

test('a new release is listed under More and opens Settings', async ({ page }) => {
  await navigateTo(page, '/');
  await bottomNav(page).getByRole('button', { name: 'More' }).click();
  await sheet(page).getByRole('link', { name: 'Update available: v1.2.0' }).click();
  await expect(page).toHaveURL(/\/settings$/);
  await expect(sheet(page)).toHaveCount(0);
  await expect(page.locator('main')).toContainText('MikroNet v1.2.0 is available');
  await expectNoHorizontalOverflow(page);
});

test('an outdated page only offers to reload', async ({ page }) => {
  await page.route('**/version.json', route => route.fulfill({ json: { buildId: 'another-build' } }));
  await navigateTo(page, '/');
  await expect(page.locator('header').getByRole('button', { name: 'Reload', exact: true })).toBeVisible();
  await bottomNav(page).getByRole('button', { name: 'More' }).click();
  await expect(sheet(page)).toBeVisible();
  await expect(sheet(page).getByRole('link', { name: /Update available/ })).toHaveCount(0);
});
