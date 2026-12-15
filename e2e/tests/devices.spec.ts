import type { Page } from '@playwright/test';
import { test, expect, deviceId, navigateTo, openDevice, tableRows, expectSortableColumns, expectStickyDetailPanel, exerciseTimeRange } from './fixtures';

// Device list and device pages, against the seeded demo devices (see backend demo_insights.rs):
// Main Router (7 issues, TLS pinned), Core Switch (2 issues, unencrypted), Office Switch (certificate
// changed, last data 2 h old), Lab CHR (CA mode, no sensors) and Desk SwOS (SwitchOS), and the
// access points and switch of the seeded UniFi console.

/** The device list, not the tables of the UniFi console below it */
const deviceRows = (page: Page) => page.getByRole('table', { name: 'Devices', exact: true }).locator('tbody tr');

test.describe('devices list', () => {
  test('nav and page title', async ({ page }) => {
    await navigateTo(page, '/');
    await page.getByRole('navigation').getByRole('link', { name: 'Devices', exact: true }).click();
    await expect(page).toHaveURL(/\/devices$/);
    await expect(page.locator('main h1')).toHaveText('Devices');
  });

  test('issues and connection per device', async ({ page }) => {
    await navigateTo(page, '/devices');
    const row = (name: string) => deviceRows(page).filter({ hasText: name });
    await expect(row('Core Switch')).toContainText('Critical');
    await expect(row('Core Switch')).toContainText('Unencrypted');
    await expect(row('Main Router')).toContainText('Critical');
    await expect(row('Main Router')).toContainText('TLS · pinned');
    await expect(row('Office Switch')).toContainText('Unknown');
    await expect(row('Office Switch')).toContainText('Cert changed');
    await expect(row('Lab CHR')).toContainText('OK');
    await expect(row('Lab CHR')).toContainText('TLS · CA');
    await expect(row('Desk SwOS')).toContainText('N/A');
    await expect(row('Desk SwOS')).toContainText('HTTP only');
    // Default sort: critical first
    await expect(deviceRows(page).first()).toContainText('Critical');
    await expectSortableColumns(page.getByRole('table', { name: 'Devices', exact: true }), ['Status', 'Name', 'Issues', 'Connection', 'IP', 'Model', 'Firmware', 'CPU', 'Uptime']);
  });

  test('chips and search filter, the filter is kept in the URL', async ({ page }) => {
    await navigateTo(page, '/devices');
    await page.getByRole('button', { name: /^Has issues/ }).click();
    await expect(page).toHaveURL(/filter=issues/);
    await expect(deviceRows(page)).toHaveCount(2);
    await page.reload();
    await expect(deviceRows(page)).toHaveCount(2);
    await page.getByRole('button', { name: /^Unencrypted/ }).click();
    await expect(deviceRows(page)).toHaveCount(2);
    await expect(deviceRows(page).filter({ hasText: 'Office Switch' })).toHaveCount(1);
    await page.getByRole('button', { name: /^All/ }).click();
    await page.getByRole('searchbox', { name: 'Search devices' }).fill('CHR');
    await expect(deviceRows(page)).toHaveCount(1);
    await page.getByRole('searchbox', { name: 'Search devices' }).fill('nothing-like-this');
    await expect(page.locator('main')).toContainText('No devices match');
    await page.getByRole('button', { name: 'Show all' }).click();
    // With the four of the UniFi console
    await expect(deviceRows(page)).toHaveCount(9);
  });

  test('the name opens the device page', async ({ page }) => {
    await navigateTo(page, '/devices');
    await deviceRows(page).filter({ hasText: 'Lab CHR' }).getByRole('link', { name: 'Lab CHR' }).click();
    await expect(page.locator('main h1')).toHaveText('Lab CHR');
    // Top bar keeps the section; the browser tab starts with the device
    await expect(page.locator('header')).toContainText('Devices');
    await expect.poll(() => page.title()).toMatch(/^Lab CHR · Devices/);
    await page.getByRole('link', { name: 'Devices' }).first().click();
    await expect(page).toHaveURL(/\/devices$/);
  });
});

