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

test('application detail: visitors of our own services are listed apart from destinations', async ({ page }) => {
  await tableRows(page).filter({ hasText: 'HTTPS' }).first().click();
  const main = page.locator('main');
  await expect(main.getByText('Top Visitors')).toBeVisible();
  await expect(main.getByText('Top Destinations')).toBeVisible();
  await page.getByRole('tab', { name: /^Visitors/ }).click();
  const cards = main.locator('[class*="_destCard_"]');
  await expect(cards).toHaveCount(3);
  await expect(cards.filter({ hasText: 'dsl-24.example.net' })).toBeVisible();
  await page.getByRole('tab', { name: /^Destinations/ }).click();
  await expect(cards.first()).toBeVisible();
  await expect(cards.filter({ hasText: 'dsl-24.example.net' })).toHaveCount(0);

  // A link to the visitors of an application nobody connects to
  await navigateTo(page, '/traffic?app=Steam&tab=visitors');
  await expect(cards.first()).toBeVisible();
  await expect(page.getByRole('tab', { name: /^Destinations/ })).toHaveAttribute('aria-selected', 'true');
  await expect(page.getByRole('tab', { name: /^Visitors/ })).toHaveCount(0);
});

test('application detail: a service that only has visitors', async ({ page }) => {
  const visitor = { domain: 'edge.netflix.com', ip: '2001:db8:77::1', asn: null, port: 443, protocol: 'tcp', countryCode: 'DE', txBytes: 90, rxBytes: 10, totalBytes: 100, isInbound: true };
  const sum = { ...visitor, domain: null, ip: null, port: 0 };
  await page.route('**/api/v1/traffic/applications/destinations/**', route => route.fulfill({ json: [visitor, sum] }));
  await tableRows(page).first().click();
  const main = page.locator('main');
  await expect(main).toContainText('0 destinations · 2 visitors');
  await expect(main.getByText('Top Destinations')).toHaveCount(0);
  await expect(main.getByText('2001:db8:77::1 · port 443/tcp')).toBeVisible();
  await expect(main.getByText('Several visitors')).toBeVisible();
  // Its visitors' names don't put a service in a category
  await expect(main.getByText('Video Streaming')).toHaveCount(0);
  await page.getByRole('tab', { name: /^Visitors/ }).click();
  await expect(main.getByText('Several visitors')).toBeVisible();
  await expect(main.getByText('Video Streaming')).toHaveCount(0);
});

test('application detail: destinations stored as one sum have a name', async ({ page }) => {
  const sum = { domain: null, ip: null, asn: null, port: 0, protocol: 'udp', txBytes: 10, rxBytes: 90, totalBytes: 100 };
  let destinations: object[] = [{ ...sum, countryCode: 'DE' }];
  await page.route('**/api/v1/traffic/applications/destinations/**', route => route.fulfill({ json: destinations }));
  await tableRows(page).first().click();
  const main = page.locator('main');
  await expect(main.getByText('Several destinations')).toBeVisible();
  // They never have a network: no reason to suspect the GeoIP database
  await expect(main).toContainText('Small connections are added up without their network.');
  await expect(main).not.toContainText("GeoIP database isn't loaded");
  await page.getByRole('tab', { name: /^Destinations/ }).click();
  await expect(main.getByText('Several destinations')).toBeVisible();

  destinations = [{ ...sum, countryCode: null }];
  await page.getByRole('button', { name: 'Close', exact: true }).click();
  await tableRows(page).nth(1).click();
  await page.getByRole('tab', { name: /^Overview/ }).click();
  await expect(main).toContainText('No country data for these connections.');
  await expect(main).not.toContainText("GeoIP database isn't loaded");

  // Nor do they next to local addresses
  destinations = [{ ...sum, countryCode: null }, { ...sum, countryCode: null, ip: 'fd00::5' }];
  await page.getByRole('button', { name: 'Close', exact: true }).click();
  await tableRows(page).nth(2).click();
  await expect(main).toContainText('No network data for these connections.');
  await expect(main).toContainText('No country data for these connections.');
  await expect(main).not.toContainText("GeoIP database isn't loaded");
});

test('application detail: local destinations get no GeoIP hint', async ({ page }) => {
  const destination = { domain: null, asn: null, countryCode: null, port: 554, protocol: 'tcp', txBytes: 10, rxBytes: 90, totalBytes: 100 };
  let ips = ['192.168.188.52', 'fd00::5'];
  await page.route('**/api/v1/traffic/applications/destinations/**', (route) => route.fulfill({ json: ips.map(ip => ({ ...destination, ip })) }));
  const panel = page.locator('main');
  await tableRows(page).first().click();
  await expect(panel.getByText('All remote hosts have local addresses, which have no network or location data.')).toHaveCount(2);
  await expect(panel).not.toContainText("GeoIP database isn't loaded");

  // One public address without data means the GeoIP database is missing
  ips = ['192.168.188.52', '2001:db8::1'];
  await page.getByRole('button', { name: 'Close', exact: true }).click();
  await tableRows(page).nth(1).click();
  await expect(panel).toContainText("No ASN data — the GeoIP database isn't loaded.");
  await expect(panel).toContainText("No geo data — the GeoIP database isn't loaded.");
  await expect(panel).not.toContainText('All remote hosts have local addresses');
});
