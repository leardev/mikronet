import { test, expect, dialog, deviceId, navigateTo, openSettingsTab, tableRows } from './fixtures';

// Encrypted API connection (device management on the Devices page), monitoring thresholds and alert rules.

async function openAddRouterOs(page: import('@playwright/test').Page) {
  await navigateTo(page, '/devices');
  await page.getByRole('button', { name: 'Add Device' }).click();
  await page.getByRole('button', { name: 'RouterOS', exact: true }).click();
  return dialog(page, 'Add RouterOS Device');
}

test('connection column, certificate banner and review dialog', async ({ page }) => {
  await navigateTo(page, '/devices');
  await expect(tableRows(page).filter({ hasText: 'Core Switch' })).toContainText('Unencrypted');
  await expect(tableRows(page).filter({ hasText: 'Main Router' })).toContainText('TLS · pinned');
  const banner = page.locator('main').getByRole('alert').filter({ hasText: 'Certificate changed on Office Switch' });
  await expect(banner).toContainText('Polling is stopped until you review the new certificate.');
  await banner.getByRole('button', { name: 'Review' }).click();

  const d = dialog(page, 'Certificate changed — Office Switch');
  await expect(d).toContainText('Trusted until now');
  await expect(d).toContainText('Presented now');
  await expect(d).toContainText('9A:0B:1C:2D');
  const trust = d.getByRole('button', { name: 'Trust new certificate' });
  await expect(trust).toBeDisabled();
  await d.getByLabel('I checked the new fingerprint on the router').check();
  await expect(trust).toBeEnabled();
  await d.getByRole('button', { name: 'Keep blocked' }).click();
  await expect(d).toHaveCount(0);

  // The row's connection badge opens the same dialog
  await page.getByRole('button', { name: 'Cert changed: review certificate for Office Switch' }).click();
  await expect(dialog(page, 'Certificate changed — Office Switch')).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog(page, 'Certificate changed — Office Switch')).toHaveCount(0);
});

test('add dialog: encrypted by default, the port follows the encryption', async ({ page }) => {
  const d = await openAddRouterOs(page);
  await expect(d.getByRole('radio', { name: 'Encrypted (API-SSL)' })).toHaveAttribute('aria-checked', 'true');
  await expect(d.getByLabel('API Port')).toHaveValue('8729');
  await expect(d.getByRole('radio', { name: 'Pin on first use' })).toHaveAttribute('aria-checked', 'true');
  await d.getByRole('radio', { name: 'Unencrypted (API)' }).click();
  await expect(d.getByLabel('API Port')).toHaveValue('8728');
  await expect(d).toContainText('The password and all data will be sent unencrypted.');
  await d.getByRole('radio', { name: 'Encrypted (API-SSL)' }).click();
  await expect(d.getByLabel('API Port')).toHaveValue('8729');
  await d.getByLabel('API Port').fill('9999');
  await expect(d).toContainText('Custom port kept. API-SSL usually runs on 8729.');
  await d.getByRole('radio', { name: 'Unencrypted (API)' }).click();
  await expect(d.getByLabel('API Port')).toHaveValue('9999');
  await d.getByRole('button', { name: 'Cancel' }).click();
});

test('add dialog: field errors and CA validation', async ({ page }) => {
  const d = await openAddRouterOs(page);
  await d.getByRole('button', { name: 'Add device' }).click();
  await expect(d).toContainText('Enter a name.');
  await expect(d.getByLabel('Name', { exact: true })).toBeFocused();
  await d.getByLabel('Name', { exact: true }).fill('e2e ca');
  await d.getByLabel('Host / IP').fill('127.0.0.1');
  await d.getByRole('radio', { name: 'My own CA' }).click();
  await d.getByLabel('CA certificate (PEM)').fill('not a certificate');
  await d.getByRole('button', { name: 'Add device' }).click();
  await expect(d).toContainText('Paste a PEM certificate');
  await d.getByRole('button', { name: 'Cancel' }).click();
});

test('add dialog: a failed connection test explains itself', async ({ page }) => {
  const d = await openAddRouterOs(page);
  await d.getByLabel('Host / IP').fill('127.0.0.1');
  await d.getByLabel('API Port').fill('1');
  await d.getByRole('button', { name: 'Test connection' }).click();
  await expect(d.getByRole('alert')).toContainText('Connection refused');
  // Changing the host clears the result
  await d.getByLabel('Host / IP').fill('127.0.0.2');
  await expect(d.getByRole('alert')).toHaveCount(0);
  await d.getByRole('button', { name: 'Cancel' }).click();
});