test.describe('device page', () => {
  test('tabs only where they apply', async ({ page }) => {
    const tabs = async () => page.getByRole('tab').allInnerTexts();
    await openDevice(page, 'Main Router');
    expect((await tabs()).map(t => t.split(/\s|\n/)[0])).toEqual(['Overview', 'Health', 'Ports', 'VPN', 'Routing', 'Queues', 'Firewall', 'Changes']);
    // Issue icons: VPN and Routing are critical
    await expect(page.getByRole('tab', { name: /^VPN/ })).toContainText('issue');

    await openDevice(page, 'Core Switch');
    expect((await tabs()).map(t => t.split(/\s|\n/)[0])).toEqual(['Overview', 'Health', 'Ports', 'Changes']);
    await expect(page.locator('main')).toContainText('aren\'t collected for devices added as Switch');

    await openDevice(page, 'Lab CHR');
    expect((await tabs()).map(t => t.split(/\s|\n/)[0])).toEqual(['Overview', 'Health', 'Ports', 'Firewall', 'Changes']);

    await openDevice(page, 'Desk SwOS');
    expect((await tabs()).map(t => t.split(/\s|\n/)[0])).toEqual(['Overview']);
    await expect(page.locator('main')).toContainText('from RouterOS devices only');

    // A hidden tab by URL shows its state instead of a dead end
    await openDevice(page, 'Core Switch', 'tab=vpn');
    await expect(page.locator('main')).toContainText('VPN status isn\'t collected for devices added as Switch.');
  });

  test('overview lists the issues and links to them', async ({ page }) => {
    const id = await openDevice(page, 'Main Router');
    const issues = page.locator('main').getByText(/^Issues \(\d+\)$/);
    await expect(issues).toHaveText('Issues (7)');
    for (const t of ['WireGuard "Branch Berlin" down', 'IPsec "dc-backup" not connected', 'BGP "upstream-b" not established', 'sfp-sfpplus1 RX -21.4 dBm', 'ether7 312 errors in the last hour', 'ether7 link went down 4× in the last hour', 'CPU temperature 74 °C']) {
      await expect(page.locator('main')).toContainText(t);
    }
    await expect(page.getByRole('table', { name: 'Collected data' })).toContainText('Firewall');
    await page.getByRole('link', { name: /sfp-sfpplus1 RX/ }).click();
    await expect(page).toHaveURL(new RegExp(`/devices/${id}\\?tab=ports&port=sfp-sfpplus1`));
    await expect(page.locator('main')).toContainText('FS · SFP-10GLR-31');
  });

  test('viewers see no edit actions', async ({ page, loginAsViewer }) => {
    await openDevice(page, 'Main Router');
    await expect(page.getByRole('button', { name: 'Edit device' })).toBeVisible();
    await loginAsViewer();
    await expect(page.locator('main h1')).toHaveText('Main Router');
    await expect(page.getByRole('button', { name: 'Edit device' })).toHaveCount(0);
  });

  test('unknown device', async ({ page }) => {
    await navigateTo(page, '/devices/00000000-0000-0000-0000-000000000001');
    await expect(page.locator('main')).toContainText('Device not found');
    await page.getByRole('button', { name: 'Back to devices' }).click();
    await expect(page).toHaveURL(/\/devices$/);
  });

  test('offline device with a changed certificate', async ({ page }) => {
    await openDevice(page, 'Office Switch');
    await expect(page.locator('main')).toContainText('Certificate changed: polling stopped');
    await openDevice(page, 'Office Switch', 'tab=health');
    await expect(page.getByTestId('freshness')).toContainText('Device offline · last data');
  });
});

test.describe('health', () => {
  test('tiles, thresholds, history and events', async ({ page }) => {
    await openDevice(page, 'Main Router', 'tab=health');
    const cpu = page.getByTestId('sensor-cpu-temperature');
    await expect(cpu).toContainText('74 °C');
    await expect(cpu).toContainText('Warning');
    await expect(page.getByTestId('sensor-psu1-state')).toContainText('OK');
    await expect(page.getByTestId('freshness')).toContainText('Updated');
    await expect(page.locator('main')).toContainText('Temperature (°C)');
    await expect(page.locator('main')).toContainText('warning 70 (CPU)');
    await exerciseTimeRange(page, page.locator('main'));
    await expect(page.locator('main')).toContainText('Recent health events');
    await expect(page.locator('main')).toContainText('CPU temperature 74 °C');
  });

  test('a device without sensors', async ({ page }) => {
    await openDevice(page, 'Lab CHR', 'tab=health');
    await expect(page.locator('main')).toContainText('No hardware sensors on this device');
  });
});

