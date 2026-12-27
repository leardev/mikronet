import {
  test,
  expect,
  apiRequest,
  exerciseTimeRange,
  expectDownload,
  expectSortableColumns,
  expectStickyDetailPanel,
  navigateTo,
  tableRows,
} from './fixtures';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/clients');
  await expect(tableRows(page)).toHaveCount(12);
});

test('search filters by name, IP and MAC and can be cleared', async ({ page }) => {
  const search = page.getByRole('searchbox', { name: /Search by IP/ });
  for (const term of ['Gaming', '192.168.1.110', 'DE:AD:BE:EF:00:0C']) {
    await search.fill(term);
    await expect(tableRows(page)).toHaveCount(1);
  }
  await page.getByRole('button', { name: 'Clear search' }).click();
  await expect(search).toHaveValue('');
  await expect(tableRows(page)).toHaveCount(12);
});

test('a client that runs a service lists its visitors', async ({ page }) => {
  await tableRows(page).filter({ hasText: 'NAS Server' }).click();
  const main = page.locator('main');
  await page.getByRole('tab', { name: 'Traffic' }).click();
  await expect(main.locator('[class*="_trafficServiceCard_"]').filter({ hasText: 'HTTPS' }).getByText('Visitor', { exact: true }).first()).toBeVisible();
  await page.getByRole('tab', { name: 'Details' }).click();
  await expect(main.getByText('Top Destinations')).toBeVisible();
  await expect(main.getByText('Top Visitors')).toBeVisible();
  await expect(main.getByText('dsl-24.example.net').first()).toBeVisible();
});

test('source filter narrows the list', async ({ page }) => {
  const source = page.locator('main select').first();
  await source.selectOption('UniFi');
  await expect(tableRows(page)).toHaveCount(0);
  // The wireless clients are reported by the router and by UniFi as well
  await source.selectOption('Mikrotik');
  await expect(tableRows(page)).toHaveCount(6);
  await source.selectOption('Multiple');
  await expect(tableRows(page)).toHaveCount(6);
  await expect(tableRows(page).filter({ hasText: 'iPhone 15 Pro' })).toHaveCount(1);
  await source.selectOption('');
});

test('external-only toggle, time range and refresh', async ({ page }) => {
  const external = page.getByRole('button', { name: 'External Only' });
  await external.click();
  await expect(external).toHaveClass(/active/);
  await external.click();
  await expect(external).not.toHaveClass(/active/);
  await exerciseTimeRange(page);
  const request = apiRequest(page, '/api/v1/clients');
  await page.getByRole('button', { name: 'Refresh data' }).click();
  await request;
});

test('export menu downloads CSV and JSON', async ({ page }) => {
  await page.getByRole('button', { name: 'Export' }).click();
  await expectDownload(page, page.getByRole('link', { name: /CSV/ }), /clients\.csv/);
  await page.getByRole('button', { name: 'Export' }).click();
  await expectDownload(page, page.getByRole('link', { name: /JSON/ }), /clients\.json/);
});

test('table sorts by every column', async ({ page }) => {
  await expectSortableColumns(page.locator('main table'), [
    'Name', 'Vendor', 'Connection', 'IP Address', 'Activity', 'Total', 'Download', 'Upload',
  ]);
});

test('row opens the detail panel with all tabs; expand, collapse and close', async ({ page }) => {
  await tableRows(page).filter({ hasText: 'Gaming PC' }).click();
  // The panel's header names the client
  await expect(page.locator('main [class*="_panelTitle_"]')).toContainText('Gaming PC');
  for (const tab of ['Traffic', 'Details', 'Sessions', 'Overview']) {
    const t = page.getByRole('tab', { name: tab, exact: true });
    await t.click();
    await expect(t).toHaveAttribute('aria-selected', 'true');
  }
  await expect(page.getByText('Display Name')).toBeVisible();
  await page.getByRole('button', { name: 'Expand panel' }).click();
  await page.getByRole('button', { name: 'Collapse panel' }).click();
  await expect(page.getByRole('button', { name: 'Expand panel' })).toBeVisible();
  await page.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(page.getByRole('tab', { name: 'Sessions' })).toHaveCount(0);
});

test('the detail panel fits in the window and scrolls under its header', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 560 });
  await tableRows(page).filter({ hasText: 'Gaming PC' }).click();
  await expectStickyDetailPanel(page);
});

test('a client opens and closes with the keyboard', async ({ page }) => {
  const name = tableRows(page).getByRole('button', { name: 'Gaming PC', exact: true });
  await expect(name).toHaveAttribute('aria-expanded', 'false');
  await name.focus();
  await page.keyboard.press('Enter');
  await expect(page.getByRole('tab', { name: 'Overview' })).toBeVisible();
  await expect(name).toHaveAttribute('aria-expanded', 'true');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('tab', { name: 'Overview' })).toHaveCount(0);
});

test('clicking the selected row again closes the panel', async ({ page }) => {
  const row = tableRows(page).filter({ hasText: 'iPad Air' });
  await row.click();
  await expect(page.getByRole('tab', { name: 'Overview' })).toBeVisible();
  await row.click();
  await expect(page.getByRole('tab', { name: 'Overview' })).toHaveCount(0);
});

test('sessions tab lists the seeded connection history', async ({ page }) => {
  await tableRows(page).filter({ hasText: 'MacBook Pro' }).click();
  await page.getByRole('tab', { name: 'Sessions', exact: true }).click();
  await expect(page.locator('main')).toContainText(/Connection History — \d+ active \/ \d+ total/);
});
