import { test, expect, apiRequest, exerciseTimeRange, expectDownload, expectSortableColumns, expectStickyDetailPanel, navigateTo, tableRows } from './fixtures';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/traffic');
  await expect(tableRows(page).first()).toBeVisible();
});

test('bandwidth timeline switches between applications and clients and toggles series', async ({ page }) => {
  for (const name of ['By Client', 'By Application']) {
    const tab = page.getByRole('tab', { name, exact: true });
    await tab.click();
    await expect(tab).toHaveAttribute('aria-selected', 'true');
  }
  const legend = page.locator('[class*="legendItem"]');
  await expect(legend.first()).toBeVisible();
  const series = legend.nth(1);
  await series.click();
  await expect(series).toHaveClass(/Dimmed/);
  await series.click();
  await expect(series).not.toHaveClass(/Dimmed/);
});

test('external-only, time range, export and refresh', async ({ page }) => {
  const external = page.getByRole('button', { name: 'External Only' });
  await external.click();
  await expect(external).toHaveClass(/active/);
  await external.click();
  await exerciseTimeRange(page);
  await page.getByRole('button', { name: 'Export' }).click();
  await expectDownload(page, page.getByRole('link', { name: /CSV/ }), /traffic.*\.csv/);
  const request = apiRequest(page, '/api/v1/traffic/applications');
  await page.getByRole('button', { name: 'Refresh data' }).click();
  await request;
});

test('a top-applications bubble opens the application, a second click closes it', async ({ page }) => {
  // The bubbles are the second view of the application list
  await page.getByRole('radio', { name: 'Bubbles' }).click();
  const bubble = page.locator('[class*="_bubble_"]').filter({ hasText: 'HTTPS' }).first();
  await bubble.click();
  await expect(bubble).toHaveClass(/bubbleSelected/);
  await expect(page.getByRole('tab', { name: /^Destinations/ })).toBeVisible();
  await bubble.click();
  await expect(page.getByRole('tab', { name: /^Destinations/ })).toHaveCount(0);
});

test('search filters the application table', async ({ page }) => {
  const search = page.getByRole('searchbox', { name: /Search by app/ });
  await search.fill('Steam');
  await expect(tableRows(page).filter({ hasText: 'Steam' }).first()).toBeVisible();
  await expect(tableRows(page).filter({ hasText: 'Discord' })).toHaveCount(0);
  await search.fill('');
  await expect(tableRows(page).filter({ hasText: 'Discord' }).first()).toBeVisible();
});

test('table sorts by every column', async ({ page }) => {
  await expectSortableColumns(page.locator('main table'), ['Application', 'Download', 'Upload', 'Total', '%']);
});

test('the application panel fits in the window and scrolls under its header', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 560 });
  await tableRows(page).filter({ hasText: 'HTTPS' }).first().click();
  await expectStickyDetailPanel(page);
});

test('application detail: tabs, more links, expand and close', async ({ page }) => {
  await tableRows(page).filter({ hasText: 'HTTPS' }).first().click();
  for (const name of [/^Destinations/, /^Clients/, /^Overview/]) {
    const tab = page.getByRole('tab', { name });
    await tab.click();
    await expect(tab).toHaveAttribute('aria-selected', 'true');
  }
  const more = page.locator('[class*="moreLink"]');
  if (await more.count()) {
    await more.first().click();
    await expect(page.getByRole('tab', { name: /^(Destinations|Clients)/, selected: true })).toBeVisible();
  }
  await page.getByRole('button', { name: 'Expand panel' }).click();
  await page.getByRole('button', { name: 'Collapse panel' }).click();
  await page.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(page.getByRole('tab', { name: /^Destinations/ })).toHaveCount(0);
});
