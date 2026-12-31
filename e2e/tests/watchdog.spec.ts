import { test, expect, apiRequest, dialog, exerciseTimeRange, navigateTo, unique, tableRows } from './fixtures';
import { CHANGE, TARGET, alertLink } from './watchdog-link';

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

test("an alert's link shows a change from before the saved time range", async ({ page }) => {
  const link = await alertLink(page, { hoursAgo: 30 });
  await navigateTo(page, '/watchdog');
  await page.getByRole('button', { name: '1h', exact: true }).click();
  await navigateTo(page, link);
  await expect(page.getByText(CHANGE)).toBeInViewport();
  await expect(page.getByRole('button', { name: '1w', exact: true })).toHaveClass(/active/);
  // Choosing a range takes over from the link, whose range was never saved
  await page.getByRole('button', { name: '1d', exact: true }).click();
  await expect(page).not.toHaveURL(/at=/);
  await expect(page.getByText('No changes recorded')).toBeVisible();
});

test("an alert's link reaches back further than any preset, and says how far", async ({ page }) => {
  await navigateTo(page, await alertLink(page, { hoursAgo: 240 }));
  await expect(page.getByText(CHANGE)).toBeVisible();
  await expect(page.getByText(/^Change History · last 1w 3d/)).toBeVisible();
});

test("changes that can't be loaded are not reported as none", async ({ page }) => {
  const link = await alertLink(page, { hoursAgo: 30 });
  let broken = true;
  await page.route('**/api/v1/watchdog/events?*', r => broken ? r.fulfill({ status: 500, json: {} }) : r.fallback());
  await navigateTo(page, link);
  await expect(page.getByText("Couldn't load this target's changes")).toBeVisible();
  await expect(page.getByText('No changes recorded')).toHaveCount(0);
  broken = false;
  await page.getByRole('button', { name: /Retry|Try again/ }).click();
  await expect(page.getByText(CHANGE)).toBeVisible();
});

test("an alert's link to a deleted target says so", async ({ page }) => {
  await navigateTo(page, await alertLink(page, { hoursAgo: 30, targets: 0 }));
  await expect(page.getByText('This target was deleted')).toBeVisible();
  await expect(page.locator('main select').last()).toHaveValue(TARGET);
});
