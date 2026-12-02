import { test, expect, navigateTo } from './fixtures';

const pages: [string, string, string][] = [
  ['Dashboard', '/', 'Dashboard'],
  ['Clients', '/clients', 'Clients'],
  ['Traffic', '/traffic', 'Traffic'],
  ['Connections', '/connections', 'Connections'],
  ['Security', '/security', 'Security'],
  ['Map', '/map', 'Map'],
  ['Topology', '/topology', 'Topology'],
  ['DNS', '/dns', 'DNS'],
  ['Watchdog', '/watchdog', 'Watchdog'],
  ['Logs', '/logs', 'Logs'],
  ['Reports', '/reports', 'Reports'],
  ['Settings', '/settings', 'Settings'],
];

test('every sidebar link opens its page', async ({ page }) => {
  await navigateTo(page, '/');
  const nav = page.getByRole('navigation');
  for (const [link, path, heading] of pages) {
    await nav.getByRole('link', { name: link, exact: true }).click();
    await expect(page).toHaveURL(new RegExp(`${path === '/' ? '/$' : path}`));
    await expect(page.getByRole('heading', { level: 1, name: heading })).toBeVisible();
  }
});

test('the sidebar is grouped and flags what needs attention', async ({ page }) => {
  // The Security tests acknowledge incidents in parallel, which takes them off the badge
  await page.route('**/api/v1/ids/summary*', async (route) => {
    const response = await route.fetch();
    await route.fulfill({ response, json: { ...(await response.json()), openCritical: 1 } });
  });
  await navigateTo(page, '/');
  const nav = page.getByRole('navigation');
  await expect(nav.locator('[class*="_sectionLabel_"]')).toHaveText(['Overview', 'Traffic', 'Monitoring', 'Admin']);
  // Seeded devices with issues or down, and an open critical incident
  await expect(nav.getByRole('link', { name: 'Devices', exact: true })).toHaveAttribute('title', /need attention/);
  await expect(nav.getByRole('link', { name: 'Security', exact: true })).toHaveAttribute('title', /open incident/);
});

test('search finds a client from the top bar and opens it', async ({ page }) => {
  await navigateTo(page, '/');
  await page.keyboard.press('Control+K');
  const palette = page.getByRole('dialog', { name: 'Search' });
  await expect(palette).toBeVisible();
  await palette.getByRole('combobox').fill('192.168.1.100');
  await expect(palette.getByRole('option', { name: /Gaming PC/ })).toBeVisible();
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/\/clients\?client=\d+/);
  await expect(page.locator('main [class*="_panelTitle_"]')).toContainText('Gaming PC');

  // The top-bar button opens it too, and Escape closes it
  await page.getByRole('button', { name: 'Search pages, devices and clients' }).click();
  await palette.getByRole('combobox').fill('core');
  await expect(palette.getByRole('option', { name: /Core Switch/ })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(palette).toHaveCount(0);
});

test('sidebar collapses to icons and expands again', async ({ page }) => {
  await navigateTo(page, '/');
  await page.getByRole('button', { name: 'Collapse sidebar' }).click();
  const expand = page.getByRole('button', { name: 'Expand sidebar' });
  await expect(expand).toBeVisible();
  // Collapsed links keep their names as tooltips and still navigate
  await page.getByRole('navigation').getByRole('link', { name: 'Clients' }).click();
  await expect(page).toHaveURL(/\/clients/);
  await expand.click();
  await expect(page.getByRole('button', { name: 'Collapse sidebar' })).toBeVisible();
});

test('the signed-in user is shown, and sign out keeps a token session signed in', async ({ page }) => {
  await navigateTo(page, '/');
  await expect(page.getByRole('complementary')).toContainText('e2e-admin');
  // Without OIDC there is no identity provider to sign out of: the button is inert
  await page.getByRole('button', { name: 'Sign Out' }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'Dashboard' })).toBeVisible();
  await expect(page.getByRole('complementary')).toContainText('e2e-admin');
});
