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

test('the line between checked and unchecked filter options is a thin rule without a list bullet', async ({ page }) => {
  const panel = await openDropdown(page, 'Clients');
  await panel.locator('label').filter({ hasText: /Gaming PC/ }).first().click();
  const divider = panel.locator('[class*="_divider_"]');
  await expect(divider).toHaveCSS('list-style-type', 'none');
  // A bullet would give the empty item the height of a text line
  expect(await divider.evaluate(el => el.getBoundingClientRect().height)).toBeLessThanOrEqual(2);
});

test('destination and port filters, then Clear filters', async ({ page }) => {
  const total = await rowCount(page);
  await page.getByRole('searchbox', { name: 'Remote IP or host' }).fill('1.1.1.1');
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
  // The closed panel's button counts the active filter; there are no extra chips for it
  await page.keyboard.press('Escape');
  await expect(page.getByRole('button', { name: 'More filters 1' })).toBeVisible();
  await expect(page.getByRole('button', { name: /^Remove filter/ })).toHaveCount(0);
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

test('the status dot leads the client cell and moves to the destination when clients are hidden', async ({ page }) => {
  const table = page.locator('main table');
  const dot = /^(Transferring|Open|Closed)/;
  const firstCell = tableRows(page).first().locator('td').first();
  await expect(table.getByRole('columnheader').first()).toHaveText('Client');
  await expect(firstCell.getByRole('img', { name: dot })).toBeVisible();
  // The tooltip also shows beside the small dot, at the cell's edge
  const title = await firstCell.evaluate(td => {
    const box = td.getBoundingClientRect();
    return document.elementFromPoint(box.left + 3, box.top + 5)?.getAttribute('title');
  });
  expect(title).toMatch(dot);

  const panel = await openDropdown(page, 'Columns');
  await panel.locator('label').filter({ hasText: /^Client$/ }).click();
  await expect(table.getByRole('columnheader').first()).toHaveText('Remote host');
  await expect(firstCell.getByRole('img', { name: dot })).toBeVisible();
});

test('dragging a header edge resizes that column only', async ({ page }) => {
  const width = (name: string) => page.locator('main table').getByRole('columnheader', { name, exact: true })
    .evaluate(th => Math.round(th.getBoundingClientRect().width));
  const [application, proto] = [await width('Application'), await width('Proto')];
  const sorted = page.locator('main table th[aria-sort]');
  const before = await sorted.textContent();
  const handle = (await page.locator('main table').getByRole('columnheader', { name: 'Application', exact: true })
    .locator('.col-resizer').boundingBox())!;
  const x = handle.x + handle.width / 2;
  const y = handle.y + handle.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x + 60, y, { steps: 4 });
  await page.mouse.up();
  await expect.poll(() => width('Application')).toBe(application + 60);
  expect(await width('Proto')).toBe(proto);
  // Released on the handle itself: not a click on the header
  await expect(sorted).toHaveText(before!);
});

test('ending a resize on the header does not sort the table', async ({ page }) => {
  // Wide enough that columns share spare width: a column's edge then moves less than the pointer
  await page.setViewportSize({ width: 2400, height: 900 });
  const header = (name: string) => page.locator('main table').getByRole('columnheader', { name, exact: true });
  const sorted = page.locator('main table th[aria-sort]');
  const before = await sorted.textContent();
  const width = (await header('Client').boundingBox())!.width;
  const handle = (await header('Client').locator('.col-resizer').boundingBox())!;
  const x = handle.x + handle.width / 2;
  const y = handle.y + handle.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x - 60, y, { steps: 4 });
  await page.mouse.up();
  await expect.poll(async () => (await header('Client').boundingBox())!.width).toBeLessThan(width);
  await expect(sorted).toHaveText(before!);
  // The next click on a header still sorts
  await header('Client').click();
  await expect(sorted).toHaveText('Client');
});

test('the sticky table header blends into the card', async ({ page }) => {
  // Its opaque background repeats the card's gradient, so both have to start at the card's top edge
  const offsets = () => page.locator('main table th').first().evaluate(th => {
    const card = th.closest('[class*="_card_"]')!;
    const own = getComputedStyle(th);
    const behind = getComputedStyle(card);
    return {
      sameFill: own.backgroundImage === behind.backgroundImage && own.backgroundColor === behind.backgroundColor,
      misalignment: Math.round(th.getBoundingClientRect().top - card.getBoundingClientRect().top - card.clientTop
        + parseFloat(own.backgroundPositionY)),
    };
  });
  await expect.poll(offsets).toEqual({ sameFill: true, misalignment: 0 });
  await page.getByRole('button', { name: 'Focus list' }).click();
  await expect(page).toHaveURL(/[?&]focus=1/);
  await expect.poll(offsets).toEqual({ sameFill: true, misalignment: 0 });
});

test('the table header stays in place while the rows scroll', async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 500 });
  const header = page.locator('main table th').first();
  const list = page.locator('main table').locator('..');
  const offset = () => list.evaluate(l => Math.round(l.querySelector('th')!.getBoundingClientRect().top - l.getBoundingClientRect().top));
  await list.evaluate(l => l.scrollTo(0, 200));
  await expect.poll(() => list.evaluate(l => l.scrollTop)).toBeGreaterThan(100);
  await expect(header).toHaveCSS('position', 'sticky');
  expect(await offset()).toBe(0);
});