test.describe('ports', () => {
  test('the port panel stays beside the table on wide windows and shows in full above it on narrow ones', async ({ page }) => {
    await page.setViewportSize({ width: 1280, height: 560 });
    await openDevice(page, 'Main Router', 'tab=ports');
    await tableRows(page).filter({ hasText: 'ether7' }).first().click();
    await expectStickyDetailPanel(page);
    await page.setViewportSize({ width: 900, height: 560 });
    const panel = page.locator('main [class*="_stickyPanel_"]');
    await expect(panel).toHaveCSS('position', 'static');
    await expect(panel).toHaveCSS('max-height', 'none');
  });

  test('stats, filters and columns', async ({ page }) => {
    await openDevice(page, 'Main Router', 'tab=ports');
    await expect(page.locator('main')).toContainText('12.3 W drawn');
    await expect(page.locator('main')).toContainText('Budget unknown');
    await expect(tableRows(page)).toHaveCount(11);
    await page.getByRole('button', { name: /^Issues \d/ }).click();
    await expect(tableRows(page)).toHaveCount(2);
    await page.getByRole('button', { name: /^PoE \d/ }).click();
    await expect(tableRows(page)).toHaveCount(3);
    await page.getByRole('button', { name: /^SFP \d/ }).click();
    await expect(tableRows(page)).toHaveCount(1);
    await page.getByRole('button', { name: /^All interfaces/ }).click();
    await expect(tableRows(page).filter({ hasText: 'vlan10' })).toHaveCount(1);
    await expect(page).toHaveURL(/filter=all/);

    // CHR: no PoE or optics columns
    await openDevice(page, 'Lab CHR', 'tab=ports');
    await expect(page.getByRole('columnheader', { name: 'PoE' })).toHaveCount(0);
    await expect(page.getByRole('columnheader', { name: 'Optics (RX)' })).toHaveCount(0);
  });

  test('the port panel shows optics, errors and PoE', async ({ page }) => {
    await openDevice(page, 'Main Router', 'tab=ports');
    await tableRows(page).filter({ hasText: 'sfp-sfpplus1' }).click();
    await expect(page).toHaveURL(/port=sfp-sfpplus1/);
    const main = page.locator('main');
    await expect(main).toContainText('Thresholds: RX warn < -20, crit < -25 dBm (default)');
    await expect(main).toContainText('Low');

    await tableRows(page).filter({ hasText: 'ether7' }).click();
    const errors = page.getByRole('table', { name: 'Error counters of ether7' });
    await expect(errors.getByRole('row', { name: /RX errors/ })).toContainText('300');
    await expect(main).toContainText('rising');

    await page.getByRole('button', { name: 'Close' }).click();
    await expect(page).not.toHaveURL(/port=/);

    const id = await deviceId(page, 'Main Router');
    await navigateTo(page, `/devices/${id}?tab=ports&port=nope9`);
    await expect(main).toContainText('Port nope9 isn\'t on this device anymore.');
  });

  test('PoE faults on the switch', async ({ page }) => {
    await openDevice(page, 'Core Switch', 'tab=ports');
    await expect(tableRows(page).filter({ hasText: 'ether5' })).toContainText('Short circuit');
    await expect(page.locator('main')).toContainText('42.1 W drawn');
  });
});

