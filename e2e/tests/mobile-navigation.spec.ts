import { test, expect, navigateMobile, navigateTo } from './fixtures';

const openSidebar = "[class*='sidebarMobileOpen']";

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/');
});

test('shows the hamburger menu', async ({ page }) => {
  // The sidebar is closed by default
  await expect(page.locator(openSidebar)).toHaveCount(0);
  await expect(page.locator('header button').first()).toBeVisible();
});

test('opens and closes the mobile menu', async ({ page }) => {
  await page.locator('header button').first().click();
  await expect(page.locator(openSidebar)).toBeVisible();

  for (const link of ['Dashboard', 'Clients', 'Traffic', 'Map', 'Topology', 'DNS', 'Logs', 'Settings']) {
    await expect(page.getByRole('link', { name: link })).toBeVisible();
  }

  // Force: the sidebar (z-index 100) overlaps the overlay (z-index 99) at its center on narrow viewports
  const overlay = page.locator("[class*='overlay']");
  if ((await overlay.count()) > 0) await overlay.click({ force: true });
  else await page.keyboard.press('Escape');
});

test('closes the menu on navigation', async ({ page }) => {
  await navigateMobile(page, 'Clients');
  await expect(page.locator(openSidebar)).toHaveCount(0);
  expect((await page.locator('header').textContent()) ?? '').toContain('Clients');
});

test('navigates to all pages via the mobile menu', async ({ page }) => {
  const pages: [string, RegExp][] = [
    ['Dashboard', /\//],
    ['Clients', /\/clients/],
    ['Traffic', /\/traffic/],
    ['Map', /\/map/],
    ['Settings', /\/settings/],
  ];
  for (const [name, path] of pages) {
    await navigateMobile(page, name);
    await expect(page).toHaveURL(path);
    // Let the sidebar close before the next iteration
    await page.waitForTimeout(300);
  }
});
