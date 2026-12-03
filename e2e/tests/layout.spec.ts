import { test, expect, navigateTo, trafficViews, dialog } from './fixtures';
import type { Page } from '@playwright/test';

const pages: [string, string, string][] = [
  ['Dashboard', '/', 'Dashboard'],
  ['Clients', '/clients', 'Clients'],
  ['Traffic', '/traffic', 'Traffic'],
  ['Connections', '/connections', 'Connections'],
  // Tabs of the Traffic section
  ['Map', '/map', 'Map'],
  ['Security', '/security', 'Security'],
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
  await page.getByRole('button', { name: 'Open search' }).click();
  await palette.getByRole('combobox').fill('core');
  await expect(palette.getByRole('option', { name: /^Core Switch 192/ })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(palette).toHaveCount(0);
});

test('the traffic pages share one menu entry and keep their addresses', async ({ page }) => {
  await navigateTo(page, '/connections');
  const menu = page.getByRole('complementary').getByRole('navigation');
  await expect(menu.getByRole('link', { name: 'Traffic', exact: true })).toHaveAttribute('aria-current', 'page');
  await expect(menu.getByRole('link', { name: 'Connections', exact: true })).toHaveCount(0);
  await trafficViews(page).getByRole('link', { name: 'Applications' }).click();
  await expect(page).toHaveURL(/\/traffic$/);
  await page.goBack();
  await expect(page).toHaveURL(/\/connections$/);
});

test('with one traffic module left, the menu names it and there are no tabs', async ({ page }) => {
  await page.route('**/api/v1/modules', async (route) => {
    const response = await route.fetch();
    const modules: { id: string; enabled: boolean }[] = await response.json();
    await route.fulfill({ response, json: modules.map(m => (['traffic', 'connections'].includes(m.id) ? { ...m, enabled: false } : m)) });
  });
  await navigateTo(page, '/map');
  const menu = page.getByRole('complementary').getByRole('navigation');
  await expect(menu.getByRole('link', { name: 'Map', exact: true })).toBeVisible();
  await expect(menu.getByRole('link', { name: 'Traffic', exact: true })).toHaveCount(0);
  await expect(trafficViews(page)).toHaveCount(0);
});

async function search(page: Page, text: string) {
  await page.keyboard.press('Control+K');
  const palette = dialog(page, 'Search');
  await palette.getByRole('combobox').fill(text);
  return palette;
}

test('search investigates an IP address', async ({ page }) => {
  await navigateTo(page, '/');
  // A known client: its own flows and DNS queries
  let palette = await search(page, '192.168.1.100');
  await expect(palette.getByRole('option', { name: /DNS queries/ })).toBeVisible();
  await palette.getByRole('option', { name: /Live connections/ }).click();
  await expect(page).toHaveURL(/\/connections\?client=/);
  // Any other address; the page that is already open follows the link
  palette = await search(page, '8.8.8.8');
  await expect(palette.getByRole('option', { name: /DNS queries/ })).toHaveCount(0);
  await palette.getByRole('option', { name: /Traffic history/ }).click();
  const field = page.getByRole('searchbox', { name: /Search by app/ });
  await expect(field).toHaveValue('8.8.8.8');
  palette = await search(page, '1.1.1.1');
  await palette.getByRole('option', { name: /Traffic history/ }).click();
  await expect(field).toHaveValue('1.1.1.1');
  await field.fill('');
  await expect(page).toHaveURL(/\/traffic$/);
  await expect(field).toHaveValue('');
});

test('search finds domains, applications, incidents and settings', async ({ page }) => {
  await navigateTo(page, '/');
  let palette = await search(page, 'google');
  await palette.getByRole('option', { name: /google.* quer(y|ies)$/ }).first().click();
  await expect(page).toHaveURL(/\/dns\?domain=/);
  palette = await search(page, 'https');
  await palette.getByRole('option', { name: /^HTTPS/ }).first().click();
  await expect(page).toHaveURL(/\/traffic\?app=HTTPS/);
  palette = await search(page, 'psu failed');
  await palette.getByRole('option', { name: /PSU 2 failed/ }).click();
  await expect(page).toHaveURL(/\/incidents\?incident=\d+/);
  palette = await search(page, 'telegram');
  await palette.getByRole('option', { name: 'Alerts' }).click();
  await expect(page).toHaveURL(/\/settings\?tab=alerts/);
});

test('search runs actions', async ({ page }) => {
  await navigateTo(page, '/');
  let palette = await search(page, 'light');
  await palette.getByRole('option', { name: 'Switch to light mode' }).click();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
  palette = await search(page, 'plan maint');
  await page.keyboard.press('Enter');
  await dialog(page, 'Plan maintenance').getByRole('button', { name: 'Cancel' }).click();
  await expect(page).toHaveURL(/tab=alerts$/);
  palette = await search(page, 'add router');
  await palette.getByRole('option', { name: 'Add RouterOS device' }).click();
  const form = dialog(page, 'Add RouterOS Device');
  await expect(form).toBeVisible();
  await form.getByRole('button', { name: 'Cancel' }).click();
  await expect(form).toHaveCount(0);
  await expect(page).toHaveURL(/\/devices$/);
});

test('viewers find no settings or admin actions', async ({ page, loginAsViewer }) => {
  await loginAsViewer();
  const palette = await search(page, 'maintenance');
  await expect(palette.getByRole('option', { name: /Plan maintenance|^Alerts$/ })).toHaveCount(0);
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

test.describe('signed out with OIDC on', () => {
  test.beforeEach(async ({ page }) => {
    // An identity provider that is never reached: nobody is signed in
    await page.route('**/api/v1/auth/oidc-config', (r) =>
      r.fulfill({ json: { enabled: true, authority: 'https://id.invalid', clientId: 'mikronet' } }));
    // Runs after the fixture's script, which seeds the admin token on every load
    await page.addInitScript(() => localStorage.removeItem('test_jwt_token'));
  });

  test('the menu is empty and only sign-in is offered', async ({ page }) => {
    await page.goto('/devices');
    await expect(page.getByText('Sign in to access the network dashboard.')).toBeVisible();
    await expect(page.getByRole('navigation').getByRole('link')).toHaveCount(0);
    await expect(page.getByRole('button', { name: 'Sign In' }).first()).toBeVisible();
  });
});
