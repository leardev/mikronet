import { test, expect, apiRequest, dialog, exerciseTimeRange, navigateTo, unique, tableRows } from './fixtures';

test.describe.configure({ mode: 'serial' });

test('add, edit, check, disable and delete a target', async ({ page }) => {
  await navigateTo(page, '/watchdog');
  const label = unique('Watchdog');
  await page.getByRole('button', { name: 'Add Target' }).click();
  const add = dialog(page, 'Add Watchdog Target');
  await add.getByLabel('Label').fill(label);
  await add.getByLabel('Hostname').fill(`${label.split(' ')[1]}.example.com`);
  await add.getByLabel('Check type').selectOption('Dns');
  await add.getByPlaceholder(/System resolver/).fill('1.1.1.1');
  await add.getByRole('button', { name: /Add|Save|Create/ }).last().click();
  await expect(add).toHaveCount(0);
  const row = tableRows(page).filter({ hasText: label });
  await expect(row).toBeVisible();
  await expect(row).toContainText('via 1.1.1.1');

  const check = apiRequest(page, '/api/v1/watchdog/targets/', 'POST');
  await row.getByRole('button', { name: 'Check now' }).click();
  await check;

  await row.getByRole('button', { name: 'Edit' }).click();
  const edit = dialog(page, 'Edit Watchdog Target');
  await edit.getByLabel('Label').fill(`${label} edited`);
  await edit.getByRole('button', { name: /Save/ }).click();
  await expect(tableRows(page).filter({ hasText: `${label} edited` })).toBeVisible();

  const edited = tableRows(page).filter({ hasText: `${label} edited` });
  await edited.getByRole('switch').click();
  await expect(edited.getByRole('switch')).toHaveAttribute('aria-checked', 'false');
  await edited.getByRole('switch').click();
  await expect(edited.getByRole('switch')).toHaveAttribute('aria-checked', 'true');

  // Selecting the row filters the history to it, the history select does the same
  await edited.locator('td').nth(1).click();
  await expect(page).toHaveURL(/target=/);
  await page.locator('main select').last().selectOption({ label: 'All targets' });
  await expect(page).not.toHaveURL(/target=/);

  await edited.getByRole('button', { name: `Delete ${label} edited` }).click();
  await dialog(page, `Delete ${label} edited?`).getByRole('button', { name: 'Delete target' }).click();
  await expect(edited).toHaveCount(0);
});

test('the add dialog validates and cancels', async ({ page }) => {
  await navigateTo(page, '/watchdog');
  await page.getByRole('button', { name: 'Add Target' }).click();
  const add = dialog(page, 'Add Watchdog Target');
  await expect(add.getByRole('button', { name: /Add|Save|Create/ }).last()).toBeDisabled();
  await add.getByLabel('Check type').selectOption('Ping');
  await expect(add.getByPlaceholder(/System resolver/)).toHaveCount(0);
  await add.getByRole('button', { name: 'Cancel' }).click();
  await expect(add).toHaveCount(0);
});

test('time range and refresh', async ({ page }) => {
  await navigateTo(page, '/watchdog');
  await exerciseTimeRange(page);
  const request = apiRequest(page, '/api/v1/watchdog');
  await page.getByRole('button', { name: 'Refresh data' }).click();
  await request;
});