test('prepare router helper builds the script', async ({ page }) => {
  const d = await openAddRouterOs(page);
  await d.getByLabel('Host / IP').fill('192.0.2.1');
  await d.getByRole('button', { name: 'Prepare router for MikroNet…' }).click();
  const helper = dialog(page, 'Prepare router for MikroNet');
  const script = helper.getByLabel('RouterOS script');
  await expect(script).toContainText('/user group add name=mikronet-read policy=read,api,test');
  await expect(script).toContainText('subject-alt-name=IP:192.0.2.1');
  // RouterOS refuses to sign it with less (backend-rs/tests/api/chr.rs)
  await expect(script).toContainText('key-usage=digital-signature,key-encipherment,key-cert-sign,tls-server');
  await expect(script).toContainText('/ip service set api-ssl certificate=mikronet-api tls-version=only-1.2 disabled=no');
  await expect(script).not.toContainText('/ip service set api disabled=yes');
  await expect(helper.getByText('/certificate remove mikronet-api')).toBeVisible();
  await expect(helper.getByText('/user set mikronet password=')).toBeVisible();
  await helper.getByLabel('Turn off the unencrypted API (port 8728)').check();
  await expect(script).toContainText('/ip service set api disabled=yes');
  await helper.getByLabel('Only allow logins from (optional)').fill('10.0.0.5');
  await expect(script).toContainText('address=10.0.0.5/32');
  const password = await helper.getByLabel('Password').inputValue();
  expect(password).toMatch(/^[A-Za-z0-9]{24}$/);
  await helper.getByRole('button', { name: 'New password' }).click();
  await expect(helper.getByLabel('Password')).not.toHaveValue(password);
  await helper.getByLabel('Create a read-only user for MikroNet').uncheck();
  await expect(script).not.toContainText('/user add');
  await expect(helper.getByText('/user set')).toHaveCount(0);
  await helper.getByLabel('Create a certificate and turn on API-SSL').uncheck();
  await expect(helper.getByRole('button', { name: 'Copy script' })).toBeDisabled();
  await expect(helper.getByText('/certificate remove')).toHaveCount(0);
  await helper.getByLabel('Create a read-only user for MikroNet').check();
  await helper.getByRole('button', { name: 'Use these credentials' }).click();
  const back = dialog(page, 'Add RouterOS Device');
  await expect(back.getByLabel('Username')).toHaveValue('mikronet');
  await expect(back.getByLabel('Password')).not.toHaveValue('');
  await back.getByRole('button', { name: 'Cancel' }).click();
});

test('edit: deep link preselects encryption and the save sends the whole form', async ({ page }) => {
  const id = await deviceId(page, 'Core Switch');
  await navigateTo(page, `/settings?edit=${id}&tls=1`);
  const d = dialog(page, 'Edit RouterOS Device — Core Switch');
  await expect(d.getByRole('radio', { name: 'Encrypted (API-SSL)' })).toHaveAttribute('aria-checked', 'true');
  await expect(d.getByLabel('API Port')).toHaveValue('8729');
  await expect(page).not.toHaveURL(/edit=/);
  await d.getByRole('button', { name: 'Cancel' }).click();

  // Main Router has LAN/WAN lists: the PUT must carry them unchanged (intercepted, nothing is saved)
  const main = await deviceId(page, 'Main Router');
  let body: Record<string, unknown> | null = null;
  await page.route(`**/api/v1/devices/${main}`, async (route) => {
    if (route.request().method() !== 'PUT') return route.fallback();
    body = route.request().postDataJSON();
    const original = await (await route.fetch({ method: 'GET', headers: route.request().headers() })).json();
    await route.fulfill({ json: original });
  });
  await navigateTo(page, `/settings?edit=${main}`);
  const edit = dialog(page, 'Edit RouterOS Device — Main Router');
  await expect(edit.getByText('Pinned certificate · Pinned')).toBeVisible();
  await edit.getByRole('button', { name: 'Forget pinned certificate' }).click();
  await expect(edit).toContainText('The next certificate the router presents will be trusted automatically.');
  await edit.getByRole('button', { name: 'Cancel', exact: true }).first().click();
  await edit.getByLabel('Name', { exact: true }).fill('Main Router');
  await edit.getByRole('button', { name: 'Save changes' }).click();
  await expect(edit).toHaveCount(0);
  expect(body).toMatchObject({ lanInterfaceList: 'LAN', wanInterfaceList: 'WAN', useTls: true, tlsVerifyMode: 'Pinned' });
});

