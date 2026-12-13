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

test('a past report opens, and delete asks first', async ({ page, request, authHeaders }) => {
  await navigateTo(page, '/reports');
  const del = page.getByRole('button', { name: /^Delete report / }).first();
  await expect(del).toBeVisible();
  // The backend adds the weekly report on its own two minutes after it starts, so counting rows races with it
  const deletes: string[] = [];
  page.on('request', r => { if (r.method() === 'DELETE' && r.url().includes('/api/v1/reports/')) deletes.push(r.url()); });
  const rows = page.locator('tbody tr').filter({ has: page.getByRole('button', { name: /^Delete report / }) });
  const last = rows.last();
  await last.locator('td').first().getByRole('button').focus();
  await page.keyboard.press('Enter');
  await expect(last).toHaveClass(/rowSelected/);

  await del.click();
  const confirm = dialog(page, 'Delete report?');
  await confirm.getByRole('button', { name: 'Cancel' }).click();
  await expect(confirm).toHaveCount(0);
  expect(deletes).toEqual([]);

  await page.getByRole('button', { name: /^Delete report / }).first().click();
  const deleted = page.waitForResponse(r => r.request().method() === 'DELETE' && r.url().includes('/api/v1/reports/'));
  await dialog(page, 'Delete report?').getByRole('button', { name: /Delete/ }).click();
  const response = await deleted;
  expect(response.status()).toBe(204);
  await expect(page.getByText('Report deleted')).toBeVisible();
  // Gone from the list the page shows
  const list = await (await request.get('/api/v1/reports?limit=100', { headers: await authHeaders('admin') })).json();
  expect(JSON.stringify(list)).not.toContain(response.url().split('/').pop()!);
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
