import { test, expect, expectFitsViewport, expectNoHorizontalOverflow, navigateTo } from './fixtures';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/');
});

test('renders the firmware section', async ({ page }) => {
  // The firmware card fills in after its own request, which takes a while on a slow CI runner
  await expect(page.locator('main')).toContainText(/firmware|version|up.to.date/i, { timeout: 15_000 });
});

test('renders without horizontal overflow', async ({ page }) => {
  await expectNoHorizontalOverflow(page);
});

test('firmware card fits in the viewport', async ({ page }) => {
  const card = page.locator("[class*='firmware']");
  if ((await card.count()) > 0) await expectFitsViewport(page, card.first(), 'Firmware card');
});