test('edit: another address asks for the password again', async ({ page }) => {
  // A refused save and a refused test change nothing and contact nothing
  const id = await deviceId(page, 'Main Router');
  await navigateTo(page, `/settings?edit=${id}`);
  const d = dialog(page, 'Edit RouterOS Device — Main Router');
  const password = d.getByLabel('Password', { exact: true });
  await expect(password).toHaveAttribute('placeholder', 'Leave blank to keep current');
  await d.getByLabel('Host / IP').fill('127.0.0.1');
  await expect(password).toHaveAttribute('placeholder', 'Enter it again for this change');
  for (const action of ['Test connection', 'Save changes']) {
    await d.getByRole('button', { name: action }).click();
    await expect(password).toBeFocused();
    await expect(password).toHaveAccessibleDescription(/Enter the password again/);
    await password.fill('x');
    await expect(password).toHaveAccessibleDescription('');
    await password.fill('');
  }
  await d.getByRole('button', { name: 'Cancel', exact: true }).click();
});

test('monitoring thresholds validate before saving', async ({ page }) => {
  await openSettingsTab(page, 'Alerts');
  const warn = page.getByRole('spinbutton', { name: 'CPU temperature warning threshold, °C' });
  await expect(warn).toHaveValue('70');
  await expect(page.getByRole('spinbutton', { name: 'RX power below critical threshold, dBm' })).toHaveValue('-25');
  const save = page.getByRole('button', { name: 'Save thresholds' });
  await expect(save).toBeDisabled();
  await warn.fill('90');
  await expect(page.locator('main')).toContainText('Critical must be higher than warning.');
  await expect(save).toBeDisabled();
  await page.getByRole('button', { name: 'Reset to defaults' }).click();
  await expect(warn).toHaveValue('70');
});

test('alert rules offer the device insight events', async ({ page }) => {
  await openSettingsTab(page, 'Alerts');
  await page.getByRole('button', { name: /Add Rule/ }).click();
  const d = dialog(page, 'Add Alert Rule');
  const type = d.getByLabel('Event Type');
  await type.selectOption('HardwareHealth');
  await expect(d.getByLabel('Minimum severity')).toHaveValue('1');
  await expect(d).toContainText('You\'ll also get a message when it recovers.');
  await type.selectOption('VpnPeerDown');
  await expect(d.getByLabel('Minimum severity')).toHaveCount(0);
  await expect(d.getByLabel('Threshold (optional)')).toHaveCount(0);
  await expect(type.locator('option', { hasText: 'TLS certificate changed' })).toHaveCount(1);
  await d.getByRole('button', { name: 'Cancel' }).click();
});

test('alert rules offer the network alert events', async ({ page }) => {
  await openSettingsTab(page, 'Alerts');
  await page.getByRole('button', { name: /Add Rule/ }).click();
  const d = dialog(page, 'Add Alert Rule');
  const type = d.getByLabel('Event Type');
  await type.selectOption('InterfaceErrors');
  await expect(d.getByLabel('Minimum severity')).toHaveValue('1');
  await expect(d).toContainText('judged by the Monitoring Thresholds above');
  await type.selectOption('LinkFlap');
  await expect(d).toContainText('A port that keeps going down');
  await type.selectOption('LinkSpeedDrop');
  await expect(d).toContainText('runs slower than usual for 15 minutes');
  await expect(d.getByLabel('Minimum severity')).toHaveCount(0);
  await type.selectOption('RogueDhcp');
  await expect(d.getByLabel('Minimum severity')).toHaveCount(0);
  await expect(d.getByLabel('Threshold (optional)')).toHaveCount(0);
  await expect(d).toContainText('Needs DHCP alerts set up on the router.');
  await expect(d).toContainText('You\'ll also get a message when it recovers.');
  await type.selectOption('DuplicateIp');
  await expect(d).toContainText('Two devices answer for the same IP address.');
  await type.selectOption('UploadAnomaly');
  await expect(d).not.toContainText('when it recovers');
  const min = d.getByLabel('Minimum upload in MB per hour (default 1000)');
  await expect(min).toHaveAttribute('placeholder', '1000');
  await expect(d).toContainText('Uploads under 100 MB an hour are never checked.');
  // Below the floor the rule can't be saved
  await d.getByLabel('Name').fill('Upload');
  await min.fill('50');
  await expect(d).toContainText('Enter 100 MB or more.');
  await expect(d.getByRole('button', { name: 'Create' })).toBeDisabled();
  await min.fill('500');
  await expect(d.getByRole('button', { name: 'Create' })).toBeEnabled();
  await expect(type.locator('optgroup[label="Network"] option')).toHaveCount(2);
  await d.getByRole('button', { name: 'Cancel' }).click();
});

test('data retention lists the insight history', async ({ page }) => {
  await openSettingsTab(page, 'Data Retention');
  for (const label of ['Hardware Health', 'Port Statistics', 'Queue & Firewall Counters', 'Device Events']) {
    await expect(page.getByRole('spinbutton', { name: label })).toBeVisible();
  }
});