test.describe('vpn, routing, queues, firewall', () => {
  test('vpn peers and sessions', async ({ page }) => {
    await openDevice(page, 'Main Router', 'tab=vpn');
    const main = page.locator('main');
    await expect(main).toContainText('WireGuard 1 of 4 up · IPsec 1 of 2 established · 33 PPP sessions');
    const wg = page.getByRole('table', { name: 'WireGuard peers' });
    await expect(wg.getByRole('row', { name: /Branch Berlin/ })).toContainText('Down');
    await expect(wg.getByRole('row', { name: /Branch Munich/ })).toContainText('Up');
    await expect(wg.getByRole('row', { name: /Laptop Anna/ })).toContainText('Idle');
    await expect(wg.getByRole('row', { name: /Phone Ben/ })).toContainText('Never');
    await page.getByRole('button', { name: 'Down only' }).click();
    await expect(wg.locator('tbody tr')).toHaveCount(1);
    const ipsec = page.getByRole('table', { name: 'IPsec peers' });
    await expect(ipsec).toContainText('Established');
    await expect(ipsec).toContainText('Not connected');
    await expect(main).toContainText('Page 1 of 2');
    await page.getByRole('button', { name: 'Next page' }).click();
    await expect(main).toContainText('Page 2 of 2');
    await page.getByRole('searchbox', { name: 'Search PPP sessions' }).fill('anna');
    await expect(page.getByRole('table', { name: 'PPP sessions' }).locator('tbody tr')).toHaveCount(1);
  });

  test('routing', async ({ page }) => {
    await openDevice(page, 'Main Router', 'tab=routing');
    const bgp = page.getByRole('table', { name: 'BGP sessions' });
    await expect(bgp.getByRole('row', { name: /upstream-a/ })).toContainText('Established');
    await expect(bgp.getByRole('row', { name: /upstream-b/ })).toContainText('Down (Active)');
    const ospf = page.getByRole('table', { name: 'OSPF neighbors' });
    await expect(ospf).toContainText('Full');
    await expect(ospf).toContainText('2-Way');
  });

  test('queues', async ({ page }) => {
    await openDevice(page, 'Main Router', 'tab=queues');
    const table = page.getByRole('table', { name: 'Simple queues' });
    await expect(table.getByRole('row', { name: /guest-wifi/ })).toContainText('92 %');
    await expect(table.getByRole('row', { name: /cams/ })).toContainText('No limit');
    await page.getByRole('button', { name: 'Near limit (≥ 90 %)' }).click();
    await expect(table.locator('tbody tr')).toHaveCount(1);
    await page.getByRole('button', { name: 'Near limit (≥ 90 %)' }).click();
    await page.getByRole('radio', { name: /^Queue tree/ }).click();
    const tree = page.getByRole('table', { name: 'Queue tree' });
    await expect(tree.locator('tbody tr').first()).toContainText('wan-down');
    await expect(tree.getByRole('row', { name: /bulk-backup/ })).toBeVisible();
    await tree.getByRole('columnheader', { name: 'Name' }).click();
    await expect(page.locator('main')).toContainText('Sorted: hierarchy flattened');
  });

  test('firewall', async ({ page }) => {
    await openDevice(page, 'Main Router', 'tab=firewall');
    const table = page.getByRole('table', { name: 'Filter rules' });
    await expect(table.locator('tbody tr')).toHaveCount(12);
    await expect(page.locator('main')).toContainText('Rules are shown in router order');
    await expect(table.getByRole('row', { name: /old lab/ })).toContainText('Disabled');
    await expect(table).toContainText('Dynamic');
    await page.getByRole('radio', { name: 'Top hits' }).click();
    await expect(page.getByRole('columnheader', { name: 'Share of all filter hits' })).toBeVisible();
    await page.getByRole('radio', { name: /^Never hit/ }).click();
    await expect(table.locator('tbody tr')).toHaveCount(3);
    await expect(page.locator('main')).toContainText('rules haven\'t matched any packet since MikroNet started watching');
    await page.locator('main').getByRole('button', { name: '1h', exact: true }).click();
    await expect(page.getByRole('columnheader', { name: 'Hits (1h)' })).toBeVisible();
    await page.locator('main').getByRole('button', { name: '1d', exact: true }).click();
  });
});

test.describe('dashboard', () => {
  test('device issues card', async ({ page }) => {
    await navigateTo(page, '/');
    const card = page.getByRole('group', { name: 'Filter issues' }).locator('xpath=ancestor::*[contains(@class, "_card_")][1]');
    await expect(card).toContainText('4 RouterOS devices');
    await expect(card).toContainText('1 offline device not checked.');
    await expect(card.getByRole('button', { name: 'All 9', exact: true })).toBeVisible();
    await card.getByRole('button', { name: /^Hardware \d/ }).click();
    await expect(card.getByRole('link', { name: /PSU 2 failed/ })).toBeVisible();
    await card.getByRole('button', { name: 'All 9', exact: true }).click();
    await card.getByRole('button', { name: 'Show all 9 issues' }).click();
    await card.getByRole('link', { name: /ether5 PoE short circuit/ }).click();
    await expect(page).toHaveURL(/tab=ports&port=ether5/);
  });

  test('the devices table links to device pages', async ({ page }) => {
    await navigateTo(page, '/');
    await page.locator('main [class*="_deviceTile_"]').filter({ hasText: 'Core Switch' }).click();
    await expect(page.locator('main h1')).toHaveText('Core Switch');
  });
});

test.describe('API roles', () => {
  test('viewers read insights but cannot change them', async ({ page, request, authHeaders }) => {
    const id = await deviceId(page, 'Main Router');
    const viewer = await authHeaders('viewer');
    for (const path of ['issues', 'events', 'health', 'health/history', 'ports', 'vpn', 'routing', 'queues', 'firewall/filter']) {
      expect((await request.get(`/api/v1/devices/${id}/${path}`, { headers: viewer })).status(), path).toBe(200);
    }
    expect((await request.get('/api/v1/issues', { headers: viewer })).status()).toBe(200);
    expect((await request.post('/api/v1/devices/test-connection', { headers: viewer, data: { host: '127.0.0.1', port: 1 } })).status()).toBe(403);
    expect((await request.post(`/api/v1/devices/${id}/tls/trust`, { headers: viewer, data: { fingerprintSha256: 'ab' } })).status()).toBe(403);
    expect((await request.put(`/api/v1/devices/${id}/health/ignored`, { headers: viewer, data: { sensorKeys: [] } })).status()).toBe(403);
    expect((await request.put('/api/v1/settings/monitoring-thresholds', { headers: viewer, data: {} })).status()).toBe(403);
  });
});
