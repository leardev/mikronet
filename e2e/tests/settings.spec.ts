import { readFileSync } from 'node:fs';
import { test, expect, apiRequest, dialog, navigateTo, unique, openSettingsTab, tableRows, selectTab, withoutUnifiConsole } from './fixtures';

// Settings that change what other pages show (modules, device list, instance name, purges) are covered
// by destructive.spec.ts, which runs after everything else.
test.describe.configure({ mode: 'serial' });

test('every tab opens and is kept in the URL', async ({ page }) => {
  await navigateTo(page, '/settings');
  for (const [tab, id, heading] of [
    ['General', 'general', 'Instance'],
    ['Modules', 'modules', 'Modules'],
    ['Traffic', 'traffic', 'Traffic Classification'],
    ['Data Retention', 'retention', 'Retention Periods'],
    ['Authentication', 'auth', 'Single sign-on (OIDC)'],
    ['Alerts', 'alerts', 'Alert Rules'],
    ['Audit Log', 'audit', 'Audit Log'],
  ]) {
    await page.getByRole('tab', { name: tab, exact: true }).click();
    // General is the default tab and leaves the URL clean
    if (id === 'general') await expect(page).not.toHaveURL(/tab=/);
    else await expect(page).toHaveURL(new RegExp(`tab=${id}`));
    await expect(page.locator('main')).toContainText(heading);
  }
  await page.reload();
  await expect(page.getByRole('tab', { name: 'Audit Log', exact: true })).toHaveAttribute('aria-selected', 'true');
});

test('general: save is only enabled for a changed name', async ({ page }) => {
  await openSettingsTab(page, 'General');
  const name = page.getByLabel('Instance name');
  const save = page.getByRole('button', { name: 'Save', exact: true });
  await expect(save).toBeDisabled();
  const current = await name.inputValue();
  await name.fill(`${current} x`);
  await expect(save).toBeEnabled();
  await name.fill(current);
  await expect(save).toBeDisabled();
});

test('general: shared addresses are added, changed and deleted', async ({ page }) => {
  await openSettingsTab(page, 'General');
  const name = unique('Ingress');
  await page.getByRole('button', { name: 'Add address' }).click();
  const add = dialog(page, 'Add shared address');
  const submit = add.getByRole('button', { name: 'Add address' });
  await expect(submit).toBeDisabled();
  await add.getByLabel('Name').fill(name);
  const addresses = add.getByLabel('Addresses');
  await addresses.fill('10.77.0.192/27\nnas');
  await submit.click();
  await expect(add).toContainText('nas is not an address, a network like 10.0.0.192/27 or a range like 10.0.0.50-10.0.0.69.');
  await expect(addresses).toHaveAttribute('aria-invalid', 'true');
  await addresses.fill('10.77.0.192/27, 2001:db8:77::10 - 2001:db8:77::1f');
  await expect(addresses).not.toHaveAttribute('aria-invalid', 'true');
  await submit.click();
  await expect(add).toBeHidden();
  const entry = page.getByRole('listitem').filter({ has: page.getByRole('button', { name: `Edit ${name}` }) });
  await expect(entry).toContainText('10.77.0.192/27, 2001:db8:77::10-2001:db8:77::1f');
  await expect(entry).toContainText('No known host');

  await entry.getByRole('button', { name: `Edit ${name}` }).click();
  const edit = dialog(page, 'Edit shared address');
  await expect(edit.getByLabel('Addresses')).toHaveValue('10.77.0.192/27\n2001:db8:77::10-2001:db8:77::1f');
  await edit.getByLabel('Addresses').fill('10.77.0.200');
  await edit.getByRole('button', { name: 'Save' }).click();
  await expect(edit).toBeHidden();
  await expect(entry).toContainText('10.77.0.200');
  await expect(entry).not.toContainText('10.77.0.192/27');

  await entry.getByRole('button', { name: `Delete ${name}` }).click();
  const confirm = dialog(page, 'Delete shared address?');
  await expect(confirm).toContainText('watched for conflicts and spoofing again');
  await confirm.getByRole('button', { name: 'Delete shared address' }).click();
  await expect(entry).toHaveCount(0);
});

test('general: shared addresses say which host has them', async ({ page }) => {
  const seen = (ip: string, minutesAgo: number, clientName: string | null) =>
    ({ isCurrent: minutesAgo < 10, ip, mac: 'AA:BB:CC:00:00:0A', clientId: clientName && 1, clientName, lastSeenAt: new Date(Date.now() - minutesAgo * 60_000).toISOString() });
  await page.route('**/api/v1/shared-addresses', route => route.fulfill({ json: [{
    id: 'a', name: 'Ingress', addresses: ['10.77.0.192/27', ...[1, 2, 3, 4, 5, 6, 7].map(i => `10.77.1.${i}`)], holderCount: 7,
    holders: [seen('10.77.0.200', 0, 'node-2'), seen('10.77.0.201', 180, 'node-1'), seen('10.77.0.202', 0, null), seen('10.77.0.203', 0, 'node-2'), seen('10.77.0.204', 0, 'node-2')],
  }] }));
  await openSettingsTab(page, 'General');
  const entry = page.getByRole('listitem').filter({ has: page.getByRole('button', { name: 'Edit Ingress' }) });
  await expect(entry).toContainText('10.77.1.5 +2 more');
  await expect(entry).toContainText('10.77.0.200 is on node-2');
  await expect(entry).toContainText(/10\.77\.0\.201 was on node-1, 3h.* ago/);
  await expect(entry.getByText(/3h.* ago/)).toHaveAttribute('title', /\d:\d{2}/);
  await expect(entry).toContainText('10.77.0.202 is on AA:BB:CC:00:00:0A');
  await expect(entry).not.toContainText('10.77.0.204');
  await entry.getByRole('button', { name: 'Show 5 of 7 addresses' }).click();
  await expect(entry).toContainText('10.77.0.204 is on node-2');
  await expect(entry).toContainText('and 2 more not listed');
  await entry.getByRole('button', { name: 'Show fewer' }).click();
  await expect(entry).not.toContainText('10.77.0.204');
  await expect(entry.getByRole('link', { name: 'node-1' })).toHaveAttribute('href', /\/clients\?client=1$/);
});

