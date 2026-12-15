import type { Page } from '@playwright/test';
import { test, expect, apiRequest, expectSortableColumns, navigateTo, openDropdown, tableRows } from './fixtures';

// Live data comes from the demo feed (backend demo mode refreshes the seeded router's snapshot)

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/connections');
  await expect(tableRows(page).first()).toBeVisible({ timeout: 20_000 });
});

async function rowCount(page: Page): Promise<number> {
  return tableRows(page).count();
}

/** Opens the "More filters" panel (protocols, ports, ASN, countries, keep-closed, switches) unless it's open. */
async function moreFilters(page: Page): Promise<void> {
  const button = page.getByRole('button', { name: /^More filters/ });
  if ((await button.getAttribute('aria-expanded')) !== 'true') await button.click();
}

const SECONDARY = new Set(['Protocols', 'ASN', 'Countries']);

test('each filter dropdown narrows the table and writes the URL; Clear all resets it', async ({ page }) => {
  const total = await rowCount(page);
  const filters: [label: string, option: RegExp, param: string][] = [
    ['Clients', /Gaming PC/, 'client'],
    ['Protocols', /^UDP/, 'protocol'],
    ['Applications', /^DNS/, 'application'],
    ['ASN', /CLOUDFLARENET/, 'asn'],
    ['Countries', /United States/, 'country'],
  ];
  for (const [label, option, param] of filters) {
    if (SECONDARY.has(label)) await moreFilters(page);
    const panel = await openDropdown(page, label);
    await panel.locator('label').filter({ hasText: option }).first().click();
    await expect(page).toHaveURL(new RegExp(`[?&]${param}=`));
    await expect.poll(() => rowCount(page)).toBeLessThan(total);
    await panel.getByRole('button', { name: 'Clear all' }).click();
    await expect(page).not.toHaveURL(new RegExp(`[?&]${param}=`));
    await page.keyboard.press('Escape');
    await page.locator('main h1').click();
  }
});

test('a filter option can be excluded instead of included, and un-excluded again', async ({ page }) => {
  const total = await rowCount(page);
  await moreFilters(page);
  const panel = await openDropdown(page, 'Protocols');
  await panel.getByRole('button', { name: /^Exclude UDP/ }).click();
  // `!UDP` in the URL, percent-encoded or not
  await expect(page).toHaveURL(/[?&]protocol=(!|%21)UDP/);
  await expect(panel.getByRole('checkbox', { name: /UDP \(excluded\)/ })).toBeChecked();
  await expect.poll(() => rowCount(page)).toBeLessThan(total);
  await expect.poll(() => rowCount(page)).toBeGreaterThan(0);
  const withoutUdp = await rowCount(page);

  await panel.getByRole('button', { name: /^Stop excluding UDP/ }).click();
  await expect(page).not.toHaveURL(/[?&]protocol=/);
  await expect.poll(() => rowCount(page)).toBeGreaterThan(withoutUdp);
});

test('a filter dropdown searches its options', async ({ page }) => {
  const panel = await openDropdown(page, 'Applications');
  await panel.getByRole('searchbox').fill('Spot');
  await expect(panel.getByRole('checkbox', { name: /Spotify/ })).toBeAttached();
  await expect(panel.getByRole('checkbox', { name: /^Netflix/ })).toHaveCount(0);
});

test('destination and port filters, then Clear filters', async ({ page }) => {
  const total = await rowCount(page);
  await page.getByRole('searchbox', { name: 'Destination IP or host' }).fill('1.1.1.1');
  await expect(page).toHaveURL(/destination=1\.1\.1\.1/);
  await expect.poll(() => rowCount(page)).toBeLessThan(total);
  await moreFilters(page);
  await page.getByRole('spinbutton', { name: 'Destination port' }).fill('443');
  await expect(page).toHaveURL(/dstPort=443/);
  await page.getByRole('spinbutton', { name: 'Source port' }).fill('40000');
  await expect(page).toHaveURL(/srcPort=40000/);
  await page.getByRole('button', { name: 'Clear filters' }).click();
  await expect(page).not.toHaveURL(/destination=|dstPort=|srcPort=/);
  // Clearing also turns off the default Only transferring, so idle and closed flows show too
  await expect(page).toHaveURL(/hideIdle=0/);
  await expect.poll(() => rowCount(page)).toBeGreaterThanOrEqual(total);
  await moreFilters(page);
  await expect(page.getByRole('checkbox', { name: 'Only transferring' })).not.toBeChecked();
});

