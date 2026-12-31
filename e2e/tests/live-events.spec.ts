import type { Page, Route } from '@playwright/test';
import { test, expect, navigateTo } from './fixtures';

/**
 * The browser side of the live-updates stream (/api/v1/events). The stream is replaced with scripted
 * responses: each is delivered once the test releases it, and later reconnects fail, so nothing but the
 * scripted events (no reconnect resync) refreshes the page.
 */
async function scriptStream(page: Page, body: string): Promise<() => void> {
  let release!: () => void;
  const released = new Promise<void>(resolve => { release = resolve; });
  let served = false;
  await page.route('**/api/v1/events', async (route: Route) => {
    if (served) return route.abort();
    // Every request waiting here is answered: one may come from the page before navigateTo, and only
    // the one from the current page gets through
    await released;
    await route.fulfill({ status: 200, headers: { 'content-type': 'text/event-stream' }, body }).catch(() => {});
    served = true;
  });
  return release;
}

test('events are read with CRLF line ends, comments and data split over lines', async ({ page }) => {
  const release = await scriptStream(page, [
    ': connected',
    '',
    'event: AlertTriggered',
    'data: {"eventType": "Test", "severity": "warning",',
    'data:  "message": "Scripted alert from the live stream"}',
    '',
    ': keep-alive',
    '',
    '',
  ].join('\r\n'));
  await navigateTo(page, '/');
  await expect(page.locator('main').getByText('ISP Information', { exact: true })).toBeVisible();
  release();
  await expect(page.getByText('Scripted alert from the live stream').first()).toBeVisible();
});

test('a live alert opens its details', async ({ page }) => {
  const release = await scriptStream(page, 'event: AlertTriggered\ndata: {"eventType":"IdsIncident","severity":"warning","message":"NAS holds 1,500 tracked connections across 80 peers","link":"/security?incident=7"}\n\n');
  await navigateTo(page, '/');
  await expect(page.locator('main').getByText('ISP Information', { exact: true })).toBeVisible();
  release();
  const toast = page.locator('[class*="_toast_"]').filter({ hasText: 'tracked connections' });
  await toast.getByRole('button', { name: 'Show details' }).click();
  await expect(page).toHaveURL(/\/security\?incident=7$/);
  await expect(toast).toHaveCount(0);
});

for (const [event, data, text, url] of [
  ['DeviceStatusChanged', { deviceId: '00000000-0000-0000-0000-000000000009', name: 'Attic Switch', status: 'Offline' }, 'Device Attic Switch is offline', /\/devices\/00000000-0000-0000-0000-000000000009$/],
  ['FirmwareAvailable', { version: '9.99', channel: 'stable' }, 'RouterOS 9.99 (stable) is available', /\/devices$/],
] as const) {
  test(`the ${event} notification opens its page`, async ({ page }) => {
    const release = await scriptStream(page, `event: ${event}\ndata: ${JSON.stringify(data)}\n\n`);
    await navigateTo(page, '/');
    await expect(page.locator('main').getByText('ISP Information', { exact: true })).toBeVisible();
    release();
    await page.locator('[class*="_toast_"]').filter({ hasText: text }).getByRole('button', { name: 'Show details' }).click();
    await expect(page).toHaveURL(url);
  });
}

test('a burst of device polls refreshes the dashboard once, not on the 30 s fallback', async ({ page }) => {
  const frame = (n: number) => `event: MetricsUpdated\ndata: {"deviceId":"00000000-0000-0000-0000-00000000000${n}"}\n\n`;
  const release = await scriptStream(page, [1, 2, 3, 4, 5].map(frame).join(''));
  await navigateTo(page, '/');
  await expect(page.locator('main').getByText('ISP Information', { exact: true })).toBeVisible();

  let refetches = 0;
  page.on('request', r => { if (new URL(r.url()).pathname === '/api/v1/dashboard') refetches++; });
  release();
  await expect.poll(() => refetches, { timeout: 5_000 }).toBe(1);
  // Coalesced: the four other events within the window caused no further request
  await page.waitForTimeout(2_000);
  expect(refetches).toBe(1);
});

