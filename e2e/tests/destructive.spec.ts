import { test, expect, apiRequest, dialog, navigateTo, unique, openSettingsTab, tableRows } from './fixtures';

// Changes that other spec files would notice: the instance name, modules, the device and client lists,
// stored configuration, and purges. The `destructive` project runs after all other projects.
test.describe.configure({ mode: 'serial' });

test('general: the instance name shows in the sidebar and resets to the default', async ({ page }) => {
  await openSettingsTab(page, 'General');
  const name = page.getByLabel('Instance name');
  const custom = unique('E2E Net');
  await name.fill(custom);
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(page.locator('aside, nav').first()).toContainText(custom);
  await expect(page).toHaveTitle(new RegExp(custom));

  await name.fill('');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(name).toHaveValue('MikroNet');
  await expect(page.locator('aside, nav').first()).not.toContainText(custom);
});

test('modules: switching one off hides its page, switching it on brings it back', async ({ page }) => {
  await openSettingsTab(page, 'Modules');
  const toggle = page.getByRole('switch', { name: 'Logs module' });
  const link = page.getByRole('link', { name: 'Logs', exact: true });
  await expect(link).toBeVisible();
  await toggle.click();
  await expect(toggle).not.toBeChecked();
  await expect(link).toHaveCount(0);
  await toggle.click();
  await expect(toggle).toBeChecked();
  await expect(link).toBeVisible();
});

// The real backend, which can't reach GitHub here
test('update checks can be turned off and on; a failed check says why', async ({ page }) => {
  await openSettingsTab(page, 'General');
  const toggle = page.getByRole('switch', { name: 'Check for updates' });
  const checkNow = page.getByRole('button', { name: 'Check now' });
  await expect(toggle).toHaveAttribute('aria-checked', 'true');
  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-checked', 'false');
  await expect(checkNow).toHaveCount(0);
  await page.reload();
  await expect(toggle).toHaveAttribute('aria-checked', 'false');
  // Turning it on checks right away
  await toggle.click();
  await expect(page.getByRole('alert')).toContainText("Couldn't reach GitHub", { timeout: 30_000 });
  await expect(toggle).toHaveAttribute('aria-checked', 'true');
  await expect(checkNow).toBeEnabled();
});

test('traffic: DNS enrichment switches off and on', async ({ page }) => {
  await openSettingsTab(page, 'Traffic');
  const toggle = page.getByRole('switch', { name: 'DNS enrichment' });
  const initial = await toggle.isChecked();
  await toggle.click();
  await expect(toggle).toBeChecked({ checked: !initial });
  await toggle.click();
  await expect(toggle).toBeChecked({ checked: initial });
});

test('devices: add, edit and delete a RouterOS device', async ({ page }) => {
  await navigateTo(page, '/devices');
  const name = unique('e2e router');
  await page.getByRole('button', { name: 'Add Device' }).click();
  await page.getByRole('button', { name: 'RouterOS', exact: true }).click();
  const add = dialog(page, 'Add RouterOS Device');
  await add.getByLabel('Name', { exact: true }).fill(name);
  // Unreachable on purpose: the e2e backend has no network route out
  await add.getByLabel('Host / IP').fill('127.0.0.1');
  await add.getByLabel('API Port').fill('1');
  await add.getByLabel('Password').fill('secret');
  await add.getByLabel('Polling Interval (seconds)').fill('60');
  await add.getByRole('button', { name: /^Add/ }).click();
  await expect(add).toHaveCount(0);

  const row = tableRows(page).filter({ hasText: name });
  await expect(row).toContainText('127.0.0.1');
  await row.getByRole('button', { name: 'Edit' }).click();
  const edit = dialog(page, `Edit RouterOS Device — ${name}`);
  await edit.getByLabel('Name', { exact: true }).fill(`${name} edited`);
  await edit.getByRole('button', { name: 'Save' }).click();
  await expect(edit).toHaveCount(0);

  const edited = tableRows(page).filter({ hasText: `${name} edited` });
  await expect(edited).toBeVisible();
  // Deleting asks for confirmation, and cancelling keeps the device
  const confirm = dialog(page, `Delete ${name} edited?`);
  await edited.getByRole('button', { name: 'Delete' }).click();
  await confirm.getByRole('button', { name: 'Cancel' }).click();
  await expect(edited).toBeVisible();
  await edited.getByRole('button', { name: 'Delete' }).click();
  await confirm.getByRole('button', { name: 'Delete device' }).click();
  await expect(edited).toHaveCount(0);
});

