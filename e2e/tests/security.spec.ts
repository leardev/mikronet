import { test, expect, apiRequest, dialog, expectDownload, exerciseTimeRange, navigateTo, openDropdown, unique, tableRows, selectTab } from './fixtures';

// Incidents come from the demo seed (open, acknowledged and resolved) and from the live demo feed.
// The tests change shared incident state, so they run in order.
test.describe.configure({ mode: 'serial' });

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/security');
});

test('summary, charts, time range and refresh', async ({ page }) => {
  for (const text of ['Open critical', 'Open warnings', 'Unacknowledged', 'Incidents Over Time', 'Top Rules', 'Top Clients']) {
    await expect(page.locator('main')).toContainText(text);
  }
  await exerciseTimeRange(page);
  const request = apiRequest(page, '/api/v1/ids/');
  await page.getByRole('button', { name: 'Refresh data' }).click();
  await request;
});

test('severity and status filters', async ({ page }) => {
  const severity = page.getByRole('radiogroup', { name: 'Severity' });
  await severity.getByRole('radio', { name: 'Critical' }).click();
  const sev = (label: string) => tableRows(page).filter({ has: page.locator(`td:first-child [aria-label="${label}"]`) });
  await expect(sev('Critical').first()).toBeVisible();
  await expect(sev('Warning')).toHaveCount(0);
  await expect(sev('Info')).toHaveCount(0);
  await severity.getByRole('radio', { name: 'Warning+' }).click();
  await expect(sev('Warning').first()).toBeVisible();
  await expect(sev('Info')).toHaveCount(0);
  await severity.getByRole('radio', { name: 'All' }).click();

  const status = page.getByRole('radiogroup', { name: 'Status' });
  await status.getByRole('radio', { name: 'Resolved' }).click();
  await expect(page.locator('main')).toContainText('Outbound SMTP');
  await expect(tableRows(page).filter({ hasText: 'Active' })).toHaveCount(0);
  await status.getByRole('radio', { name: 'Open' }).click();
  await expect(tableRows(page).filter({ hasText: 'Outbound SMTP' })).toHaveCount(0);
  await status.getByRole('radio', { name: 'All' }).click();
});

test('rule filter, search, unacknowledged, top lists and clear filters', async ({ page }) => {
  const panel = await openDropdown(page, 'Rules');
  await panel.locator('label').filter({ hasText: 'Port scan' }).first().click();
  await expect(page).toHaveURL(/rule=port-scan/);
  await expect(tableRows(page)).toHaveCount(1);
  await panel.getByRole('button', { name: 'Clear all' }).click();
  await page.locator('main h1').click();

  const search = page.getByRole('searchbox', { name: 'Search title, IP, domain…' });
  await search.fill('203.0.113.25');
  await search.press('Enter');
  await expect(page).toHaveURL(/q=203\.0\.113\.25/);
  await expect(tableRows(page)).toHaveCount(1);
  await search.fill('');
  await expect(page).not.toHaveURL(/q=/);

  await page.getByRole('checkbox', { name: 'Unacknowledged' }).click();
  await expect(page).toHaveURL(/unack=1/);
  await page.getByRole('checkbox', { name: 'Unacknowledged' }).click();

  await page.getByRole('button', { name: /^Lateral movement \d+/ }).click();
  await expect(page).toHaveURL(/rule=lateral-movement/);
  await page.getByRole('button', { name: /^Work Laptop \d+/ }).click();
  await expect(page).toHaveURL(/client=/);
  await page.getByRole('button', { name: /^Client:/ }).click();
  await expect(page).not.toHaveURL(/client=/);
  await page.getByRole('button', { name: 'Clear filters' }).click();
  await expect(page).not.toHaveURL(/rule=/);
});

test('incident detail: evidence, expand, acknowledge and close', async ({ page }) => {
  await page.getByRole('checkbox', { name: 'Unacknowledged' }).click();
  await expect(page).toHaveURL(/unack=1/);
  await tableRows(page).first().click();
  await expect(page.locator('main')).toContainText('Evidence');
  await page.getByRole('button', { name: 'Expand panel' }).click();
  await page.getByRole('button', { name: 'Collapse panel' }).click();
  // The flows behind an incident are usually idle or closed, so the link shows those too
  const ack = page.getByRole('button', { name: 'Acknowledge', exact: true });
  // The cards and the sidebar badge are refetched right away
  const summary = page.waitForResponse((r) => r.url().includes('/api/v1/ids/summary') && r.request().method() === 'GET');
  await ack.click();
  await summary;
  await expect(ack).toHaveCount(0);
  await expect(page.locator('main')).toContainText(/Acknowledged.*by/);
  await page.getByRole('button', { name: 'Close', exact: true }).click();
  await expect(page.getByText('Evidence', { exact: true })).toHaveCount(0);
});

test('the flows link of an incident shows idle and closed flows too', async ({ page }) => {
  // The live demo feed keeps DNS-over-HTTPS incidents open; the link is shown on open connection incidents
  await navigateTo(page, '/security?status=open&q=DNS%20over%20HTTPS');
  await tableRows(page).first().click();
  await expect(page.getByRole('link', { name: 'Show live flows' })).toHaveAttribute('href', /hideIdle=0/);
});