test('port steppers change the port filter', async ({ page }) => {
  await moreFilters(page);
  const dst = page.getByRole('spinbutton', { name: 'Destination port' });
  await dst.fill('442');
  await dst.locator('xpath=..').getByRole('button', { name: 'Increase' }).click();
  await expect(dst).toHaveValue('443');
  await dst.locator('xpath=..').getByRole('button', { name: 'Decrease' }).click();
  await expect(dst).toHaveValue('442');
});

test('keep-closed limit and the only-transferring / only-new / only-flagged switches', async ({ page }) => {
  await moreFilters(page);
  const keepClosed = page.getByRole('combobox', { name: 'Keep closed' });
  for (const option of ['Hide', '15s', '1m', '5m', '30s']) {
    await keepClosed.selectOption({ label: option });
    await expect(keepClosed).toHaveValue(/\d+/);
  }
  // Only transferring is on by default; turning it off shows idle and closed flows too
  const transferring = page.getByRole('checkbox', { name: 'Only transferring' });
  await expect(transferring).toBeChecked();
  const transferringRows = await rowCount(page);
  await transferring.click();
  await expect(transferring).not.toBeChecked();
  await expect(page).toHaveURL(/hideIdle=0/);
  await expect.poll(() => rowCount(page)).toBeGreaterThanOrEqual(transferringRows);
  await transferring.click();
  await expect(transferring).toBeChecked();
  await expect(page).not.toHaveURL(/hideIdle=/);
  await transferring.click();
  await expect(transferring).not.toBeChecked();
  const total = await rowCount(page);
  const params: Record<string, RegExp> = { 'Only flagged': /flagged=1/, 'Only new': /new=1/ };
  for (const [name, param] of Object.entries(params)) {
    const box = page.getByRole('checkbox', { name });
    await box.click();
    await expect(box).toBeChecked();
    await expect(page).toHaveURL(param);
    await expect.poll(() => rowCount(page)).toBeLessThanOrEqual(total);
    await box.click();
    await expect(box).not.toBeChecked();
  }
  // The demo feed has flagged flows (DoH, DNS bypass): only-flagged keeps them
  await page.getByRole('checkbox', { name: 'Only flagged' }).click();
  // The active filter shows as a chip while the panel is closed
  await page.keyboard.press('Escape');
  await expect(page.getByRole('button', { name: 'Remove filter Only flagged' })).toBeVisible();
  await expect(tableRows(page).first()).toBeVisible();
  await expect(page.getByRole('button', { name: /^Why was this flagged\?/ }).first()).toBeVisible();
});

test('column picker hides and shows columns', async ({ page }) => {
  const table = page.locator('main table');
  const panel = await openDropdown(page, 'Columns');
  await panel.locator('label').filter({ hasText: /^ASN$/ }).click();
  await expect(table.getByRole('columnheader', { name: 'ASN', exact: true })).toHaveCount(0);
  await panel.getByRole('button', { name: 'Show all' }).click();
  await expect(table.getByRole('columnheader', { name: 'ASN', exact: true })).toBeVisible();
});

test('table sorts by every column', async ({ page }) => {
  await expectSortableColumns(page.locator('main table'), [
    'Client', 'Destination', 'Application', 'Proto', 'Src Port', 'Dst Port', 'ASN', 'Conns', 'Download', 'Upload', 'Total', 'Rate', 'Idle',
  ]);
});

test('clicking a client in a row filters to it and clicking again removes it', async ({ page }) => {
  const client = tableRows(page).first().getByRole('button').first();
  await client.click();
  await expect(page).toHaveURL(/client=/);
  await tableRows(page).first().getByRole('button').first().click();
  await expect(page).not.toHaveURL(/client=/);
});

test('hovering the classification and flag buttons explains them', async ({ page }) => {
  await page.getByRole('button', { name: /^Why was this classified as/ }).first().hover();
  await expect(page.locator('[class*="_classifyPopover_"]').last()).toBeVisible();
  await page.locator('main h1').hover();
  await page.getByRole('button', { name: /^Why was this flagged\?/ }).first().hover();
  // Every IDS rule that flagged the flow, with its id and a link to the incident
  await expect(page.locator('[class*="_classifyPopover_"]').last()).toContainText(/[a-z]+-[a-z]+.*Open incident/);
});

