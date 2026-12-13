import { test, expect, navigateTo, tableRows } from './fixtures';

// A failed request must not look like an empty network
const PAGES = [
  { path: '/', api: '**/api/v1/dashboard', what: 'the dashboard', empty: 'Connect a device to get started.' },
  { path: '/clients', api: /\/api\/v1\/clients(\?|$)/, what: 'clients', empty: 'No clients' },
  { path: '/traffic', api: '**/api/v1/traffic/applications?*', what: 'traffic', empty: 'No traffic data' },
  { path: '/connections', api: '**/api/v1/connections/active*', what: 'connections', empty: 'No active connections' },
  { path: '/topology', api: '**/api/v1/topology', what: 'the topology', empty: 'No topology data' },
  { path: '/logs', api: '**/api/v1/logs*', what: 'the log', empty: 'No log entries yet' },
  { path: '/dns', api: '**/api/v1/dns/stats*', what: 'DNS lookups', empty: 'No DNS data yet' },
  // Including the live countries, which stand in for missing history
  { path: '/map', api: /\/api\/v1\/traffic\/geo/, what: 'traffic by country', empty: 'No geo traffic data' },
  { path: '/security', api: '**/api/v1/ids/incidents?*', what: 'incidents', empty: 'No incidents in this time range' },
  { path: '/watchdog', api: '**/api/v1/watchdog?*', what: 'watchdog targets', empty: 'No watchdog targets' },
  { path: '/security?tab=rules', api: '**/api/v1/ids/rules', what: 'rules', empty: 'Severity' },
  { path: '/security?tab=feeds', api: '**/api/v1/ids/feeds', what: 'feeds', empty: 'Entries' },
  { path: '/reports', api: /\/api\/v1\/reports\?/, what: 'reports', empty: 'No reports yet' },
  { path: '/settings?tab=alerts', api: '**/api/v1/alerts/notifications*', what: 'notifications', empty: 'Notifications will appear here' },
  { path: '/settings?tab=alerts', api: '**/api/v1/alerts/settings', what: 'the channel settings', empty: 'Email (SMTP)' },
  { path: '/settings?tab=traffic', api: '**/api/v1/cloudflare/config', what: 'the Cloudflare settings', empty: 'Account ID' },
  { path: '/settings?tab=auth', api: '**/api/v1/auth/oidc-config/admin', what: 'the sign-in settings', empty: 'Client ID' },
  { path: '/devices', api: '**/api/v1/devices', what: 'devices', empty: 'No devices yet' },
  { path: '/problems', api: '**/api/v1/incidents?*', what: 'problems', empty: 'No open problems' },
];

for (const { path, api, what, empty } of PAGES) {
  test(`${path} says when it can't load ${what}, and tries again`, async ({ page }) => {
    let down = true;
    await page.route(api, (route) => (down ? route.fulfill({ status: 500, json: { title: 'Internal error', status: 500 } }) : route.fallback()));
    await navigateTo(page, path);
    const error = page.getByRole('alert').filter({ hasText: `Couldn't load ${what}` });
    await expect(error).toBeVisible();
    await expect(page.locator('main')).not.toContainText(empty);
    down = false;
    // Polled pages may recover on their own before the click
    await error.getByRole('button', { name: 'Try again' }).click({ timeout: 2_000 }).catch(() => {});
    await expect(error).toHaveCount(0);
  });
}

test('a failed detail request is not shown as "no data"', async ({ page }) => {
  await page.route('**/api/v1/traffic/applications/destinations/**', (route) => route.fulfill({ status: 500, json: { title: 'Internal error', status: 500 } }));
  await navigateTo(page, '/traffic');
  await tableRows(page).first().click();
  await expect(page.getByRole('alert').filter({ hasText: "Couldn't load destinations" })).toBeVisible();
  await expect(page.locator('main')).not.toContainText('No destination data');
  // What did load stays
  await page.getByRole('tab', { name: /^Clients/ }).click();
  await expect(page.locator('main')).not.toContainText("Couldn't load");
});

test('the security tiles show no count when the summary fails', async ({ page }) => {
  await page.route('**/api/v1/ids/summary*', (route) => route.fulfill({ status: 500, json: { title: 'Internal error', status: 500 } }));
  await navigateTo(page, '/security');
  const strip = page.locator('main .stat-strip');
  await expect(strip).toContainText('Open critical');
  await expect(strip).toContainText('—');
  await expect(strip).not.toContainText('0');
});
