import { test, expect, dialog, deviceId, expectNoHorizontalOverflow, listRows, navigateMobile, navigateTo, rowButton, sheet, tableRows } from './fixtures';

test('devices list fits the phone', async ({ page }) => {
  await navigateMobile(page, 'Devices');
  await expect(page.locator('main h1')).toHaveText('Devices');
  await expectNoHorizontalOverflow(page);
  await expect(page.locator('main table')).toHaveCount(0);
  // Each device shows its address, issue state and connection security in one row
  const coreSwitch = listRows(page, 'Devices').filter({ hasText: 'Core Switch' });
  await expect(coreSwitch).toContainText('192.168.1.2');
  await expect(coreSwitch).toContainText('Critical');
  await expect(coreSwitch).toContainText('Unencrypted');
  // Tapping a device opens it
  await rowButton(coreSwitch).click();
  await expect(page.locator('main h1')).toHaveText('Core Switch');
});

test('the UniFi controller card keeps its actions on screen', async ({ page }) => {
  const now = new Date().toISOString();
  // The demo data has no controller
  await page.route('**/api/v1/unifi/config', (route) => route.fulfill({
    json: {
      id: '00000000-0000-0000-0000-000000000001', apiHost: 'https://unifi.home.example.net:8443', siteName: 'Default',
      enabled: true, pollingIntervalSeconds: 30, connectionStatus: 'Connected', trustSelfSignedCert: true,
      createdAt: now, lastPolledAt: now,
    },
  }));
  await navigateTo(page, '/devices');
  for (const name of ['Edit UniFi Controller', 'Delete UniFi Controller']) {
    const button = page.getByRole('button', { name });
    await button.scrollIntoViewIfNeeded();
    await expect(button).toBeInViewport({ ratio: 1 });
  }
  await expectNoHorizontalOverflow(page);
});

test('device page: the tab strip scrolls inside itself', async ({ page }) => {
  const id = await deviceId(page, 'Main Router');
  await navigateTo(page, `/devices/${id}?tab=firewall`);
  await expectNoHorizontalOverflow(page);
  const tab = page.getByRole('tab', { name: /^Firewall/ });
  await expect(tab).toHaveAttribute('aria-selected', 'true');
  await expect(tab).toBeInViewport();
});

test('ports: the port detail opens as a full-screen sheet', async ({ page }) => {
  const id = await deviceId(page, 'Main Router');
  await navigateTo(page, `/devices/${id}?tab=ports`);
  await tableRows(page).filter({ hasText: 'sfp-sfpplus1' }).getByRole('button', { name: /sfp-sfpplus1/ }).click();
  const detail = sheet(page, /sfp-sfpplus1/);
  await expect(detail.getByText('FS · SFP-10GLR-31')).toBeVisible();
  expect((await detail.boundingBox())!.y).toBe(0);
  await expect(page.getByRole('button', { name: 'Expand panel' })).toHaveCount(0);
  await expectNoHorizontalOverflow(page);
  // Back closes the sheet and stays on the Ports tab
  await page.goBack();
  await expect(detail).toHaveCount(0);
  await expect(page).toHaveURL(/tab=ports/);
});

test('ports: the toolbar of an offline device fits', async ({ page }) => {
  const id = await deviceId(page, 'Office Switch');
  await navigateTo(page, `/devices/${id}?tab=ports`);
  await expect(page.getByLabel('Search ports')).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('vpn: rows expand to show the hidden columns', async ({ page }) => {
  const id = await deviceId(page, 'Main Router');
  await navigateTo(page, `/devices/${id}?tab=vpn`);
  const toggle = page.getByRole('button', { name: /Branch Berlin, show details/ });
  await toggle.click();
  await expect(page.getByRole('button', { name: /Branch Berlin, hide details/ })).toHaveAttribute('aria-expanded', 'true');
  await expect(page.locator('main')).toContainText('203.0.113.7:13231');
  await page.getByRole('button', { name: /Branch Berlin, hide details/ }).click();
  await expect(page.getByRole('button', { name: /Branch Berlin, show details/ })).toHaveAttribute('aria-expanded', 'false');
  await expectNoHorizontalOverflow(page);
});

test('add RouterOS dialog scrolls and keeps its footer reachable', async ({ page }) => {
  await navigateTo(page, '/devices');
  await page.getByRole('button', { name: 'Add Device' }).click();
  await page.getByRole('button', { name: 'RouterOS', exact: true }).click();
  const d = dialog(page, 'Add RouterOS Device');
  await expect(d.getByRole('button', { name: 'Add device' })).toBeInViewport();
  const seg = await d.getByRole('radio', { name: 'Encrypted (API-SSL)' }).boundingBox();
  expect(seg!.height).toBeGreaterThanOrEqual(32);
  await d.getByRole('button', { name: 'Test connection' }).scrollIntoViewIfNeeded();
  await expect(d.getByRole('button', { name: 'Test connection' })).toBeInViewport();
  await d.getByRole('button', { name: 'Cancel' }).click();
});