test('the classification popover names the CNAME target and which name decided', async ({ page }) => {
  const popover = page.locator('[class*="_classifyPopover_"]').last();
  const why = (domain: string) =>
    tableRows(page).filter({ hasText: domain }).first().getByRole('button', { name: /^Why was this classified as/ });
  // The queried name has its own signature: it decides
  await why('api.spotify.com').hover();
  await expect(popover).toContainText('api.spotify.com via edge-web.dual-gslb.spotify.com');
  await expect(popover).not.toContainText('Classified by');
  await page.locator('main h1').hover();
  // No signature for the queried name: the CNAME target decides
  await why('ntp.example.test').hover();
  await expect(popover).toContainText('ntp.example.test via time.cloudflare.com');
  await expect(popover).toContainText('Classified by time.cloudflare.com');
});

test('insights tab: ranking metric, breakdown filters and detections', async ({ page }) => {
  await page.getByRole('tab', { name: /^Insights/ }).click();
  await expect(page).toHaveURL(/view=insights/);
  await expect(page.locator('main table')).toHaveCount(0);
  const insights = page.getByRole('region', { name: 'Connection insights' });
  for (const metric of ['Volume', 'Conns', 'Rate']) {
    const radio = insights.getByRole('radio', { name: metric });
    await radio.click();
    await expect(radio).toBeChecked();
  }
  // A breakdown entry toggles the matching table filter
  await insights.getByRole('button', { name: /^Spotify / }).click();
  await expect(page).toHaveURL(/application=Spotify/);
  await insights.getByRole('button', { name: /^Spotify / }).click();
  await expect(page).not.toHaveURL(/application=/);
  await insights.getByRole('button', { name: /^United States / }).click();
  await expect(page).toHaveURL(/country=US/);
  await page.getByRole('button', { name: 'Clear filters' }).click();

  const showAll = insights.getByRole('button', { name: /^Show all \d+/ });
  await showAll.click();
  await expect(insights.getByRole('button', { name: 'Show fewer' })).toBeVisible();
  await insights.getByRole('button', { name: 'Show fewer' }).click();

  // A detection replaces the filters with its own situation and shows the matching flows
  await insights.getByRole('list').first().getByRole('button').first().click();
  await expect(page).toHaveURL(/client=/);
  await expect(page.getByRole('tab', { name: /^Flows/ })).toHaveAttribute('aria-selected', 'true');
  await expect(tableRows(page).first()).toBeVisible();
});

test('a detection links to its recorded incident', async ({ page }) => {
  await page.getByRole('tab', { name: /^Insights/ }).click();
  await page.getByRole('region', { name: 'Connection insights' }).getByRole('link', { name: 'Open the recorded incident' }).first().click();
  await expect(page).toHaveURL(/\/security\?incident=\d+/);
  await expect(page.getByRole('heading', { level: 1, name: 'Security' })).toBeVisible();
});

test('external-only and refresh', async ({ page }) => {
  const total = await rowCount(page);
  const external = page.getByRole('button', { name: 'External Only' });
  await external.click();
  await expect(external).toHaveClass(/active/);
  // LAN flows (SSH to the NAS) disappear
  await expect.poll(() => rowCount(page)).toBeLessThan(total);
  await external.click();
  const request = apiRequest(page, '/api/v1/connections/active');
  await page.getByRole('button', { name: 'Refresh data' }).click();
  await request;
});

test('live updates pause and resume', async ({ page }) => {
  let requests = 0;
  page.on('request', r => { if (r.url().includes('/api/v1/connections/active')) requests++; });
  await page.getByRole('button', { name: 'Pause', exact: true }).click();
  await expect(page.locator('main')).toContainText('Live updates paused');
  // A request already on its way may still count; after that, longer than one 5 s interval stays quiet
  await page.waitForTimeout(500);
  const before = requests;
  await page.waitForTimeout(6_500);
  expect(requests).toBe(before);

  const resumed = apiRequest(page, '/api/v1/connections/active');
  await page.getByRole('button', { name: 'Resume updates' }).click();
  await resumed;
  await expect(page.locator('main')).not.toContainText('Live updates paused');
});

test('an excluded value reads as "not" in its chip', async ({ page }) => {
  await navigateTo(page, '/connections?protocol=!UDP');
  await expect(page.getByRole('button', { name: 'Remove filter Protocol: not UDP' })).toBeVisible();
  // Several excluded values must not read like included ones
  await navigateTo(page, '/connections?application=!DNS,!Steam');
  await expect(page.getByRole('button', { name: 'Remove filter not 2 apps' })).toBeVisible();
});
