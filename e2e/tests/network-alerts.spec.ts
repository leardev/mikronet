import type { Page } from '@playwright/test';
import { test, expect, deviceId, navigateTo } from './fixtures';

// Network issues (duplicate IP address, unknown DHCP server) on the dashboard and the router's Overview.
// The seeded data has none, so they are added to the real answers here.

function networkIssues(id: string) {
  const since = new Date(Date.now() - 10 * 60_000).toISOString();
  return [
    { id: `${id}:ip_conflict:192.168.1.20`, deviceId: id, area: 'ip_conflict', severity: 'warning', title: '192.168.1.20 is used by 2 devices', item: '192.168.1.20', label: '192.168.1.20', since, tab: 'overview', itemParam: null },
    { id: `${id}:dhcp:bridge|6C:3B:6B:00:00:01`, deviceId: id, area: 'dhcp', severity: 'critical', title: 'Unknown DHCP server on bridge: 6C:3B:6B:00:00:01 (Mikrotik)', item: 'bridge|6C:3B:6B:00:00:01', label: 'DHCP on bridge', since, tab: 'overview', itemParam: null },
  ];
}

async function withNetworkIssues(page: Page): Promise<string> {
  await navigateTo(page, '/');
  const id = await deviceId(page, 'Main Router');
  await page.route('**/api/v1/issues', async (route) => {
    const response = await route.fetch();
    const body = await response.json();
    body.issues = [...networkIssues(id).map(i => ({ ...i, deviceName: 'Main Router', deviceType: 'RouterOsRouter' })), ...body.issues];
    await route.fulfill({ response, json: body });
  });
  await page.route(`**/api/v1/devices/${id}/issues`, async (route) => {
    const response = await route.fetch();
    await route.fulfill({ response, json: [...networkIssues(id), ...(await response.json())] });
  });
  return id;
}

async function expectClientSearch(page: Page) {
  await expect(page).toHaveURL(/\/clients\?q=192\.168\.1\.20$/);
  await expect(page.getByPlaceholder('Search by IP, MAC, name, or vendor...')).toHaveValue('192.168.1.20');
}

test('network issues get their own chip on the dashboard; a duplicate IP leads to its clients', async ({ page }) => {
  await withNetworkIssues(page);
  await navigateTo(page, '/');
  const chips = page.getByRole('group', { name: 'Filter issues' });
  await chips.getByRole('button', { name: 'Network 2' }).click();
  const conflict = page.getByRole('link', { name: /Network · 192\.168\.1\.20 is used by 2 devices/ });
  await expect(conflict).toHaveAttribute('href', '/clients?q=192.168.1.20');
  // The unknown DHCP server opens the router it was seen on
  await expect(page.getByRole('link', { name: /Network · Unknown DHCP server on bridge/ })).toHaveAttribute('href', /\/devices\/[^?]+\?tab=overview$/);
  await conflict.click();
  await expectClientSearch(page);
});

test("the router's overview lists network issues without a link back to itself", async ({ page }) => {
  const id = await withNetworkIssues(page);
  await navigateTo(page, `/devices/${id}`);
  const main = page.locator('main');
  await expect(main.getByText('Network · Unknown DHCP server on bridge: 6C:3B:6B:00:00:01 (Mikrotik)')).toBeVisible();
  await expect(main.getByRole('link', { name: /Unknown DHCP server/ })).toHaveCount(0);
  const conflict = main.getByRole('link', { name: /192\.168\.1\.20 is used by 2 devices.*Show clients/ });
  await conflict.click();
  await expectClientSearch(page);
});
