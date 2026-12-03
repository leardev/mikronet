import { expect, expectNoHorizontalOverflow, navigateTo, openDevice, openSettingsTab, selectTab, test, unique } from './fixtures';

test('lists open problems of all kinds and opens their details', async ({ page }) => {
  await navigateTo(page, '/incidents');
  const list = page.getByRole('list', { name: 'Incidents' });
  const unreadable = list.getByRole('button', { name: /Office Switch cannot be read/ });
  // The first comparison runs 15 s after the backend starts
  await expect(unreadable).toBeVisible({ timeout: 30_000 });
  await expect(list.getByRole('link', { name: /Security/ }).first()).toBeVisible();
  // Last seen well before the test started
  await expect(unreadable).toContainText(/for \d+[mhd]/);
  await unreadable.click();
  await expect(page).toHaveURL(/incident=\d+/);
  await expect(page.getByText('Configuration changes shortly before')).toBeVisible();
  await expect(page.getByRole('link', { name: 'Open Office Switch' })).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('viewers cannot acknowledge', async ({ page, loginAsViewer }) => {
  await loginAsViewer();
  await navigateTo(page, '/incidents');
  await page.getByRole('button', { name: /Office Switch cannot be read/ }).click({ timeout: 30_000 });
  await expect(page.getByText('Configuration changes shortly before')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Acknowledge' })).toHaveCount(0);
});

test('a device shows its configuration changes', async ({ page }) => {
  await openDevice(page, 'Main Router');
  await selectTab(page, 'Changes');
  await expect(page.getByText("Some settings can't be read")).toBeVisible();
  const dns = page.locator('details').filter({ hasText: 'Changed' });
  await dns.locator('summary').click();
  await expect(dns.locator('del')).toHaveText('1.1.1.1');
  await expect(dns.locator('ins')).toHaveText('1.1.1.1,9.9.9.9');
  await expect(page.getByText('forward → drop “guest to LAN”')).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('plans, ends and deletes maintenance for a device', async ({ page }) => {
  const name = unique('Maintenance');
  await openDevice(page, 'Lab CHR');
  await page.getByRole('button', { name: 'Maintenance', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Plan maintenance' });
  await expect(dialog.getByRole('checkbox', { name: 'Lab CHR' })).toBeChecked();
  await dialog.getByLabel('Name').fill(name);
  await dialog.getByRole('radio', { name: '2 h' }).click();
  await dialog.getByRole('button', { name: 'Save' }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByTitle(new RegExp(`^${name}, until`))).toBeVisible();

  await openSettingsTab(page, 'Alerts');
  const row = page.getByRole('list', { name: 'Maintenance windows' }).getByRole('listitem').filter({ hasText: name });
  await expect(row).toContainText('Active');
  await row.getByRole('button', { name: 'End now' }).click();
  await expect(row).toContainText('Over');
  await row.getByRole('button', { name: 'Delete' }).click();
  await expect(row).toHaveCount(0);
});
