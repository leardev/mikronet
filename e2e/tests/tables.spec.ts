import type { Page } from '@playwright/test';
import { test, expect, navigateTo, openDevice } from './fixtures';

const NOW = '2026-01-10T12:00:00Z';
const BEFORE = '2026-01-09T12:00:00Z';

/** Rows for the tables the seeded database leaves empty, by API path (after /api/v1). */
const ROWS: Record<string, unknown> = {
  '/watchdog': {
    summary: { totalTargets: 1, enabledTargets: 1, failingTargets: 0, changesInRange: 0 },
    targets: [{
      id: 't1', label: 'Home page', hostname: 'home.example.test', checkType: 'Dns', dnsServer: '1.1.1.1', checkIntervalSeconds: 60,
      enabled: true, sortOrder: 0, latencyWindowMinutes: 5, latencyChangePercent: 50, lastValue: '192.0.2.10', lastLatencyMs: null,
      lastSuccess: true, lastError: null, lastCheckedAt: NOW, lastChangedAt: null,
    }],
    events: [],
  },
  '/ids/suppressions': [{
    id: 'm1', name: 'Backup server', enabled: true, ruleIds: [], clients: [], peer: '192.0.2.20', ports: '22', sourcePorts: null,
    protocol: 'TCP', direction: null, maxSeverity: null, reason: 'Nightly job', createdBy: 'admin', createdAt: BEFORE, expiresAt: null,
  }],
  '/audit': {
    items: [{ id: 1, username: 'admin', action: 'Update', entityType: 'Device', entityId: 'd1', details: null, ipAddress: '192.0.2.5', timestamp: NOW }],
    total: 1, page: 1, pageSize: 50,
  },
  '/users': [{ id: 'u1', username: 'admin', role: 'admin', enabled: true, createdAt: BEFORE, lastSignInAt: NOW, passkeyCount: 0 }],
  '/api-keys': [{ id: 'k1', name: 'Home Assistant', role: 'viewer', createdBy: 'admin', createdAt: BEFORE, expiresAt: null, lastUsedAt: null }],
  '/alerts/rules': [{ id: 'r1', name: 'Router offline', eventType: 'DeviceOffline', channel: 'Webhook', threshold: null, cooldownMinutes: 15, enabled: true, createdAt: BEFORE }],
  '/alerts/notifications': [{
    id: 1, eventType: 'DeviceOffline', channel: 'Webhook', message: 'Router is offline', delivered: true, error: null, createdAt: NOW,
    attempts: 1, nextAttemptAt: null, deliveredAt: NOW, link: '/problems',
  }],
  '/reports': [{
    id: 'p1', deviceId: null, deviceName: null, periodStart: BEFORE, periodEnd: NOW, generatedAt: NOW, emailed: false,
    totalTxBytes: 1e9, totalRxBytes: 5e9, uptimePercent: 99.9, isManual: true,
  }],
  '/reports/p1': {
    id: 'p1', deviceId: null, deviceName: null, periodStart: BEFORE, periodEnd: NOW, generatedAt: NOW, emailed: false,
    data: {
      dailyVolume: [{ date: BEFORE, txBytes: 1e9, rxBytes: 5e9 }], totalTxBytes: 1e9, totalRxBytes: 5e9, uptimePercent: 99.9,
      outageCount: 1, outageMinutesTotal: 5, outages: [{ startedAt: BEFORE, endedAt: NOW, durationMinutes: 5 }],
      topApplications: [{ application: 'HTTPS', txBytes: 1e9, rxBytes: 5e9 }],
      topClients: [{ macAddress: null, displayName: 'NAS', ipAddress: '192.0.2.7', txBytes: 1e9, rxBytes: 5e9 }],
      newDevices: [{ macAddress: '02:00:00:00:00:01', displayName: 'Tablet', ipAddress: '192.0.2.8', firstSeenAt: NOW }],
      avgCpuUsage: null, peakCpuUsage: null, avgMemoryUsedPercent: null,
    },
  },
  '/unifi/networks': [{ id: 'n1', name: 'IoT', management: 'Gateway', vlanId: 20, enabled: true, isDefault: false, lastUpdatedAt: NOW }],
  '/unifi/wifi/broadcasts': [{
    id: 'w1', name: 'Home', enabled: true, hideName: false, securityType: 'WPA3', wifiType: 'Standard', broadcastingFrequencies: '5',
    clientIsolationEnabled: false, broadcastingDeviceFilterType: null, lastUpdatedAt: NOW,
  }],
  '/auth/me/passkeys': [{ id: 'pk1', name: 'Laptop', host: 'mikronet.example.test', createdAt: BEFORE, lastUsedAt: null }],
};

async function fillEmptyTables(page: Page): Promise<void> {
  for (const [path, json] of Object.entries(ROWS)) {
    await page.route(url => url.pathname === `/api/v1${path}`, route =>
      route.request().method() === 'GET' ? route.fulfill({ json }) : route.fallback());
  }
}

