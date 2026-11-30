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
