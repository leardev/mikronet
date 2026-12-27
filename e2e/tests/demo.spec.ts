import { test, expect, type Page } from '@playwright/test';
import { expectDownload, PAGES, selectTab, tableRows, waitForLoading } from './fixtures';

// The demo build (DEMO=1) answers the API in the browser from a recording, so these tests run against
// its own container, which has no backend.
test.use({ baseURL: process.env.DEMO_URL });

/** API requests that left the page instead of being answered by the demo */
let escaped: string[];

test.beforeEach(({ page }) => {
  escaped = [];
  page.on('request', r => { if (new URL(r.url()).pathname.startsWith('/api/')) escaped.push(r.url()); });
});
test.afterEach(() => expect(escaped, 'requests sent to a backend').toEqual([]));

async function open(page: Page, path: string) {
  await page.goto(path);
  // An empty page counts as loaded, but only the running demo answers requests
  await expect(page.getByText("Demo · sample data, changes aren't saved")).toBeVisible();
  await waitForLoading(page);
}

const loadErrors = (page: Page) => page.getByText(/Couldn't load|doesn't include this/);

for (const [name, path] of PAGES) {
  test(`${name} shows recorded data`, async ({ page }) => {
    const crashes: string[] = [];
    page.on('pageerror', e => crashes.push(e.message));
    await open(page, path);
    await expect(page.locator('main')).not.toBeEmpty();
    await expect(loadErrors(page)).toHaveCount(0);
    expect(crashes).toEqual([]);
  });
}

test('every tab of a device loads', async ({ page }) => {
  await open(page, '/devices');
  await tableRows(page).filter({ hasText: 'Main Router' }).first().click();
  await expect(page).toHaveURL(/\/devices\/.+/);
  for (const tab of await page.getByRole('tab').all()) {
    await tab.click();
    await waitForLoading(page);
    await expect(loadErrors(page)).toHaveCount(0);
  }
});

test('every settings tab loads', async ({ page }) => {
  await open(page, '/settings');
  for (const tab of await page.getByRole('tab').all()) {
    await tab.click();
    await expect(tab).toHaveAttribute('aria-selected', 'true');
    await waitForLoading(page);
    await expect(loadErrors(page)).toHaveCount(0);
  }
});

test('timestamps are moved to the present', async ({ page }) => {
  await open(page, '/');
  const ages = await page.evaluate(async () => {
    const devices = await (await fetch('/api/v1/devices')).json() as { status: string; lastSeenAt: string }[];
    return devices.filter(d => d.status === 'Online').map(d => Date.now() - Date.parse(d.lastSeenAt));
  });
  expect(ages.length).toBeGreaterThan(0);
  for (const age of ages) expect(Math.abs(age)).toBeLessThan(5 * 60_000);
});

test('history charts end at the present', async ({ page }) => {
  await open(page, '/');
  const newest = await page.evaluate(async () => {
    const get = async (path: string) => (await fetch(`/api/v1${path}`)).json();
    const router = (await get('/devices')).find((d: { name: string }) => d.name === 'Main Router');
    const health = await get(`/devices/${router.id}/health/history?hours=24`);
    const { ports } = await get(`/devices/${router.id}/ports`);
    const port = await get(`/devices/${router.id}/ports/${encodeURIComponent(ports[0].name)}/history?hours=24`);
    const times = (points: number[][]) => Math.max(...points.map(p => p[0]));
    return { now: Date.now(), health: times(health.series[0].points), port: times(port.errors) };
  });
  for (const time of [newest.health, newest.port]) expect(Math.abs(newest.now - time)).toBeLessThan(30 * 60_000);
});

test('filters work on the recording', async ({ page }) => {
  await open(page, '/');
  const result = await page.evaluate(async () => {
    const get = async (path: string) => (await fetch(`/api/v1${path}`)).json();
    return {
      stats: await get('/dns/stats?hours=24&scope=internet'),
      queries: await get('/dns/queries?hours=24&scope=internet'),
      domains: await get('/dns/top-domains?hours=24&scope=internet&search=spotify'),
      critical: await get('/ids/incidents?hours=720&severity=critical'),
      connections: await get('/connections/active?client=192.168.1.111&activeOnly=true'),
      audit: await get('/audit?page=2&pageSize=3'),
    };
  });
  expect(result.queries.total).toBe(result.stats.totalQueries);
  expect(result.domains.items.map((d: { domain: string }) => d.domain)).toEqual(['api.spotify.com']);
  expect(result.critical.total).toBeGreaterThan(0);
  expect(result.critical.items.every((i: { severity: string }) => i.severity === 'critical')).toBe(true);
  expect(result.connections.every((c: { clientIp: string; isActive: boolean }) => c.clientIp === '192.168.1.111' && c.isActive)).toBe(true);
  expect(result.audit.items).toHaveLength(3);
});

