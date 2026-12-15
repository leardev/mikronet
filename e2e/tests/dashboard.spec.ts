import { test, expect, apiRequest, exerciseTimeRange, navigateTo } from './fixtures';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/');
});

test('shows the network summary, ISP and firmware status from the seeded data', async ({ page }) => {
  const main = page.locator('main');
  for (const label of ['Devices', 'Online', 'Clients', 'Download', 'Upload', 'Offline or error']) {
    await expect(main.getByText(label, { exact: true }).first()).toBeVisible();
  }
  // Online names the devices that are down
  await expect(main.getByRole('link', { name: /Online.*Office Switch down/ })).toBeVisible();
  await expect(main).toContainText('ISP Information');
  await expect(main).toContainText('203.0.113.42');
  await expect(main).toContainText(/Stable\s*7\.16\.2/);
  // The outdated device links to its page, with the version it would update to
  await expect(main.getByRole('link', { name: /Office Switch\s*7\.15\.3\s*7\.16\.2/ })).toBeVisible();
});

test('device issues come before the reference cards', async ({ page }) => {
  const issues = await page.locator('main').getByText('Device Issues', { exact: true }).boundingBox();
  const isp = await page.locator('main').getByText('ISP Information', { exact: true }).boundingBox();
  expect(issues!.y).toBeLessThan(isp!.y);
});

test('stat tiles link to their pages', async ({ page }) => {
  await page.locator('main').getByRole('link', { name: /^12\s*Clients/ }).click();
  await expect(page).toHaveURL(/\/clients$/);
});

test('latency cards follow the time range, including a custom one', async ({ page }) => {
  for (const host of ['Google', 'Cloudflare', 'Facebook']) {
    await expect(page.locator('main').getByText(host, { exact: true }).first()).toBeVisible();
  }
  await exerciseTimeRange(page);
});

test('refresh reloads the dashboard', async ({ page }) => {
  const request = apiRequest(page, '/api/v1/dashboard');
  await page.getByRole('button', { name: 'Refresh data' }).click();
  await request;
});

test('device tiles show every device, problems first', async ({ page }) => {
  const tiles = page.locator('main [class*="_deviceTile_"]');
  // Five MikroTik devices and the four of the UniFi console
  await expect(tiles).toHaveCount(9);
  // Office Switch is in error, so it leads
  await expect(tiles.first()).toContainText('Office Switch');
});