test('general: a search for load balancer finds the settings', async ({ page }) => {
  await navigateTo(page, '/');
  await page.keyboard.press('Control+k');
  await page.getByRole('combobox').fill('load balancer');
  await page.getByRole('option', { name: /General/ }).click();
  await expect(page.getByText('Shared addresses', { exact: true })).toBeVisible();
});

test('general: viewers get no shared addresses', async ({ page, loginAsViewer }) => {
  await loginAsViewer();
  await openSettingsTab(page, 'General');
  await expect(page.locator('main')).toContainText('Instance');
  await expect(page.getByText('Shared addresses')).toHaveCount(0);
});

test('general: settings export to an encrypted file; import checks file and password', async ({ page }) => {
  await openSettingsTab(page, 'General');
  await page.getByRole('button', { name: 'Export', exact: true }).click();
  const exp = dialog(page, 'Export settings');
  // The e2e backend requires sign-in (test issuer), so the file holds the secrets
  await expect(exp).toContainText('The file contains your device passwords');
  const password = 'e2e backup password';
  const field = exp.getByLabel('Password', { exact: true });
  await field.fill('short');
  await exp.getByRole('button', { name: 'Export', exact: true }).click();
  await expect(exp).toContainText('Use at least 12 characters.');
  await expect(field).toHaveAttribute('aria-invalid', 'true');
  await field.fill(password);
  await exp.getByLabel('Confirm password').fill(`${password}!`);
  await exp.getByRole('button', { name: 'Export', exact: true }).click();
  await expect(exp).toContainText("The passwords don't match.");
  await exp.getByLabel('Confirm password').fill(password);
  const [download] = await Promise.all([page.waitForEvent('download'), exp.getByRole('button', { name: 'Export', exact: true }).click()]);
  expect(download.suggestedFilename()).toMatch(/^mikronet-settings-\d{4}-\d{2}-\d{2}\.json$/);
  await expect(exp).toBeHidden();
  await expect(page.getByText('Settings exported. Keep the password somewhere safe.')).toBeVisible();
  const file = await download.path();
  const content = JSON.parse(readFileSync(file, 'utf8'));
  expect(content.format).toBe('mikronet-settings-backup');
  // Only the envelope is readable: no device list, hosts or settings keys
  for (const plain of ['"devices"', '192.168.', 'retention.', 'oidc.']) expect(JSON.stringify(content)).not.toContain(plain);

  // Nothing is imported here (destructive.spec.ts does that): only the checks before it
  await page.getByRole('button', { name: 'Import', exact: true }).click();
  const imp = dialog(page, 'Import settings');
  await imp.getByRole('button', { name: 'Import', exact: true }).click();
  await expect(imp).toContainText('Choose a backup file.');
  await expect(imp).toContainText('Enter the password the backup was exported with.');
  await imp.getByLabel('Backup file').setInputFiles(file);
  await imp.getByLabel('Password').fill('not the password');
  await imp.getByRole('button', { name: 'Import', exact: true }).click();
  await expect(imp).toContainText('The password is wrong, or the file is damaged.');
  await imp.getByLabel('Password').fill('still not it');
  await expect(imp).not.toContainText('The password is wrong');
  await imp.getByRole('button', { name: 'Cancel' }).click();
  await expect(imp).toBeHidden();
});

test('general: a settings backup larger than nginx takes by default reaches the backend', async ({ request, authHeaders }) => {
  const r = await request.post('/api/v1/settings/import', {
    headers: await authHeaders('admin'),
    data: { password: 'e2e backup password', backup: { padding: 'x'.repeat(3 * 1024 * 1024) } },
  });
  expect(r.status()).toBe(400);
  expect((await r.json()).field).toBe('file');
});

test('general: a proxy that refuses a large backup is named as the cause', async ({ page }) => {
  await page.route('**/api/v1/settings/import', r => r.fulfill({ status: 413, contentType: 'text/html', body: '<h1>413 Request Entity Too Large</h1>' }));
  await openSettingsTab(page, 'General');
  await page.getByRole('button', { name: 'Import', exact: true }).click();
  const d = dialog(page, 'Import settings');
  await d.getByLabel('Backup file').setInputFiles({ name: 'backup.json', mimeType: 'application/json', buffer: Buffer.from('{}') });
  await d.getByLabel('Password').fill('a long password');
  await d.getByRole('button', { name: 'Import', exact: true }).click();
  await expect(d).toContainText('The file is too large for the server, or for a proxy in front of it.');
});

test('general: a large import without a session is refused with the reason, not as a server error', async ({ request }) => {
  const data = { password: 'e2e backup password', backup: { padding: 'x'.repeat(4 * 1024 * 1024) } };
  const statuses: number[] = [];
  for (let i = 0; i < 15; i++) statuses.push((await request.post('/api/v1/settings/import', { data })).status());
  expect(statuses).toEqual(Array(15).fill(401));
});

for (const [name, result, expected] of [
  ['with sign-in on', { secretsIncluded: true, unreadablePasswords: ['IPinfo'], leftOut: ['latency target https://x', 'dashboard of ada'] },
    "Settings exported. The passwords or keys of IPinfo can't be decrypted and were left out. Enter them again after importing. Left out as not valid: latency target https://x, dashboard of ada."],
  ['with sign-in off and a long list', { secretsIncluded: false, unreadablePasswords: [], leftOut: ['setting a', 'setting b', 'setting c', 'setting d', 'setting e'] },
    'Settings exported without passwords, tokens, users and API keys, because sign-in is off. Left out as not valid: setting a, setting b, setting c and 2 more. The audit log names the others.'],
] as const) {
  test(`general: an export names what it left out, ${name}`, async ({ page }) => {
    await page.route('**/api/v1/settings/export', r => r.fulfill({ json: { backup: {}, ...result } }));
    await openSettingsTab(page, 'General');
    await page.getByRole('button', { name: 'Export', exact: true }).click();
    const d = dialog(page, 'Export settings');
    await d.getByLabel('Password', { exact: true }).fill('e2e backup password');
    await d.getByLabel('Confirm password').fill('e2e backup password');
    await d.getByRole('button', { name: 'Export', exact: true }).click();
    await expect(page.getByText(expected, { exact: true })).toBeVisible();
  });
}

