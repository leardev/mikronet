import { test, expect, apiRequest, columnTexts, exerciseTimeRange, expectSortableColumns, navigateTo } from './fixtures';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/');
});

test('shows the network summary, ISP and firmware status from the seeded data', async ({ page }) => {
  const main = page.locator('main');
  for (const label of ['Devices', 'Online', 'Clients', 'Download', 'Upload', 'Alerts']) {
    await expect(main.getByText(label, { exact: true }).first()).toBeVisible();
  }
  await expect(main).toContainText('ISP Information');
  await expect(main).toContainText('203.0.113.42');
  await expect(main).toContainText(/Latest Stable\s*7\.16\.2/);
  await expect(main).toContainText(/Outdated Devices \(1\)/);
  await expect(main).toContainText('Office Switch');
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

test('device table sorts by every column', async ({ page }) => {
  const table = page.locator('main table');
  await expect(table.locator('tbody tr')).toHaveCount(5);
  await expectSortableColumns(table, ['Status', 'Name', 'Source', 'Type', 'IP Address', 'Model']);
  // Name ascending, then descending
  const name = table.getByRole('columnheader', { name: 'Name', exact: true });
  await name.click();
  const first = await columnTexts(table, 1);
  await name.click();
  expect(await columnTexts(table, 1)).toEqual([...first].reverse());
});