test('search and paging work on the recording', async ({ page }) => {
  await open(page, '/');
  const result = await page.evaluate(async () => {
    const get = async (path: string) => (await fetch(`/api/v1${path}`)).json();
    const first = await get('/dns/queries?hours=24&page=1&pageSize=50&scope=internet');
    const second = await get('/dns/queries?hours=24&page=2&pageSize=50&scope=internet');
    const github = await get('/dns/queries?hours=24&domain=github&scope=internet');
    const clients = await get('/clients?search=nas');
    const traffic = await get('/traffic/search?q=netflix&hours=24');
    const byClient = await get('/traffic/search?q=sonos&hours=24');
    return { first, second, github, clients, traffic, byClient };
  });
  expect(result.first.items).toHaveLength(50);
  expect(result.second.items[0].id).not.toBe(result.first.items[0].id);
  expect(result.github.total).toBeGreaterThan(0);
  expect(result.github.items.every((q: { domain: string }) => q.domain.includes('github'))).toBe(true);
  expect(result.clients.map((c: { displayName: string }) => c.displayName)).toEqual(['NAS Server']);
  expect(result.traffic.applications[0].destinations[0].domain).toContain('netflix');
  expect(result.byClient.applications[0].clients.map((c: { hostname: string }) => c.hostname)).toEqual(['Sonos Speaker']);
});

test('the presence history is searched and filtered in the recording', async ({ page }) => {
  await open(page, '/presence?tab=history');
  await expect(tableRows(page).filter({ hasText: 'Alex' }).first()).toBeVisible();
  await page.getByRole('radio', { name: 'All devices' }).click();
  await page.getByRole('searchbox', { name: 'Search the history' }).fill('sam');
  await expect(tableRows(page).filter({ hasNotText: 'Sam' })).toHaveCount(0);
  await expect(tableRows(page).first()).toBeVisible();
});

test('the log receives live lines', async ({ page }) => {
  await open(page, '/logs');
  const newest = page.locator('[class*="logRow"]').last();
  const before = await newest.textContent();
  await expect(newest).not.toHaveText(before!, { timeout: 15_000 });
});

test('changes are refused with an explanation', async ({ page }) => {
  await open(page, '/settings?tab=alerts');
  await selectTab(page, 'Alerts');
  await page.getByRole('button', { name: /^Delete/ }).first().click();
  await page.getByRole('dialog').getByRole('button', { name: /^Delete/ }).click();
  await expect(page.getByText("This is a demo, so changes aren't saved.")).toBeVisible();
});

test('exports download', async ({ page }) => {
  await open(page, '/clients');
  await page.getByRole('button', { name: /export/i }).first().click();
  await expectDownload(page, page.getByText(/csv/i).first(), /\.csv$/);
});

test('apps and sites have their icons', async ({ page }) => {
  await open(page, '/traffic');
  // Icons are loaded as blobs, here from the recording
  const icons = page.locator('main img[src^="blob:"]');
  await expect(icons.first()).toBeVisible();
  await expect.poll(() => icons.evaluateAll(imgs => imgs.filter(i => (i as HTMLImageElement).naturalWidth > 0).length)).toBeGreaterThan(3);
});

test('the UniFi console lists its devices, clients, networks and Wi-Fi', async ({ page }) => {
  await open(page, '/devices');
  await expect(page.getByText('https://unifi.home.arpa')).toBeVisible();
  await expect(tableRows(page).filter({ hasText: 'Hallway AP' })).toHaveCount(1);
  for (const [tab, row] of [['Clients', 'iphone-15-pro'], ['Networks', 'IoT'], ['WiFi', 'Home-IoT']]) {
    await page.getByRole('tab', { name: new RegExp(`^${tab}`) }).click();
    await expect(page.getByRole('cell', { name: row, exact: true })).toBeVisible();
  }
});

test('the guided setup never shows in the demo', async ({ page }) => {
  await open(page, '/setup');
  await expect(page).not.toHaveURL(/\/setup/);
  await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible();
});
