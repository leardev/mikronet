import { bottomNav, expect, expectNoHorizontalOverflow, navigateTo, test } from './fixtures';

test('toasts sit above the bottom bar, also with a system inset', async ({ page }) => {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Emulation.setSafeAreaInsetsOverride', { insets: { bottom: 34 } });
  // Answered here: the name is shared with the other tests
  await page.route('**/api/v1/settings/branding', route =>
    route.request().method() === 'PUT' ? route.fulfill({ json: { instanceName: 'Home Lab' } }) : route.fallback());
  await navigateTo(page, '/settings');
  await page.getByLabel('Instance name').fill('Home Lab');
  await page.getByRole('button', { name: 'Save', exact: true }).click();

  const toast = page.locator('[class*="_toast_"]').filter({ hasText: 'Instance name saved' });
  await expect(toast).toBeVisible();
  const box = (await toast.boundingBox())!;
  const nav = (await bottomNav(page).boundingBox())!;
  expect(box.y + box.height).toBeLessThan(nav.y);
  expect(nav.y - (box.y + box.height)).toBeLessThan(20);
  await expectNoHorizontalOverflow(page);
});