test('table sorts by every column', async ({ page }) => {
  await expectSortableColumns(page.locator('main table'), [
    'Client', 'Remote host', 'Application', 'Proto', 'Src Port', 'Dst Port', 'ASN', 'Conns', 'Download', 'Upload', 'Total', 'Rate', 'Idle',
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

test('incoming connections are marked and can be filtered', async ({ page }) => {
  const visitor = tableRows(page).filter({ hasText: 'dsl-24.example.net' });
  await expect(visitor.getByText('Incoming', { exact: true })).toBeVisible();
  await moreFilters(page);
  const direction = page.getByRole('combobox', { name: 'Direction' });
  await direction.selectOption('Incoming');
  await expect(page).toHaveURL(/[?&]direction=in/);
  await expect(tableRows(page)).toHaveCount(1);
  await expect(visitor).toHaveCount(1);
  await direction.selectOption('Outgoing');
  await expect(visitor).toHaveCount(0);
  await expect.poll(() => rowCount(page)).toBeGreaterThan(1);
  await direction.selectOption('All');
  await expect(page).not.toHaveURL(/direction=/);
  await expect(visitor).toHaveCount(1);
  // A broken link shows both directions
  await navigateTo(page, '/connections?direction=__proto__');
  await expect(visitor).toHaveCount(1);
  await expect.poll(() => rowCount(page)).toBeGreaterThan(1);
});

test('an inbound connection is explained without the visitor\'s provider', async ({ page }) => {
  await page.route('**/api/v1/connections/active*', async route => {
    const response = await route.fetch();
    const [row] = await response.json();
    const visitor = {
      ...row, isInbound: true, isOpen: true, peerIp: '203.0.113.7', protocol: 'TCP', port: 443, application: 'HTTPS',
      domain: 'visitor.dip0.t-ipconnect.de', cnameTarget: null, asName: 'Deutsche Telekom AG', asDomain: 'telekom.de',
    };
    await route.fulfill({ response, json: [visitor] });
  });
  await page.reload();
  const row = tableRows(page).filter({ hasText: 'visitor.dip0.t-ipconnect.de' });
  await row.getByRole('button', { name: 'Why was this classified as HTTPS?' }).hover();
  const popover = page.locator('[class*="_classifyPopover_"]').last();
  await expect(popover).toContainText('Incoming connection: labelled by port and protocol only');
  await expect(popover).toContainText('HTTPS');
  await expect(popover).not.toContainText('Telekom');
});

test('says how many flows are missing when there are too many', async ({ page }) => {
  const note = page.getByText(/more open flows? (isn|aren)'t listed/);
  await expect(tableRows(page).first()).toBeVisible();
  await expect(note).toHaveCount(0);
  await page.route('**/api/v1/connections/active*', async route => {
    const response = await route.fetch();
    await route.fulfill({ response, headers: { ...response.headers(), 'x-unlisted-connections': '1234' } });
  });
  await page.reload();
  await expect(note).toContainText("1,234 more open flows aren't listed");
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

test('focus mode fills the window with the list and stays put when the list gets shorter', async ({ page }) => {
  const main = page.locator('main');
  const table = main.locator('table');
  const card = main.locator('[class*="_focusedCard_"]');
  // Short enough that the demo feed's rows overflow the list
  await page.setViewportSize({ width: 1440, height: 500 });
  await page.getByRole('button', { name: 'Focus list' }).click();
  await expect(page).toHaveURL(/[?&]focus=1/);
  await expect(page.getByRole('navigation', { name: 'Traffic views' })).toBeHidden();
  await expect(main.getByRole('tab', { name: /^Flows/ })).toHaveCount(0);

  const layout = () => main.evaluate(m => {
    const c = m.querySelector('[class*="_focusedCard_"]')!.getBoundingClientRect();
    const wrap = m.querySelector('table')?.parentElement;
    const controls = m.querySelector('[data-list-focus] > div')!.getBoundingClientRect();
    return {
      gapAbove: Math.round(controls.top - m.getBoundingClientRect().top),
      gapBelow: Math.round(m.getBoundingClientRect().bottom - c.bottom),
      pageScrolls: m.scrollHeight > m.clientHeight,
      listScrolls: !!wrap && wrap.scrollHeight > wrap.clientHeight,
    };
  });
  await expect.poll(layout).toEqual({ gapAbove: 12, gapBelow: 12, pageScrolls: false, listScrolls: true });

  // The header row stays in view while the rows scroll
  const before = (await card.boundingBox())!;
  await table.locator('..').evaluate(w => w.scrollTo(0, w.scrollHeight));
  await expect(table.getByRole('columnheader', { name: 'Client', exact: true })).toBeInViewport();

  // Fewer rows, then none: the list keeps its place and size
  const search = page.getByRole('searchbox', { name: 'Remote IP or host' });
  await search.fill('1.1.1.1');
  await expect.poll(async () => (await layout()).listScrolls).toBe(false);
  expect(await card.boundingBox()).toEqual(before);
  await search.fill('no-such-host');
  await expect(main).toContainText('No matching connections');
  expect(await card.boundingBox()).toEqual(before);
  await search.fill('');

  // Survives a reload; leaving brings the page back
  await page.reload();
  await page.getByRole('button', { name: 'Exit focus' }).click();
  await expect(page).not.toHaveURL(/focus=/);
  await expect(page.getByRole('navigation', { name: 'Traffic views' })).toBeVisible();
  await expect(main.getByRole('tab', { name: /^Flows/ })).toBeVisible();
});