test('the tabs of a browser share one stream, and another tab takes over when that one closes', async ({ page }) => {
  const context = page.context();
  const streamOpenedBy: Page[] = [];
  let release!: () => void;
  const released = new Promise<void>(resolve => { release = resolve; });
  await context.route('**/api/v1/events', async (route: Route) => {
    const from = route.request().frame().page();
    if (streamOpenedBy.includes(from)) return route.abort();
    streamOpenedBy.push(from);
    await released;
    await route.fulfill({
      status: 200,
      headers: { 'content-type': 'text/event-stream' },
      body: 'event: AlertTriggered\ndata: {"severity":"info","message":"Alert relayed between tabs"}\n\n',
    });
  });
  // Two fresh tabs; the fixture's tab opened its stream before the route existed
  await page.close();
  const first = await context.newPage();
  await navigateTo(first, '/');
  const second = await context.newPage();
  await navigateTo(second, '/');
  // Loaded data means signed in, and with that listening for live events
  await expect(second.locator('main').getByText('ISP Information', { exact: true })).toBeVisible();
  release();

  // The second tab gets the first tab's events without a connection of its own
  await expect(second.getByText('Alert relayed between tabs').first()).toBeVisible();
  await second.waitForTimeout(6_000); // longer than a tab's lease check
  expect(streamOpenedBy).toEqual([first]);

  await first.close();
  await expect.poll(() => streamOpenedBy.length, { timeout: 5_000 }).toBe(2);
  expect(streamOpenedBy[1]).toBe(second);
});

test('a stream the server ends at once is retried with a growing delay, not every second', async ({ page }) => {
  // What an expired-but-still-accepted token used to get: 200, the opening comment, and the end
  const opened: number[] = [];
  await page.route('**/api/v1/events', (route: Route) => {
    opened.push(Date.now());
    return route.fulfill({ status: 200, headers: { 'content-type': 'text/event-stream' }, body: ': connected\n\n' });
  });
  await navigateTo(page, '/');
  await expect.poll(() => opened.length).toBeGreaterThan(0);
  await page.waitForTimeout(9_000);
  // Backoff 1 s, 2 s, 5 s: four connections in these 9 s (a reset backoff would make about ten)
  expect(opened.length).toBeLessThanOrEqual(5);
  const gaps = opened.slice(1).map((t, i) => t - opened[i]);
  expect(gaps.length).toBeGreaterThanOrEqual(2);
  expect(gaps[gaps.length - 1]).toBeGreaterThan(gaps[0] + 500);
});

test('streams that are cut at once do not reload the page; the first one that lasts does', async ({ page }) => {
  // Every stream ends right after its opening comment until `lasting`; then the real one stays open
  let lasting = false;
  let lasts!: () => void;
  const opened = new Promise<void>(resolve => { lasts = resolve; });
  let cut = 0;
  await page.route('**/api/v1/events', (route: Route) => {
    if (lasting) { lasts(); return route.continue(); }
    cut++;
    return route.fulfill({ status: 200, headers: { 'content-type': 'text/event-stream' }, body: ': connected\n\n' });
  });
  await navigateTo(page, '/');
  await expect(page.locator('main').getByText('ISP Information', { exact: true })).toBeVisible();

  // No event and no polling refreshes the branding: only a resync loads it again
  let reloads = 0;
  page.on('request', r => { if (new URL(r.url()).pathname === '/api/v1/settings/branding') reloads++; });
  const before = cut;
  await expect.poll(() => cut, { timeout: 10_000 }).toBeGreaterThanOrEqual(before + 2);
  await page.waitForTimeout(500);
  expect(reloads).toBe(0);

  lasting = true;
  await opened;
  await expect.poll(() => reloads, { timeout: 15_000 }).toBe(1);
});

test('a resync does not start requests over that are still running', async ({ page }) => {
  // The second resync arrives while everything is being loaded again for the first
  const release = await scriptStream(page, 'event: Resync\ndata: {}\n\n'.repeat(2));
  await navigateTo(page, '/');
  await expect(page.locator('main').getByText('ISP Information', { exact: true })).toBeVisible();

  let answer!: () => void;
  const answered = new Promise<void>(resolve => { answer = resolve; });
  let asked = 0;
  await page.route('**/api/v1/settings/branding', async (route: Route) => {
    asked++;
    await answered;
    await route.fulfill({ json: { instanceName: 'Slowly loaded' } });
  });
  const reloaded = page.waitForResponse('**/api/v1/dashboard');
  release();
  await reloaded;
  expect(asked).toBe(1);
  answer();
  await expect(page.getByTitle('Slowly loaded')).toBeVisible();
  expect(asked).toBe(1);
});
