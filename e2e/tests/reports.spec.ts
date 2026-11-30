import { test, expect, dialog, navigateTo } from './fixtures';

test.describe.configure({ mode: 'serial' });

test('generate now creates a report and opens it', async ({ page }) => {
  await navigateTo(page, '/reports');
  await page.getByRole('button', { name: 'Generate now' }).click();
  await expect(page.locator('main')).toContainText('Daily Data Volume', { timeout: 20_000 });
  await expect(page.locator('main')).toContainText('Top Applications');
  await expect(page.locator('main')).toContainText('Manual');
});

test('the device selector switches to per-device reports', async ({ page }) => {
  await navigateTo(page, '/reports');
  const device = page.locator('main select').first();
  await device.selectOption({ label: 'Main Router' });
  await expect(page).toHaveURL(/device=/);
  await page.getByRole('button', { name: 'Generate now' }).click();
  await expect(page.locator('main')).toContainText('Daily Data Volume', { timeout: 20_000 });
  await device.selectOption({ label: 'Network-wide' });
  await expect(page).not.toHaveURL(/device=/);
});

test('a past report opens, and delete asks first', async ({ page }) => {
  await navigateTo(page, '/reports');
  const del = page.getByRole('button', { name: /^Delete report / }).first();
  await expect(del).toBeVisible();
  const before = await page.getByRole('button', { name: /^Delete report / }).count();
  const rows = page.locator('tbody tr').filter({ has: page.getByRole('button', { name: /^Delete report / }) });
  const last = rows.last();
  await last.locator('td').first().click();
  await expect(last).toHaveClass(/rowSelected/);

  await del.click();
  const confirm = dialog(page, 'Delete report?');
  await confirm.getByRole('button', { name: 'Cancel' }).click();
  await expect(confirm).toHaveCount(0);
  await expect(page.getByRole('button', { name: /^Delete report / })).toHaveCount(before);

  await page.getByRole('button', { name: /^Delete report / }).first().click();
  await dialog(page, 'Delete report?').getByRole('button', { name: /Delete/ }).click();
  await expect(page.getByRole('button', { name: /^Delete report / })).toHaveCount(before - 1);
});

test('email delivery settings save', async ({ page }) => {
  await navigateTo(page, '/reports');
  const enabled = page.getByRole('checkbox', { name: /Email weekly reports/ });
  await enabled.check();
  await page.getByRole('textbox', { name: 'Recipient(s)' }).fill('reports@example.com');
  const saved = page.waitForResponse(r => r.url().includes('/api/v1/reports/settings') && r.request().method() === 'PUT');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  expect((await saved).ok()).toBe(true);
  await page.reload();
  await expect(page.getByRole('textbox', { name: 'Recipient(s)' })).toHaveValue('reports@example.com');
  await page.getByRole('checkbox', { name: /Email weekly reports/ }).uncheck();
  await page.getByRole('button', { name: 'Save', exact: true }).click();
});