/** Compares every visible table with an empty one that has only the shared style. Returns the differences. */
async function differences(page: Page): Promise<string[]> {
  return page.locator('main').evaluate(main => {
    const HEADER = ['height', 'padding', 'font-size', 'font-weight', 'letter-spacing', 'text-transform', 'color', 'box-shadow', 'border-bottom-width'];
    const CELL = ['padding-left', 'padding-right', 'font-size', 'vertical-align', 'font-variant-numeric'];
    const probe = document.createElement('table');
    probe.className = 'data-table';
    probe.innerHTML = '<thead><tr><th>x</th></tr></thead><tbody><tr><td>x</td></tr><tr><td>x</td></tr></tbody>';
    main.append(probe);
    const read = (el: Element, props: string[]) => props.map(p => `${p}: ${getComputedStyle(el).getPropertyValue(p)}`);
    const header = read(probe.querySelector('th')!, HEADER);
    const cell = read(probe.querySelector('td')!, CELL);
    const rowHeight = probe.querySelector('tbody tr')!.getBoundingClientRect().height;
    probe.remove();

    const visible = (el: Element) => el.getClientRects().length > 0;
    const found: string[] = [];
    for (const table of [...main.querySelectorAll('table')].filter(visible)) {
      const name = table.getAttribute('aria-label') ?? table.querySelector('thead')?.textContent ?? '';
      const compare = (what: string, el: Element, props: string[], want: string[]) =>
        read(el, props).forEach((have, i) => { if (have !== want[i]) found.push(`${name} ${what} ${have} (not ${want[i]})`); });
      for (const th of [...table.querySelectorAll('thead th')].filter(visible)) {
        compare('header', th, HEADER, header);
        if (!th.textContent?.trim() && !th.getAttribute('aria-label')) found.push(`${name}: a column header without a name`);
      }
      const row = table.querySelector('tbody tr')!;
      for (const td of [...row.querySelectorAll('td')].filter(visible)) compare('cell', td, CELL, cell);
      // Two-line rows may be higher
      if (row.getBoundingClientRect().height < rowHeight - 1) found.push(`${name}: rows lower than ${rowHeight}px`);
    }
    return found;
  });
}

/** Waits until all `count` tables have rows, then compares them. */
async function expectSharedLook(page: Page, count = 1): Promise<void> {
  await expect(page.locator('main table').filter({ has: page.locator('tbody tr') })).toHaveCount(count, { timeout: 10_000 });
  expect(await differences(page)).toEqual([]);
}

test.describe('every table has the same look', () => {
  for (const [path, tables] of Object.entries({
    '/clients': 1, '/connections': 1, '/traffic': 1, '/map': 1, '/dns': 1, '/watchdog': 1, '/presence?tab=history': 1,
    '/security': 1, '/security?tab=mutes': 1, '/security?tab=rules': 1, '/security?tab=feeds': 1,
    '/reports': 5, '/settings?tab=alerts': 3, '/settings?tab=audit': 1, '/settings?tab=auth': 2,
  })) {
    test(path, async ({ page }) => {
      await fillEmptyTables(page);
      await navigateTo(page, path);
      await expectSharedLook(page, tables);
    });
  }

  for (const [tab, tables] of Object.entries({ overview: 1, ports: 1, vpn: 3, routing: 2, queues: 1, firewall: 1 })) {
    test(`device ${tab}`, async ({ page }) => {
      await openDevice(page, 'Main Router', `tab=${tab}`);
      await expectSharedLook(page, tables);
    });
  }

  test('devices and the UniFi console', async ({ page }) => {
    await fillEmptyTables(page);
    await navigateTo(page, '/devices');
    for (const tab of ['Clients', 'Networks', 'WiFi']) {
      await page.getByRole('tab', { name: new RegExp(`^${tab}`) }).click();
      await expect(page.getByRole('table', { name: `UniFi ${tab === 'WiFi' ? tab : tab.toLowerCase()}` })).toBeVisible();
      await expectSharedLook(page, 2);
    }
  });

  test('passkeys of a local account', async ({ page }) => {
    await fillEmptyTables(page);
    await page.route('**/api/v1/auth/status', async route => {
      const response = await route.fetch();
      await route.fulfill({ response, json: { ...await response.json(), account: 'local' } });
    });
    await navigateTo(page, '/account');
    await expectSharedLook(page);
  });

  test('tables in detail panels', async ({ page }) => {
    await openDevice(page, 'Main Router', 'tab=ports&port=ether1');
    await expect(page.getByRole('table', { name: 'Error counters of ether1' })).toBeVisible();
    await expectSharedLook(page, 2);

    await navigateTo(page, '/security');
    await page.locator('main table tbody tr').first().getByRole('button').first().click();
    await expectSharedLook(page, 2);
  });
});