test('mute from an incident: cancel, then mute and remove it again', async ({ page }) => {
  await page.getByRole('radiogroup', { name: 'Status' }).getByRole('radio', { name: 'Resolved' }).click();
  await tableRows(page).filter({ hasText: 'Outbound SMTP' }).first().click();
  await page.getByRole('button', { name: 'Mute…' }).click();
  const mute = dialog(page, 'Mute detections');
  await mute.getByRole('button', { name: 'Cancel' }).click();
  await expect(mute).toHaveCount(0);

  await page.getByRole('button', { name: 'Mute…' }).click();
  await mute.getByRole('radio', { name: /^Every rule for 203\.0\.113\.25/ }).check();
  await mute.getByRole('radiogroup', { name: 'Mute duration' }).getByRole('radio', { name: '24 hours' }).click();
  const reason = unique('e2e mute from incident');
  await mute.getByLabel('Reason (optional)').fill(reason);
  await mute.getByRole('button', { name: 'Mute', exact: true }).click();
  await expect(mute).toHaveCount(0);

  await selectTab(page, 'Mutes');
  const row = tableRows(page).filter({ hasText: reason });
  await expect(row).toContainText('203.0.113.25');
  await row.getByRole('button', { name: 'Remove mute' }).click();
  await expect(row).toHaveCount(0);
});

test('mutes: add with every criterion, validate, disable, edit and remove', async ({ page }) => {
  await selectTab(page, 'Mutes');
  await page.getByRole('button', { name: 'Add mute' }).click();
  const editor = dialog(page, 'Add mute');
  const name = unique('e2e mute');
  await editor.getByPlaceholder('e.g. Backup server SSH').fill(name);
  const rules = editor.getByRole('button', { name: 'Rules', exact: true });
  await rules.click();
  await editor.locator('label').filter({ hasText: 'Port scan' }).first().click();
  await editor.getByPlaceholder('e.g. Backup server SSH').click();
  await expect(editor.locator('button[title="Remove"]').filter({ hasText: /port scan/i })).toBeVisible();
  await editor.getByPlaceholder('Any, e.g. 22, 6000-6100').fill('not a port');
  await expect(editor.getByRole('button', { name: 'Add mute' })).toBeDisabled();
  await editor.getByPlaceholder('Any, e.g. 22, 6000-6100').fill('22, 6000-6100');
  await editor.getByRole('combobox', { name: 'Protocol' }).selectOption('TCP');
  await editor.getByRole('radio', { name: 'Outbound' }).click();
  await editor.getByRole('radio', { name: 'Up to warning' }).click();
  await editor.getByRole('radiogroup', { name: 'Expires' }).getByRole('radio', { name: '7 days' }).click();
  await editor.getByPlaceholder('Why this is muted').fill('scheduled scanner');
  await editor.getByRole('button', { name: 'Add mute' }).click();
  await expect(editor).toHaveCount(0);

  const row = tableRows(page).filter({ hasText: name });
  await expect(row).toContainText(/port scan/i);
  await expect(row).toContainText('Up to warning');
  await row.getByRole('switch', { name: 'Disable mute' }).click();
  await expect(row.getByRole('switch', { name: 'Enable mute' })).toBeVisible();
  await row.getByRole('switch', { name: 'Enable mute' }).click();

  await row.getByRole('button', { name: 'Edit mute' }).click();
  const edit = dialog(page, 'Edit mute');
  await edit.getByPlaceholder('e.g. Backup server SSH').fill(`${name} edited`);
  await edit.getByRole('button', { name: 'Save', exact: true }).click();
  const edited = tableRows(page).filter({ hasText: `${name} edited` });
  await expect(edited).toBeVisible();
  await edited.getByRole('button', { name: 'Remove mute' }).click();
  await expect(edited).toHaveCount(0);
});

test('rules: download the effective rules, reload, rule list', async ({ page }) => {
  await selectTab(page, 'Rules');
  await expect(page.locator('main')).toContainText('Port scan');
  await expectDownload(page, page.getByRole('button', { name: 'Effective rules' }), /^rules\.effective/);
  const reload = apiRequest(page, '/api/v1/ids/rules/reload', 'POST');
  await page.getByRole('button', { name: 'Reload' }).click();
  await reload;
});

test('threat intel: feed toggle, refresh, auth key and address-list patterns', async ({ page }) => {
  await selectTab(page, 'Threat intel & sources');
  const disable = page.getByRole('switch', { name: /^Disable / }).first();
  const feedName = (await disable.getAttribute('aria-label'))!.replace('Disable ', '');
  await disable.click();
  await expect(page.getByRole('switch', { name: `Enable ${feedName}` })).toBeVisible();
  await page.getByRole('switch', { name: `Enable ${feedName}` }).click();
  await expect(page.getByRole('switch', { name: `Disable ${feedName}` })).toBeVisible();

  const refresh = apiRequest(page, '/api/v1/ids/feeds/refresh', 'POST');
  await page.getByRole('button', { name: 'Refresh now' }).click();
  await refresh;

  const key = page.getByRole('textbox', { name: 'abuse.ch Auth-Key' });
  await key.fill('e2eTestKey123');
  await key.locator('xpath=..').getByRole('button', { name: 'Save' }).click();
  await expect(page.getByRole('button', { name: 'Remove' })).toBeVisible();
  await page.getByRole('button', { name: 'Remove' }).click();
  await expect(page.getByRole('button', { name: 'Remove' })).toHaveCount(0);

  const patterns = page.getByRole('textbox', { name: 'Watched address-list patterns' });
  const original = await patterns.inputValue();
  await patterns.fill(`${original}, e2e_list`);
  const save = page.getByRole('button', { name: 'Save' }).last();
  await save.click();
  await page.reload();
  await selectTab(page, 'Threat intel & sources');
  await expect(patterns).toHaveValue(/e2e_list/);
  await patterns.fill(original);
  await page.getByRole('button', { name: 'Save' }).last().click();
});

test('acknowledge all shown clears the unacknowledged count', async ({ page }) => {
  await page.getByRole('button', { name: 'Acknowledge all shown' }).click();
  await page.getByRole('checkbox', { name: 'Unacknowledged' }).click();
  await expect(tableRows(page)).toHaveCount(0);
});