test('devices: add and delete a SwitchOS and a TP-Link switch', async ({ page }) => {
  await navigateTo(page, '/devices');
  for (const [item, title] of [['SwitchOS', 'Add SwitchOS Device'], ['TP-Link Switch', 'Add TP-Link Switch']]) {
    const name = unique(`e2e ${item}`);
    await page.getByRole('button', { name: 'Add Device' }).click();
    await page.getByRole('button', { name: item, exact: true }).click();
    const add = dialog(page, title);
    await add.getByLabel('Name', { exact: true }).fill(name);
    await add.getByLabel('Host / IP').fill('127.0.0.1');
    await add.getByLabel('Web Port').fill('1');
    await add.getByRole('button', { name: /^Add/ }).click();
    const row = tableRows(page).filter({ hasText: name });
    await expect(row).toBeVisible();
    await row.getByRole('button', { name: 'Delete' }).click();
    await dialog(page, `Delete ${name}?`).getByRole('button', { name: 'Delete device' }).click();
    await expect(row).toHaveCount(0);
  }
});

test('clients: rename, change the icon, clear the name again', async ({ page }) => {
  await navigateTo(page, '/clients');
  // Found by IP: the name changes. Saving closes the detail panel.
  const row = tableRows(page).filter({ hasText: '192.168.1.103' });
  const nameInput = page.getByRole('textbox', { name: 'Display Name' });
  const save = async (name: string) => {
    await row.click();
    await nameInput.fill(name);
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(nameInput).toHaveCount(0);
  };

  await row.click();
  const original = await nameInput.inputValue();
  const renamed = unique('E2E TV');
  await nameInput.fill(renamed);
  await page.getByRole('button', { name: 'Smart speaker', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Smart speaker', exact: true })).toHaveAttribute('aria-pressed', 'true');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(row).toContainText(renamed);
  await row.click();
  await expect(page.getByRole('button', { name: 'Smart speaker', exact: true })).toHaveAttribute('aria-pressed', 'true');
  // Back to the rules' guess, as seeded, so the shared database keeps no manual pick
  await page.getByRole('button', { name: /^Automatic/ }).click();
  await expect(page.getByRole('button', { name: /^Automatic/ })).toHaveAttribute('aria-pressed', 'true');
  await page.getByRole('button', { name: 'Save', exact: true }).click();

  // An empty name falls back to the hostname
  await save('');
  await expect(row).not.toContainText(renamed);
  await expect(row).toContainText(/samsung-tv/i);

  await save(original);
  await expect(row).toContainText(original);
});

test("clients: a device turned on for Who's home shows up there under its person, and off again", async ({ page }) => {
  await navigateTo(page, '/clients');
  const row = tableRows(page).filter({ hasText: '192.168.1.111' });
  const person = unique('E2E Person');
  const toggle = page.getByRole('switch');
  const saveClient = async () => {
    const put = apiRequest(page, '/api/v1/clients/', 'PUT');
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await put;
    await expect(toggle).toHaveCount(0);
  };

  await row.click();
  await expect(toggle).toHaveAttribute('aria-checked', 'false');
  await toggle.click();
  await page.getByRole('textbox', { name: 'Person' }).fill(person);
  await saveClient();

  await navigateTo(page, '/presence');
  const entry = page.locator('main li').filter({ hasText: person }).first();
  await expect(entry).toBeVisible();
  await expect(entry.getByRole('link', { name: /Pixel 8/ })).toBeVisible();

  // Turned off again: gone from the page
  await navigateTo(page, '/clients');
  await row.click();
  await expect(toggle).toHaveAttribute('aria-checked', 'true');
  await toggle.click();
  await saveClient();
  await navigateTo(page, '/presence');
  await expect(page.getByText(person)).toHaveCount(0);
});

test('authentication: the OIDC configuration saves while disabled', async ({ page }) => {
  await openSettingsTab(page, 'Authentication');
  await expect(page.getByRole('checkbox', { name: /^Enabled/ })).not.toBeChecked();
  const clientId = page.getByPlaceholder('my-app-client-id');
  await clientId.fill('e2e-client');
  await page.getByRole('button', { name: 'Save Configuration' }).click();
  await expect(page.locator('main')).toContainText('Configuration saved');
  await page.reload();
  await expect(clientId).toHaveValue('e2e-client');
  await clientId.fill('');
  await page.getByRole('button', { name: 'Save Configuration' }).click();
  await expect(page.locator('main')).toContainText('Configuration saved');
});

test('accounts: a local user signs in with a password and changes it', async ({ page, request, authHeaders }) => {
  const name = unique('e2e-user').replace(' ', '-');
  await openSettingsTab(page, 'Authentication');
  await page.getByRole('button', { name: 'Add user', exact: true }).click();
  const add = dialog(page, 'Add user');
  await add.getByLabel('User name').fill(name);
  await add.getByLabel('Password', { exact: true }).fill('e2e password 1');
  await add.getByLabel('Role').selectOption('admin');
  await add.getByRole('button', { name: 'Add user' }).click();
  await expect(tableRows(page).filter({ hasText: name })).toHaveCount(1);

  try {
    // A rejected token keeps the test issuer from signing in again: the sign-in screen shows
    await page.evaluate(() => localStorage.setItem('test_jwt_token', 'signed-out'));
    await page.reload();
    const form = page.getByRole('form', { name: 'Sign in with a password' });
    await form.getByLabel('User name').fill(name);
    await form.getByLabel('Password').fill('wrong password');
    await form.getByRole('button', { name: 'Sign in' }).click();
    await expect(page.getByRole('alert')).toContainText('The user name or password is wrong.');
    // What was typed stays
    await expect(form.getByLabel('User name')).toHaveValue(name);
    await form.getByLabel('Password').fill('e2e password 1');
    await form.getByRole('button', { name: 'Sign in' }).click();
    await expect(page.getByRole('complementary')).toContainText(name);

    await page.getByRole('link', { name: /^Your account/ }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Your account' })).toBeVisible();
    const change = page.getByRole('form', { name: 'Change password' });
    await change.getByLabel('Current password').fill('e2e password 1');
    await change.getByLabel('New password', { exact: true }).fill('e2e password 2');
    await change.getByLabel('Repeat new password').fill('e2e password 3');
    await expect(change.getByText("The passwords don't match.")).toBeVisible();
    await change.getByLabel('Repeat new password').fill('e2e password 2');
    await change.getByRole('button', { name: 'Change password' }).click();
    await expect(page.getByText('Password changed. Your other sessions were signed out.')).toBeVisible();
    // Passkeys need https, which the test stack doesn't have
    await expect(page.locator('main')).toContainText('Passkeys need a secure connection.');

    const signedIn = await request.post('/api/v1/auth/login', { data: { username: name, password: 'e2e password 2' } });
    expect(signedIn.status()).toBe(200);

    // A local account can make a key without expiry; it goes with the account
    const keyName = unique('e2e-forever');
    await openSettingsTab(page, 'Authentication');
    await page.getByRole('button', { name: 'Create API key', exact: true }).click();
    const create = dialog(page, 'Create API key');
    await create.getByLabel('Name').fill(keyName);
    await create.getByLabel('Expires after').selectOption({ label: 'No expiry' });
    await expect(create).toContainText("This key doesn't expire");
    await create.getByRole('button', { name: 'Create API key' }).click();
    const shown = dialog(page, `API key "${keyName}"`);
    await expect(shown).toContainText('It works until you revoke it.');
    const token = await shown.getByLabel('API key').inputValue();
    await shown.getByRole('button', { name: 'Done' }).click();
    await expect(tableRows(page).filter({ hasText: keyName })).toContainText('No expiry');
    expect((await request.get('/api/v1/dashboard', { headers: { Authorization: `Bearer ${token}` } })).status()).toBe(200);
  } finally {
    const headers = await authHeaders('admin');
    const users: { id: string; username: string }[] = await (await request.get('/api/v1/users', { headers })).json();
    for (const u of users.filter(u => u.username === name)) await request.delete(`/api/v1/users/${u.id}`, { headers });
  }
});

test('accounts: an API key is shown once, works, and stops working when revoked', async ({ page, request }) => {
  const name = unique('e2e-key');
  await openSettingsTab(page, 'Authentication');
  await page.getByRole('button', { name: 'Create API key', exact: true }).click();
  const create = dialog(page, 'Create API key');
  await create.getByLabel('Name').fill(name);
  await create.getByLabel('Expires after').selectOption({ label: '1 hour' });
  await create.getByRole('button', { name: 'Create API key' }).click();
  const shown = dialog(page, `API key "${name}"`);
  const token = await shown.getByLabel('API key').inputValue();
  expect(token).toMatch(/^mnk_/);
  await shown.getByRole('button', { name: 'Done' }).click();

  const bearer = { Authorization: `Bearer ${token}` };
  expect((await request.get('/api/v1/dashboard', { headers: bearer })).status()).toBe(200);
  // A viewer key reads, but doesn't change settings
  expect((await request.get('/api/v1/settings', { headers: bearer })).status()).toBe(403);

  const row = tableRows(page).filter({ hasText: name });
  await row.getByRole('button', { name: `Revoke API key ${name}` }).click();
  await dialog(page, 'Revoke API key?').getByRole('button', { name: 'Revoke API key' }).click();
  await expect(row).toHaveCount(0);
  expect((await request.get('/api/v1/dashboard', { headers: bearer })).status()).toBe(401);
});

test('security: a bulk acknowledgement can be undone', async ({ page, request, authHeaders }) => {
  // Earlier tests acknowledge everything: reopen one, so there is something to acknowledge
  const headers = await authHeaders('admin');
  const { items } = await (await request.get('/api/v1/ids/incidents', { headers })).json();
  expect((await request.delete(`/api/v1/ids/incidents/${items[0].id}/acknowledge`, { headers })).ok()).toBe(true);
  await navigateTo(page, '/security?unack=1');
  await expect(tableRows(page).first()).toBeVisible();
  await page.getByRole('button', { name: 'Acknowledge all shown' }).click();
  await expect(page.locator('main')).toContainText('No incidents match these filters');
  const undo = apiRequest(page, '/api/v1/ids/incidents/acknowledge', 'DELETE');
  await page.getByRole('button', { name: 'Undo' }).click();
  await undo;
  await expect(tableRows(page).first()).toBeVisible();
});

test('general: a settings backup restores what changed after the export', async ({ page, request, authHeaders }) => {
  const headers = await authHeaders('admin');
  const retention = async () => (await (await request.get('/api/v1/settings', { headers })).json()).retentionLatencyDays;
  const original = await retention();
  const shared = async (): Promise<{ id: string; name: string }[]> => (await request.get('/api/v1/shared-addresses', { headers })).json();
  const added = await request.post('/api/v1/shared-addresses', { headers, data: { name: 'e2e ingress', addresses: ['10.99.0.0/28', '2001:db8:99::/120'] } });
  expect(added.status()).toBe(201);
  const { id } = await added.json();
  try {
    await openSettingsTab(page, 'General');
    await page.getByRole('button', { name: 'Export', exact: true }).click();
    const exp = dialog(page, 'Export settings');
    const password = 'e2e backup password';
    await exp.getByLabel('Password', { exact: true }).fill(password);
    await exp.getByLabel('Confirm password').fill(password);
    const [download] = await Promise.all([page.waitForEvent('download'), exp.getByRole('button', { name: 'Export', exact: true }).click()]);

    expect((await request.put('/api/v1/settings', { headers, data: { retentionLatencyDays: original + 7 } })).ok()).toBe(true);
    expect((await request.delete(`/api/v1/shared-addresses/${id}`, { headers })).ok()).toBe(true);
    await page.getByRole('button', { name: 'Import', exact: true }).click();
    const imp = dialog(page, 'Import settings');
    await imp.getByLabel('Backup file').setInputFiles(await download.path());
    await imp.getByLabel('Password').fill(password);
    await imp.getByRole('button', { name: 'Import', exact: true }).click();
    await expect(imp).toBeHidden();
    await expect(page.getByText(/^Imported \d+ devices? \(0 new\)/)).toBeVisible();
    expect(await retention()).toBe(original);
    expect((await shared()).map(s => s.name)).toContain('e2e ingress');
  } finally {
    await request.delete(`/api/v1/shared-addresses/${id}`, { headers });
  }
});

test('retention: purge, clear and reset everything', async ({ page }) => {
  await openSettingsTab(page, 'Data Retention');
  const purge = apiRequest(page, '/api/v1/settings/purge', 'POST');
  await page.getByRole('button', { name: 'Purge Now' }).click();
  await purge;

  await page.getByRole('button', { name: 'Clear Icons' }).click();
  await expect(page.getByRole('button', { name: 'Cleared ✓' })).toBeVisible();

  await page.getByRole('button', { name: 'Purge Resolved' }).click();
  await expect(page.locator('main')).toContainText(/Deleted \d+ incidents?\./);
  await page.getByRole('button', { name: 'Purge All', exact: true }).click();
  await page.getByRole('button', { name: 'Confirm Purge' }).click();
  await expect(page.getByRole('button', { name: 'Purge All', exact: true })).toBeVisible();

  await page.getByRole('button', { name: 'Reset Clients', exact: true }).click();
  await page.getByRole('button', { name: 'Confirm Reset' }).click();
  await expect(page.getByRole('button', { name: 'Reset Clients', exact: true })).toBeVisible();

  await page.getByRole('button', { name: 'Reset All Stats', exact: true }).click();
  await page.getByRole('button', { name: 'Confirm Reset' }).click();
  await expect(page.getByRole('button', { name: 'Reset All Stats', exact: true })).toBeVisible();

  await navigateTo(page, '/security');
  await expect(tableRows(page).filter({ hasText: 'Outbound SMTP' })).toHaveCount(0);
});