test('general: viewers get no settings backup', async ({ page, loginAsViewer }) => {
  await openSettingsTab(page, 'General');
  await expect(page.locator('main')).toContainText('Backup');
  await loginAsViewer();
  await openSettingsTab(page, 'General');
  await expect(page.locator('main')).toContainText('Instance');
  await expect(page.getByRole('button', { name: 'Export', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Import', exact: true })).toHaveCount(0);
});

test('devices are managed on the Devices page; old Settings links go there', async ({ page }) => {
  await navigateTo(page, '/settings');
  await expect(page.getByRole('tab', { name: 'Devices', exact: true })).toHaveCount(0);
  await navigateTo(page, '/settings?tab=devices');
  await expect(page).toHaveURL(/\/devices$/);
  await expect(page.getByRole('button', { name: 'Add Device' })).toBeVisible();
});

test('devices: every add dialog opens and cancels', async ({ page }) => {
  await withoutUnifiConsole(page);
  await navigateTo(page, '/devices');
  for (const [item, title, placeholder] of [
    ['RouterOS', 'Add RouterOS Device', 'Core Router'],
    ['TP-Link Switch', 'Add TP-Link Switch', 'Office Switch'],
    ['SwitchOS', 'Add SwitchOS Device', 'Core Switch'],
  ]) {
    await page.getByRole('button', { name: 'Add Device' }).click();
    await page.getByRole('button', { name: item, exact: true }).click();
    const d = dialog(page, title);
    await expect(d.getByLabel('Name', { exact: true })).toHaveAttribute('placeholder', placeholder);
    await d.getByRole('button', { name: 'Cancel' }).click();
    await expect(d).toHaveCount(0);
  }

  // The menu closes on an outside click
  await page.getByRole('button', { name: 'Add Device' }).click();
  await expect(page.getByRole('button', { name: 'UniFi Controller' })).toBeVisible();
  await page.locator('main h1').click();
  await expect(page.getByRole('button', { name: 'UniFi Controller' })).toHaveCount(0);

  await page.getByRole('button', { name: 'Add Device' }).click();
  await page.getByRole('button', { name: 'UniFi Controller' }).click();
  const unifi = dialog(page, 'Add UniFi Controller');
  await expect(unifi.getByRole('button', { name: 'Save & Connect' })).toBeDisabled();
  await unifi.getByLabel('API Host').fill('https://127.0.0.1:1');
  await unifi.getByLabel('API Key').fill('e2e');
  await expect(unifi.getByRole('button', { name: 'Save & Connect' })).toBeEnabled();
  await unifi.getByRole('button', { name: 'Cancel' }).click();
  await expect(unifi).toHaveCount(0);
});

test('devices: a self-signed UniFi console is pinned to the certificate seen when fetching sites', async ({ page }) => {
  const fp = 'ab'.repeat(32);
  await withoutUnifiConsole(page);
  // No console is reachable from the e2e stack: answer the site lookup and the save here
  await page.route('**/api/v1/unifi/sites', route => route.fulfill({ json: { sites: [{ id: 's1', name: 'Default' }], certificateFingerprint: fp, certificateUnconfirmed: false } }));
  let saved: Record<string, unknown> | null = null;
  await page.route('**/api/v1/unifi/config', async route => {
    if (route.request().method() !== 'POST') return route.fallback();
    saved = route.request().postDataJSON();
    await route.fulfill({ status: 201, json: { ...saved, id: '00000000-0000-0000-0000-0000000000aa', enabled: true, connectionStatus: 'Pending' } });
  });
  await navigateTo(page, '/devices');
  await page.getByRole('button', { name: 'Add Device' }).click();
  await page.getByRole('button', { name: 'UniFi Controller' }).click();
  const unifi = dialog(page, 'Add UniFi Controller');
  await unifi.getByLabel('API Host').fill('https://127.0.0.1:1');
  await unifi.getByLabel('API Key').fill('e2e');
  await expect(unifi.getByRole('link', { name: /Learn more about UniFi certificates/ })).toHaveAttribute('href', /docs\/unifi\.md#certificates$/);
  await unifi.getByRole('radio', { name: 'Self-signed' }).click();
  const fetchSites = apiRequest(page, '/api/v1/unifi/sites', 'POST');
  await unifi.getByRole('button', { name: 'Fetch' }).click();
  expect((await fetchSites).postDataJSON()).toMatchObject({ apiHost: 'https://127.0.0.1:1', trustSelfSignedCert: true });
  await expect(unifi.getByText('Presented SHA-256')).toBeVisible();
  await expect(unifi.getByLabel('Site')).toHaveValue('s1');
  await unifi.getByRole('button', { name: 'Save & Connect' }).click();
  await expect(unifi).toHaveCount(0);
  expect(saved).toMatchObject({ trustSelfSignedCert: true, tlsFingerprint: fp, siteName: 's1' });
});

test('devices: a renewed UniFi certificate is checked before the saved key is sent', async ({ page }) => {
  const [oldFp, newFp] = ['ab'.repeat(32), 'cd'.repeat(32)];
  const now = new Date().toISOString();
  const config = {
    id: '00000000-0000-0000-0000-0000000000ab', apiHost: 'https://127.0.0.1:1', siteName: 's1', enabled: true, pollingIntervalSeconds: 60,
    connectionStatus: 'CertificateChanged', trustSelfSignedCert: true, tlsFingerprint: oldFp, createdAt: now, lastPolledAt: now,
  };
  let saved: Record<string, unknown> | null = null;
  await page.route('**/api/v1/unifi/config', async route => {
    if (route.request().method() === 'GET') return route.fulfill({ json: config });
    saved = route.request().postDataJSON();
    await route.fulfill({ json: { ...config, tlsFingerprint: newFp, connectionStatus: 'Pending' } });
  });
  // Without an expected certificate the backend withholds the saved key and only reports the certificate
  const lookups: Record<string, unknown>[] = [];
  await page.route('**/api/v1/unifi/sites', route => {
    const body = route.request().postDataJSON();
    lookups.push(body);
    return route.fulfill({ json: body.tlsFingerprint
      ? { sites: [{ id: 's1', name: 'Default' }], certificateFingerprint: newFp, certificateUnconfirmed: false }
      : { sites: [], certificateFingerprint: newFp, certificateUnconfirmed: true } });
  });
  await navigateTo(page, '/devices');
  await page.getByRole('button', { name: 'Edit UniFi Controller' }).click();
  const editor = dialog(page, 'Edit UniFi Controller');
  await expect(editor.getByText('Certificate changed').first()).toBeVisible();
  await editor.getByRole('button', { name: 'Forget pinned certificate' }).click();
  await editor.getByRole('button', { name: 'Keep pinned certificate' }).click();
  await editor.getByRole('button', { name: 'Forget pinned certificate' }).click();
  const save = editor.getByRole('button', { name: 'Save Changes' });
  await expect(save).toBeDisabled();
  // Checking against trusted CAs instead needs no certificate
  await editor.getByRole('radio', { name: 'Signed by a trusted CA' }).click();
  await expect(save).toBeEnabled();
  await editor.getByRole('radio', { name: 'Self-signed' }).click();
  await expect(editor.getByText("Click Fetch to check the console's certificate")).toBeVisible();
  await editor.getByRole('button', { name: 'Fetch' }).click();
  await expect(editor.getByText("MikroNet hasn't sent the saved API key yet")).toBeVisible();
  await expect(save).toBeDisabled();
  await editor.getByRole('button', { name: 'Fetch' }).click();
  await expect(editor.getByText('Compare this with the certificate on the console before you save')).toBeVisible();
  expect(lookups.map(l => l.tlsFingerprint)).toEqual([undefined, newFp]);
  await save.click();
  await expect(editor).toHaveCount(0);
  expect(saved).toMatchObject({ forgetPin: true, tlsFingerprint: newFp });
});

test('devices: a failed UniFi site lookup says why', async ({ page }) => {
  await withoutUnifiConsole(page);
  await navigateTo(page, '/devices');
  await page.getByRole('button', { name: 'Add Device' }).click();
  await page.getByRole('button', { name: 'UniFi Controller' }).click();
  const unifi = dialog(page, 'Add UniFi Controller');
  await unifi.getByLabel('API Host').fill('https://127.0.0.1:1');
  await unifi.getByLabel('API Key').fill('e2e');
  await unifi.getByRole('button', { name: 'Fetch' }).click();
  await expect(unifi.getByText("Couldn't fetch the sites")).toBeVisible();
  await unifi.getByRole('button', { name: 'Cancel' }).click();
});

test('devices: RouterOS interface lists can only be fetched with credentials', async ({ page }) => {
  await navigateTo(page, '/devices');
  await page.getByRole('button', { name: 'Add Device' }).click();
  await page.getByRole('button', { name: 'RouterOS', exact: true }).click();
  const d = dialog(page, 'Add RouterOS Device');
  const fetch = d.getByRole('button', { name: 'Fetch Interface Lists' });
  await expect(fetch).toBeDisabled();
  await expect(d).toContainText('Fill Host, Port, Username and Password first');
  // An unreachable address: the e2e backend has no route to any device anyway
  await d.getByLabel('Host / IP').fill('127.0.0.1');
  await d.getByLabel('API Port').fill('1');
  await d.getByLabel('Password').fill('secret');
  await expect(fetch).toBeEnabled();
  await d.getByRole('button', { name: 'Cancel' }).click();
});

test('devices: the edit dialog shows the device and cancels', async ({ page }) => {
  await navigateTo(page, '/devices');
  const row = tableRows(page).filter({ hasText: 'Office Switch' });
  await row.getByRole('button', { name: 'Edit Office Switch' }).click();
  const d = page.getByRole('dialog', { name: /^Edit .* — Office Switch$/ });
  await expect(d.getByLabel('Name', { exact: true })).toHaveValue('Office Switch');
  await expect(d.getByLabel('Password')).toHaveAttribute('placeholder', 'Leave blank to keep current');
  await d.getByRole('button', { name: 'Cancel' }).click();
  await expect(d).toHaveCount(0);
});

test('a change that fails to save says so', async ({ page }) => {
  await page.route('**/api/v1/modules', r => (r.request().method() === 'PUT' ? r.fulfill({ status: 500, json: { title: 'Internal error', status: 500 } }) : r.fallback()));
  await navigateTo(page, '/settings?tab=modules');
  const toggle = page.getByRole('switch', { name: 'Clients module' });
  await toggle.click();
  await expect(page.getByText('Something went wrong on the server.')).toBeVisible();
  await expect(toggle).toBeChecked();
});

test('authentication: without sign-in, changes need the setup code', async ({ page }) => {
  const config = { enabled: false, authority: null, clientId: null, adminGroups: null, viewerGroups: null, groupsClaim: 'groups', setupCodeRequired: true };
  await page.route('**/api/v1/auth/oidc-config/admin', r => r.fulfill({ json: config }));
  await page.route('**/api/v1/auth/oidc-config', r => {
    if (r.request().method() !== 'PUT') return r.fallback();
    if (r.request().postDataJSON().setupCode === 'abcd-ef01-2345') return r.fulfill({ json: config });
    const message = 'Enter the setup code from the server log.';
    return r.fulfill({ status: 400, json: { code: 'setup_code', field: 'setupCode', message, error: message } });
  });
  await navigateTo(page, '/settings?tab=auth');
  await page.getByPlaceholder('my-app-client-id').fill('app');
  await page.getByRole('button', { name: 'Save Configuration' }).click();
  await expect(page.locator('main')).toContainText('Enter the setup code from the server log.');
  await page.getByLabel('Setup code').fill('abcd-ef01-2345');
  await page.getByRole('button', { name: 'Save Configuration' }).click();
  await expect(page.locator('main')).toContainText('Configuration saved');
});

test('a backup that changes the sign-in settings asks for the setup code', async ({ page }) => {
  const sent: (string | undefined)[] = [];
  await page.route('**/api/v1/settings/import', r => {
    const { setupCode } = r.request().postDataJSON();
    sent.push(setupCode);
    const message = 'Enter the setup code from the server log.';
    return setupCode
      ? r.fulfill({ json: { devicesAdded: 0, devicesUpdated: 0, alertRulesRestored: 0, settingsRestored: 1, usersRestored: 2, otherEntriesRestored: 1, secretsIncluded: true } })
      : r.fulfill({ status: 400, json: { code: 'setup_code', field: 'setupCode', message, error: message } });
  });
  await navigateTo(page, '/settings');
  await page.getByRole('button', { name: 'Import', exact: true }).click();
  const d = dialog(page, 'Import settings');
  await d.getByLabel('Backup file').setInputFiles({ name: 'backup.json', mimeType: 'application/json', buffer: Buffer.from('{}') });
  await d.getByLabel('Password').fill('a long password');
  await d.getByRole('button', { name: 'Import', exact: true }).click();
  const code = d.getByLabel('Setup code');
  await expect(code).toBeFocused();
  await expect(d).toContainText('Enter the setup code from the server log.');
  await code.fill('abcd-ef01-2345');
  // The file had users, maybe you: the account is read again
  const account = apiRequest(page, '/api/v1/auth/status');
  await d.getByRole('button', { name: 'Import', exact: true }).click();
  await account;
  await expect(d).toHaveCount(0);
  await expect(page.getByText('Imported 1 setting, 2 users and 1 other entry.')).toBeVisible();
  expect(sent).toEqual([undefined, 'abcd-ef01-2345']);
});

test('a dialog stays open when text is selected beyond its edge, and closes on a click outside', async ({ page }) => {
  await navigateTo(page, '/settings?tab=alerts&maintenance=new');
  const plan = dialog(page, 'Plan maintenance');
  const name = plan.getByLabel('Name');
  await name.fill('Switch upgrade');
  const box = (await name.boundingBox())!;
  await page.mouse.move(box.x + 60, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(10, box.y + box.height / 2, { steps: 5 });
  await page.mouse.up();
  await expect(name).toHaveValue('Switch upgrade');
  await page.mouse.click(10, 10);
  await expect(plan).toHaveCount(0);
});

test('modules and traffic: every module and DNS enrichment has a switch', async ({ page }) => {
  await openSettingsTab(page, 'Modules');
  for (const m of ['Clients', 'Traffic', 'Connections', 'Security', 'Map', 'Topology', 'DNS', 'Watchdog', 'Logs', 'Reports']) {
    await expect(page.getByRole('switch', { name: `${m} module` })).toBeChecked();
  }
  await page.getByRole('tab', { name: 'Traffic', exact: true }).click();
  await expect(page.getByRole('switch', { name: 'DNS enrichment' })).toBeVisible();
});

test('traffic: local domains validate, save and clear', async ({ page }) => {
  await openSettingsTab(page, 'Traffic');
  const field = page.getByLabel('Domains', { exact: true });
  const save = page.getByRole('button', { name: 'Save local domains' });
  await expect(save).toBeDisabled();
  await field.fill('bad_name.example.net');
  await save.click();
  await expect(page.locator('main')).toContainText("isn't a domain name");
  // A domain no demo lookup uses, so other specs see the same DNS data
  await field.fill('Home.Example.NET,  *.lab.example.net');
  await save.click();
  await expect(page.getByText('Local domains saved')).toBeVisible();
  await expect(field).toHaveValue('home.example.net, lab.example.net');
  await expect(save).toBeDisabled();
  await field.fill('');
  await save.click();
  await expect(field).toHaveValue('');
});

test('traffic: the IPinfo token is checked, saved without being shown and removed', async ({ page }) => {
  await openSettingsTab(page, 'Traffic');
  // The card: the innermost element whose text starts with its title and that holds the field
  const card = page.locator('div').filter({ hasText: /^GeoIP/ }).filter({ has: page.getByLabel('IPinfo token') }).last();
  await expect(card.getByRole('link', { name: 'ipinfo.io/signup' })).toBeVisible();
  const field = card.getByLabel('IPinfo token');
  const save = card.getByRole('button', { name: 'Save token' });
  await expect(save).toBeDisabled();
  await expect(card.getByRole('button', { name: 'Remove token' })).toHaveCount(0);

  await field.fill('not a token!');
  await save.click();
  await expect(card).toContainText('only letters and digits');

  await field.fill('0123abcdef4567');
  await save.click();
  await expect(page.getByText('IPinfo token saved')).toBeVisible();
  await expect(card).toContainText('A token is saved.');
  await expect(field).toHaveValue('');
  await expect(card).not.toContainText('0123abcdef4567');

  // Removed again, so the backend (without internet here) stops trying to download
  await card.getByRole('button', { name: 'Remove token' }).click();
  await expect(page.getByText('IPinfo token removed')).toBeVisible();
  await expect(card.getByRole('link', { name: 'ipinfo.io/signup' })).toBeVisible();
});

test('traffic: viewers get no GeoIP token card', async ({ page, loginAsViewer }) => {
  await loginAsViewer();
  await openSettingsTab(page, 'Traffic');
  await expect(page.locator('main')).toContainText('Local domains');
  await expect(page.getByLabel('IPinfo token')).toHaveCount(0);
});

test('retention: steppers save, confirmations cancel', async ({ page }) => {
  await openSettingsTab(page, 'Data Retention');
  const input = page.getByRole('spinbutton', { name: 'Router Logs' });
  const before = Number(await input.inputValue());
  const stepper = input.locator('xpath=..');
  let save = apiRequest(page, '/api/v1/settings', 'PUT');
  await stepper.getByRole('button', { name: 'Increase' }).click();
  await save;
  await expect(input).toHaveValue(String(before + 1));
  save = apiRequest(page, '/api/v1/settings', 'PUT');
  await stepper.getByRole('button', { name: 'Decrease' }).click();
  await save;
  await expect(input).toHaveValue(String(before));

  for (const [open, confirm] of [['Reset All Stats', 'Confirm Reset'], ['Reset Clients', 'Confirm Reset'], ['Purge All', 'Confirm Purge']]) {
    await page.getByRole('button', { name: open, exact: true }).click();
    await expect(page.getByRole('button', { name: confirm })).toBeVisible();
    await page.getByRole('button', { name: 'Cancel', exact: true }).click();
    await expect(page.getByRole('button', { name: open, exact: true })).toBeVisible();
  }
});

test('authentication: API keys wait until sign-in is on', async ({ page }) => {
  // The status a fresh installation reports: nobody signs in, everyone is admin
  await page.route('**/api/v1/auth/status', route => route.fulfill({
    json: { authEnabled: false, authenticated: true, username: null, role: 'admin', authority: null, clientId: null, oidcEnabled: false, localSignIn: false, account: null },
  }));
  await page.goto('/');
  await openSettingsTab(page, 'Authentication');
  await expect(page.locator('main')).toContainText('Sign-in is off');
  await expect(page.getByRole('button', { name: 'Create API key', exact: true })).toHaveCount(0);
});

test('authentication: keys made through single sign-on always expire', async ({ page }) => {
  // The test issuer stands in for an identity provider
  await openSettingsTab(page, 'Authentication');
  await page.getByRole('button', { name: 'Create API key', exact: true }).click();
  const create = dialog(page, 'Create API key');
  await expect(create.getByLabel('Expires after').getByRole('option', { name: '90 days' })).toHaveCount(1);
  await expect(create.getByLabel('Expires after').getByRole('option', { name: 'No expiry' })).toHaveCount(0);
  await create.getByRole('button', { name: 'Cancel', exact: true }).click();
  await expect(create).toBeHidden();
});

test('authentication: a saved session waits for the server instead of signing in anyone', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('mikronet_session', 'mns_e2e-not-a-real-session'));
  await page.route('**/api/v1/auth/**', route => route.abort());
  await page.goto('/');
  const notice = page.getByRole('main').getByText("Can't reach the server");
  await expect(notice).toBeVisible({ timeout: 15_000 });
  await expect(page.getByRole('navigation').getByRole('link', { name: 'Settings' })).toHaveCount(0);
  // Once the server answers, the stale session is dropped and the app loads as usual
  await page.unroute('**/api/v1/auth/**');
  await expect(notice).toBeHidden({ timeout: 10_000 });
  await expect(page.getByRole('navigation').getByRole('link', { name: 'Settings' }).first()).toBeVisible();
  expect(await page.evaluate(() => localStorage.getItem('mikronet_session'))).toBeNull();
});

test('authentication: editing enables saving', async ({ page }) => {
  await openSettingsTab(page, 'Authentication');
  const save = page.getByRole('button', { name: 'Save Configuration' });
  await expect(save).toBeDisabled();
  const enabled = page.getByRole('checkbox', { name: /^Enabled/ });
  await enabled.click();
  await expect(page.locator('main')).toContainText('Sign-in with the identity provider is on');
  await expect(save).toBeEnabled();
  await enabled.click();
  await expect(page.locator('main')).not.toContainText('Sign-in with the identity provider is on');
  for (const placeholder of ['https://auth.example.com/application/o/myapp', 'my-app-client-id', 'groups', 'network-admins, infra-team', 'network-viewers, all-staff']) {
    await page.getByPlaceholder(placeholder).fill('e2e');
  }
  await expect(save).toBeEnabled();
});

test('alerts: add, toggle, edit and delete a rule', async ({ page }) => {
  await openSettingsTab(page, 'Alerts');
  await page.getByRole('button', { name: 'Add Rule' }).click();
  const add = dialog(page, 'Add Alert Rule');
  await expect(add.getByRole('button', { name: 'Create' }).or(add.getByRole('button', { name: 'Save' }))).toBeDisabled();
  const name = unique('e2e alert');
  await add.getByLabel('Name', { exact: true }).fill(name);
  await add.getByLabel('Event Type').selectOption('IdsIncident');
  await expect(add.getByLabel('Minimum severity')).toBeVisible();
  await add.getByLabel('Event Type').selectOption('HighCpu');
  await add.getByLabel('Threshold (optional)').fill('90');
  await add.getByLabel('Channel').selectOption('Webhook');
  await add.getByLabel('Cooldown (minutes)').fill('30');
  await add.getByRole('button', { name: 'Create' }).or(add.getByRole('button', { name: 'Save' })).click();
  await expect(add).toHaveCount(0);

  const row = tableRows(page).filter({ hasText: name });
  await expect(row).toContainText('High CPU');
  await expect(row).toContainText('Webhook');
  await row.getByRole('switch', { name: 'Disable' }).click();
  await expect(row.getByRole('switch', { name: 'Enable' })).toBeVisible();

  await row.getByRole('button', { name: 'Edit' }).click();
  const edit = dialog(page, 'Edit Alert Rule');
  await expect(edit.getByLabel('Name', { exact: true })).toHaveValue(name);
  await edit.getByLabel('Name', { exact: true }).fill(`${name} edited`);
  await edit.getByRole('button', { name: 'Save' }).or(edit.getByRole('button', { name: 'Update' })).click();
  const edited = tableRows(page).filter({ hasText: `${name} edited` });
  await expect(edited).toBeVisible();
  // Deleting asks first
  const confirm = dialog(page, `Delete ${name} edited?`);
  await edited.getByRole('button', { name: `Delete ${name} edited` }).click();
  await confirm.getByRole('button', { name: 'Cancel' }).click();
  await expect(edited).toBeVisible();
  await edited.getByRole('button', { name: `Delete ${name} edited` }).click();
  await confirm.getByRole('button', { name: 'Delete rule' }).click();
  await expect(edited).toHaveCount(0);
});

test('alerts: the add dialog cancels', async ({ page }) => {
  await openSettingsTab(page, 'Alerts');
  await page.getByRole('button', { name: 'Add Rule' }).click();
  await dialog(page, 'Add Alert Rule').getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog(page, 'Add Alert Rule')).toHaveCount(0);
});

test('alerts: a reminder offers the address messages link to, and the history links to the details', async ({ page }) => {
  // Answered here: other tests change the rules and settings
  let enabled = true;
  let address = '';
  const rule = () => ({ id: 'r1', name: 'Security', eventType: 'IdsIncident', channel: 'Webhook', threshold: 2, cooldownMinutes: 15, enabled, createdAt: '2026-12-30T10:00:00Z' });
  await page.route('**/api/v1/alerts/rules', r => r.fulfill({ json: [rule()] }));
  await page.route('**/api/v1/alerts/settings', r => {
    if (r.request().method() === 'PUT') address = r.request().postDataJSON()['alert.publicUrl'];
    return r.fulfill({ json: { 'alert.publicUrl': address } });
  });
  const sent = { eventType: 'IdsIncident', channel: 'Webhook', delivered: true, error: null, createdAt: '2026-12-30T10:00:00Z', attempts: 1, nextAttemptAt: null, deliveredAt: '2026-12-30T10:00:01Z' };
  await page.route('**/api/v1/alerts/notifications*', r => r.fulfill({ json: [
    { ...sent, id: 2, message: 'NAS holds 1,500 tracked connections across 80 peers', link: '/security?incident=7' },
    { ...sent, id: 1, message: 'Sent by an older version', link: null },
  ] }));
  await openSettingsTab(page, 'Alerts');
  const reminder = page.getByText('Alert messages have no link');
  await page.getByRole('button', { name: 'Add address' }).click();
  const field = page.getByLabel('MikroNet address (optional)');
  await expect(field).toBeFocused();
  await expect(field).toHaveValue(new URL(page.url()).origin);
  // Until it is saved
  await expect(reminder).toBeVisible();
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(reminder).toHaveCount(0);
  expect(address).toBe(new URL(page.url()).origin);

  await expect(tableRows(page).filter({ hasText: 'Sent by an older version' }).getByRole('link')).toHaveCount(0);
  await page.getByRole('link', { name: 'NAS holds 1,500 tracked connections across 80 peers' }).click();
  await expect(page).toHaveURL(/\/security\?incident=7$/);

  // Nothing to remind of while no rule sends messages
  [enabled, address] = [false, ''];
  await openSettingsTab(page, 'Alerts');
  await expect(tableRows(page).filter({ hasText: 'IDS incident' }).first()).toBeVisible();
  await expect(reminder).toHaveCount(0);
});

test('alerts: channel sections expand, save and test', async ({ page }) => {
  await openSettingsTab(page, 'Alerts');
  for (const [title, field] of [['Email (SMTP)', 'SMTP Host'], ['Webhook', 'Webhook URL'], ['Telegram', 'Bot Token']]) {
    await page.getByText(title, { exact: true }).click();
    await expect(page.getByLabel(field)).toBeVisible();
  }
  // Only one section is open at a time
  await expect(page.getByLabel('Webhook URL')).toHaveCount(0);
  await page.getByText('Telegram', { exact: true }).click();
  await expect(page.getByLabel('Bot Token')).toHaveCount(0);

  await page.getByText('Webhook', { exact: true }).click();
  const url = page.getByLabel('Webhook URL');
  const original = await url.inputValue();
  await url.fill('http://192.0.2.1/e2e-hook');
  const save = apiRequest(page, '/api/v1/alerts/settings', 'PUT');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await save;
  const test_ = apiRequest(page, '/api/v1/alerts/test', 'POST');
  await page.getByRole('button', { name: 'Test', exact: true }).click();
  await test_;
  await url.fill(original);
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(page.getByText('Notification History')).toBeVisible();
});

test('alerts: channel sections open with the keyboard', async ({ page }) => {
  await openSettingsTab(page, 'Alerts');
  const header = page.getByRole('button', { name: 'Telegram', exact: true });
  await expect(header).toHaveAttribute('aria-expanded', 'false');
  await header.focus();
  await page.keyboard.press('Enter');
  await expect(header).toHaveAttribute('aria-expanded', 'true');
  await expect(page.getByLabel('Bot Token')).toBeVisible();
});

test('alerts: a new SMTP server asks for the password next to the field', async ({ page }) => {
  // Answered here: the saved settings are shared with the other tests
  await page.route('**/api/v1/alerts/settings', (route) => route.request().method() === 'PUT'
    ? route.fulfill({ status: 400, json: { field: 'alert.smtp.password', message: 'Enter the SMTP password again.', error: 'Enter the SMTP password again.' } })
    : route.fulfill({ json: { 'alert.smtp.host': 'smtp.example.org', 'alert.smtp.password': '***' } }));
  await openSettingsTab(page, 'Alerts');
  await page.getByRole('button', { name: 'Email (SMTP)' }).click();
  await page.getByLabel('SMTP Host').fill('mail.example.net');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  const password = page.getByLabel('Password', { exact: true });
  await expect(password).toBeFocused();
  await expect(password).toHaveAccessibleDescription('Enter the SMTP password again.');
  await password.fill('new');
  await expect(password).toHaveAccessibleDescription('');
});

test('audit log lists recent changes and pages through them', async ({ page }) => {
  await openSettingsTab(page, 'Audit Log');
  const rows = tableRows(page);
  await expect(rows.first()).toBeVisible();
  const next = page.getByRole('button', { name: 'Next page' });
  if (await next.count() && await next.isEnabled()) {
    await next.click();
    await expect(page.locator('main')).toContainText(/Page 2 of \d+/);
    await page.getByRole('button', { name: 'Previous page' }).click();
    await expect(page.locator('main')).toContainText(/Page 1 of \d+/);
  }
});

test('alerts: latency targets are added, validated and deleted', async ({ page }) => {
  await openSettingsTab(page, 'Alerts');
  const card = page.locator('main').filter({ hasText: 'Latency Targets' });
  await expect(page.getByRole('link', { name: /Learn more about latency targets/ })).toHaveAttribute('href', /docs\/alerts\.md#latency-targets-and-watchdog$/);
  const host = page.getByLabel('Host or IP address');

  await host.fill('not a host');
  await page.getByRole('button', { name: 'Add target' }).click();
  await expect(card.getByText('Enter an IPv4 or IPv6 address or a host name')).toBeVisible();

  await host.fill('8.8.8.8');
  await page.getByRole('button', { name: 'Add target' }).click();
  await expect(card.getByText('This target is already monitored.')).toBeVisible();

  const name = unique('e2e target');
  await page.getByLabel('Name (optional)').fill(name);
  await host.fill('192.0.2.53');
  await page.getByRole('button', { name: 'Add target' }).click();
  const row = tableRows(page).filter({ hasText: name });
  await expect(row).toContainText('192.0.2.53');
  await expect(host).toHaveValue('');

  await row.getByRole('button', { name: `Delete ${name}` }).click();
  const confirm = dialog(page, `Delete ${name}?`);
  await confirm.getByRole('button', { name: 'Delete target' }).click();
  await expect(confirm).toHaveCount(0);
  await expect(tableRows(page).filter({ hasText: name })).toHaveCount(0);
});

test('alerts: viewers see the latency targets but cannot change them', async ({ page, loginAsViewer }) => {
  await loginAsViewer();
  await openSettingsTab(page, 'Alerts');
  const row = tableRows(page).filter({ hasText: '8.8.8.8' });
  await expect(row).toHaveCount(1);
  await expect(row.getByRole('button')).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Add target' })).toHaveCount(0);
});

test('latency targets show the icon of their site or network', async ({ page }) => {
  // The e2e stack has no GeoIP database and no internet, so organisations and icons are mocked
  const extra = [
    { id: '00000000-0000-4000-8000-000000000001', label: 'By name', host: 'dns.quad9.net', asName: null, asDomain: null },
    { id: '00000000-0000-4000-8000-000000000002', label: 'By address', host: '2620:fe::fe', asName: 'Example Networks', asDomain: 'network.example' },
    { id: '00000000-0000-4000-8000-000000000003', label: 'Private', host: '192.168.1.9', asName: null, asDomain: null },
    { id: '00000000-0000-4000-8000-000000000004', label: 'Local name', host: 'router', asName: null, asDomain: null },
    { id: '00000000-0000-4000-8000-000000000005', label: 'Contains a brand', host: 'metabase.example', asName: null, asDomain: null },
  ];
  await page.route('**/api/v1/latency/hosts', async route => {
    const hosts = await (await route.fetch()).json();
    await route.fulfill({ json: [...hosts, ...extra.map(h => ({ ...h, enabled: true, sortOrder: 99, latestLatencyMs: 5 }))] });
  });
  await page.route('**/api/v1/dashboard', async route => {
    const dashboard = await (await route.fetch()).json();
    await route.fulfill({ json: { ...dashboard, latency: [...dashboard.latency, ...extra.map(h => ({ ...h, latencyMs: 5 }))] } });
  });
  const requested: string[] = [];
  await page.route('**/api/v1/icons/**', route => {
    const name = decodeURIComponent(new URL(route.request().url()).pathname.split('/').pop()!);
    requested.push(name);
    // dns.quad9.net has no icon of its own, so its base domain is tried next
    return ['quad9.net', 'network.example', 'metabase.example'].includes(name)
      ? route.fulfill({ contentType: 'image/svg+xml', body: '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16"/></svg>' })
      : route.fulfill({ status: 404 });
  });

  await openSettingsTab(page, 'Alerts');
  const row = (text: string) => tableRows(page).filter({ hasText: text });
  await expect(row('dns.quad9.net').locator('img')).toHaveCount(1);
  await expect(row('2620:fe::fe').locator('img')).toHaveCount(1);
  // "meta" inside a word is not the Facebook glyph
  await expect(row('metabase.example').locator('img')).toHaveCount(1);
  for (const host of ['8.8.8.8', '192.168.1.9', 'Local name']) {
    await expect(row(host).locator('td').first().locator('svg')).toHaveCount(1);
    await expect(row(host).locator('img')).toHaveCount(0);
  }
  expect(requested).toEqual(expect.arrayContaining(['dns.quad9.net', 'quad9.net', 'network.example']));
  // Addresses and local names are never sent to the icon services
  for (const host of ['2620:fe::fe', '192.168.1.9', 'router']) expect(requested).not.toContain(host);

  await navigateTo(page, '/');
  const card = (name: string) => page.locator('main [class*="_latencyItem_"]').filter({ hasText: name });
  await expect(card('By name').locator('img')).toHaveCount(1);
  await expect(card('By address').locator('img')).toHaveCount(1);
  await expect(card('Private').locator('[class*="_latencyIcon_"] svg')).toHaveCount(1);

  // Phones show one compact row per target
  await page.setViewportSize({ width: 412, height: 915 });
  const compact = (name: string) => page.locator('main [class*="_latencyRow_"]').filter({ hasText: name });
  await expect(compact('By name').locator('img')).toHaveCount(1);
  await expect(compact('By address').locator('img')).toHaveCount(1);
  await expect(compact('Private').locator('[class*="_latencyIconSmall_"] svg')).toHaveCount(1);
});

test('alerts: SMTP encryption offers STARTTLS, TLS and none', async ({ page }) => {
  await openSettingsTab(page, 'Alerts');
  await page.getByText('Email (SMTP)', { exact: true }).click();
  const encryption = page.getByLabel('Encryption');
  await expect(encryption).toHaveValue('starttls');
  await expect(page.getByLabel('SMTP Port')).toHaveAttribute('placeholder', '587');
  await encryption.selectOption('tls');
  await expect(page.getByLabel('SMTP Port')).toHaveAttribute('placeholder', '465');
  await encryption.selectOption('none');
  await expect(page.getByText('The mail and the SMTP password travel unencrypted.')).toBeVisible();
});

test('settings cards link to the guides', async ({ page }) => {
  await openSettingsTab(page, 'Modules');
  await expect(page.getByRole('link', { name: /Learn more about modules/ })).toHaveAttribute('href', 'https://github.com/leardev/mikronet/blob/main/docs/settings.md#modules');
  await selectTab(page, 'Authentication');
  const auth = page.getByRole('link', { name: /Learn more about setting up sign-in/ });
  await expect(auth).toHaveAttribute('target', '_blank');
  await expect(auth).toHaveAttribute('rel', /noopener/);
});
