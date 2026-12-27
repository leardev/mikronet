import { test, expect, exerciseTimeRange, expectSortableColumns, navigateTo, tableRows } from './fixtures';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/map');
  await expect(tableRows(page).first()).toBeVisible();
});

test('country table sorts by every column', async ({ page }) => {
  await expectSortableColumns(page.locator('main table'), ['Country', 'Download', 'Upload', 'Connections', 'Total']);
});

test('a country row expands into its detail and collapses again', async ({ page }) => {
  const us = tableRows(page).filter({ hasText: 'United States' }).first();
  await us.click();
  await expect(us).toHaveClass(/rowSelected/);
  await us.click();
  await expect(us).not.toHaveClass(/rowSelected/);
});

test('a country lists its visitors apart from its destinations', async ({ page }) => {
  await tableRows(page).filter({ hasText: 'France' }).first().click();
  const main = page.locator('main');
  await expect(main.getByText('Top Visitors')).toBeVisible();
  await expect(main.getByText('198.51.100.77')).toBeVisible();
  // Nobody connected to France, only from there
  await expect(main.getByText('Top Destinations')).toHaveCount(0);
});

test('destinations stored as one sum have a name', async ({ page }) => {
  const sum = { domain: null, ip: null, asn: null, countryCode: null, port: null, protocol: 'udp', txBytes: 10, rxBytes: 90, totalBytes: 100 };
  await page.route('**/api/v1/traffic/geo/US?*', async route => {
    const response = await route.fetch();
    await route.fulfill({ response, json: { ...await response.json(), topDestinations: [sum] } });
  });
  await tableRows(page).filter({ hasText: 'United States' }).first().click();
  await expect(page.locator('main').getByText('Several destinations')).toBeVisible();
});

test('home is the country of the internet connection, or central Europe when unknown', async ({ page }) => {
  const home = page.getByText('Your Network').locator('..');
  // The demo WAN addresses are documentation addresses, which are in no country
  await expect(home).toHaveAttribute('data-home', '50,10');

  await page.route('**/api/v1/dashboard', async route => {
    const response = await route.fetch();
    const body = await response.json();
    await route.fulfill({ response, json: { ...body, wanInfo: { ...body.wanInfo, countryCode: 'US' } } });
  });
  await page.reload();
  await expect(home).toHaveAttribute('data-home', '39,-98');
});

test('external-only toggles', async ({ page }) => {
  const external = page.getByRole('button', { name: 'External Only' });
  await external.click();
  await expect(external).toHaveClass(/active/);
  await external.click();
  await expect(external).not.toHaveClass(/active/);
});

test('time range', async ({ page }) => {
  // Every range change re-renders the globe, which CI renders in software WebGL. The selector
  // itself is covered on the other pages, so the map only checks that it follows a few changes.
  test.slow();
  await exerciseTimeRange(page, page.locator('main'), ['1h', '1w', '1d']);
});
