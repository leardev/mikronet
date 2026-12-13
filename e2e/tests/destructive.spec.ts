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

test('traffic: DNS enrichment switches off and on', async ({ page }) => {
  await openSettingsTab(page, 'Traffic');
  const toggle = page.getByRole('switch', { name: 'DNS enrichment' });
  const initial = await toggle.isChecked();
  await toggle.click();
  await expect(toggle).toBeChecked({ checked: !initial });
  await toggle.click();
  await expect(toggle).toBeChecked({ checked: initial });
});

test('traffic: Cloudflare configuration saves, edits, clears its cache and is removed', async ({ page }) => {
  await openSettingsTab(page, 'Traffic');
  await page.getByLabel('Account ID').fill('e2e-account');
  await page.getByLabel('API Token').fill('e2e-token');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(page.locator('main')).toContainText('Account ID:');
  await expect(page.locator('main')).toContainText('e2e-account');

  await page.getByRole('button', { name: 'Edit', exact: true }).click();
  await expect(page.getByLabel('Account ID')).toHaveValue('e2e-account');
  await page.getByRole('button', { name: 'Cancel', exact: true }).click();

  const clear = apiRequest(page, '/api/v1/cloudflare/cache', 'DELETE');
  await page.getByRole('button', { name: 'Clear Cache' }).click();
  await clear;
  await page.getByRole('button', { name: 'Remove', exact: true }).click();
  const confirm = dialog(page, 'Remove Cloudflare?');
  await confirm.getByRole('button', { name: 'Cancel' }).click();
  await expect(page.locator('main')).toContainText('e2e-account');
  await page.getByRole('button', { name: 'Remove', exact: true }).click();
  await confirm.getByRole('button', { name: 'Remove Cloudflare' }).click();
  await expect(page.getByLabel('Account ID')).toBeVisible();
  await expect(page.getByLabel('Account ID')).toHaveValue('');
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
  await page.getByRole('button', { name: 'speaker', exact: true }).click();
  await expect(page.getByRole('button', { name: 'speaker', exact: true })).toHaveAttribute('aria-pressed', 'true');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect(row).toContainText(renamed);
  await row.click();
  await expect(page.getByRole('button', { name: 'speaker', exact: true })).toHaveAttribute('aria-pressed', 'true');
  await page.getByRole('button', { name: 'tv', exact: true }).click();
  await page.getByRole('button', { name: 'Save', exact: true }).click();

  // An empty name falls back to the hostname
  await save('');
  await expect(row).not.toContainText(renamed);
  await expect(row).toContainText(/samsung-tv/i);

  await save(original);
  await expect(row).toContainText(original);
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
  await openSettingsTab(page, 'General');
  await page.getByRole('button', { name: 'Export', exact: true }).click();
  const exp = dialog(page, 'Export settings');
  const password = 'e2e backup password';
  await exp.getByLabel('Password', { exact: true }).fill(password);
  await exp.getByLabel('Confirm password').fill(password);
  const [download] = await Promise.all([page.waitForEvent('download'), exp.getByRole('button', { name: 'Export', exact: true }).click()]);

  expect((await request.put('/api/v1/settings', { headers, data: { retentionLatencyDays: original + 7 } })).ok()).toBe(true);
  await page.getByRole('button', { name: 'Import', exact: true }).click();
  const imp = dialog(page, 'Import settings');
  await imp.getByLabel('Backup file').setInputFiles(await download.path());
  await imp.getByLabel('Password').fill(password);
  await imp.getByRole('button', { name: 'Import', exact: true }).click();
  await expect(imp).toBeHidden();
  await expect(page.getByText(/^Imported \d+ devices? \(0 new\)/)).toBeVisible();
  expect(await retention()).toBe(original);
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
