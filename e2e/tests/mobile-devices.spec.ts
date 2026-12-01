import { test, expect, dialog, deviceId, expectNoHorizontalOverflow, navigateMobile, navigateTo, openSettingsTab, tableRows } from './fixtures';

test('devices list fits the phone', async ({ page }) => {
  await navigateMobile(page, 'Devices');
  await expect(page.locator('main h1')).toHaveText('Devices');
  await expectNoHorizontalOverflow(page);
  const visible = await page.locator('main table thead th').evaluateAll(ths => ths.filter(th => (th as HTMLElement).offsetParent !== null).map(th => th.textContent?.trim()));
  expect(visible).toEqual(['Name', 'Issues', 'Connection']);
  // Status and connection stay readable for screen readers
  await expect(tableRows(page).filter({ hasText: 'Core Switch' })).toContainText('Unencrypted');
});

test('device page: the tab strip scrolls inside itself', async ({ page }) => {
  const id = await deviceId(page, 'Main Router');
  await navigateTo(page, `/devices/${id}?tab=firewall`);
  await expectNoHorizontalOverflow(page);
  const tab = page.getByRole('tab', { name: /^Firewall/ });
  await expect(tab).toHaveAttribute('aria-selected', 'true');
  await expect(tab).toBeInViewport();
});

test('ports: the panel opens above the table', async ({ page }) => {
  const id = await deviceId(page, 'Main Router');
  await navigateTo(page, `/devices/${id}?tab=ports`);
  await tableRows(page).filter({ hasText: 'sfp-sfpplus1' }).getByRole('button', { name: /sfp-sfpplus1/ }).click();
  const panel = page.locator('main').getByText('FS · SFP-10GLR-31');
  await expect(panel).toBeVisible();
  const panelBox = await panel.boundingBox();
  const tableBox = await page.getByRole('table', { name: 'Ports' }).boundingBox();
  expect(panelBox!.y).toBeLessThan(tableBox!.y);
  await expect(page.getByRole('button', { name: 'Expand panel' })).toBeHidden();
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
  await openSettingsTab(page, 'Devices');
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
