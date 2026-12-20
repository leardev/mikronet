import { deviceId, expect, expectNoHorizontalOverflow, navigateTo, openDevice, openSettingsTab, selectTab, test, unique } from './fixtures';

test('lists open problems and opens their details', async ({ page }) => {
  await navigateTo(page, '/problems');
  const list = page.getByRole('list', { name: 'Problems' });
  const unreadable = list.getByRole('button', { name: /Office Switch cannot be read/ });
  // The first comparison runs 15 s after the backend starts
  await expect(unreadable).toBeVisible({ timeout: 30_000 });
  // Security findings stay on the Security page
  await expect(list.getByRole('link')).toHaveCount(0);
  await expect(list).not.toContainText('Security');
  // Last seen well before the test started
  await expect(unreadable).toContainText(/for \d+[mhd]/);
  await unreadable.click();
  await expect(page).toHaveURL(/problem=\d+/);
  await expect(page.getByText('Configuration changes shortly before')).toBeVisible();
  await expect(page.getByRole('link', { name: 'Open Office Switch' })).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('the detail panel sticks beside the list, and shows in full below it on narrow windows', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 560 });
  await navigateTo(page, '/problems');
  const unreadable = page.getByRole('list', { name: 'Problems' }).getByRole('button', { name: /Office Switch cannot be read/ });
  await unreadable.click({ timeout: 30_000 });
  const panel = page.getByTestId('detail-panel');
  await expect(panel).toHaveCSS('position', 'sticky');
  await page.setViewportSize({ width: 900, height: 560 });
  await expect(panel).toHaveCSS('position', 'static');
  await expect(panel).toHaveCSS('max-height', 'none');
});

test('points to Security when findings are waiting there', async ({ page }) => {
  // The Security tests acknowledge incidents in parallel, so the count is fixed here
  await page.route('**/api/v1/ids/summary*', async (route) => {
    const response = await route.fetch();
    await route.fulfill({ response, json: { ...(await response.json()), openCritical: 1, openWarning: 1 } });
  });
  await navigateTo(page, '/problems');
  // A critical one makes it an alert
  const notice = page.getByRole('alert').filter({ hasText: '2 open security incidents not acknowledged' });
  await notice.getByRole('link', { name: 'Open Security' }).click();
  await expect(page).toHaveURL(/\/security$/);
});

test('an alert message link opens the problem it is about', async ({ page }) => {
  await navigateTo(page, '/problems');
  // The first comparison runs 15 s after the backend starts
  await expect(page.getByRole('list', { name: 'Problems' }).getByRole('button', { name: /Office Switch cannot be read/ })).toBeVisible({ timeout: 30_000 });
  const id = await deviceId(page, 'Office Switch');

  // As alert messages link: the problem's key and the alert's Unix time
  await navigateTo(page, `/problems?key=${encodeURIComponent(`device:${id}`)}&at=${Math.floor(Date.now() / 1000)}`);
  await expect(page).toHaveURL(/\/problems\?problem=\d+$/);
  await expect(page.getByTestId('detail-panel')).toContainText('Office Switch cannot be read');
});

test('an alert link to a resolved problem lists resolved problems too', async ({ page }) => {
  await navigateTo(page, '/problems');
  const unreadable = page.getByRole('list', { name: 'Problems' }).getByRole('button', { name: /Office Switch cannot be read/ });
  await unreadable.click({ timeout: 30_000 });
  const id = new URL(page.url()).searchParams.get('problem');
  // The seeded problems stay open: the lookup answers as for one that ended since the alert
  await page.route('**/api/v1/incidents/lookup*', route => route.fulfill({ json: { id: Number(id), resolved: true } }));
  await navigateTo(page, '/problems?key=device%3Aany&at=1');
  await expect(page).toHaveURL(new RegExp(`/problems\\?(?=.*problem=${id})(?=.*status=all)`));
  await expect(page.getByRole('radio', { name: 'All' })).toBeChecked();
  await expect(page.getByTestId('detail-panel')).toContainText('Office Switch cannot be read');
});

test('an alert link to a problem that is gone says so', async ({ page }) => {
  await navigateTo(page, '/problems?key=device%3A00000000-0000-4000-8000-000000000000');
  const notice = page.getByRole('status').filter({ hasText: "The problem from this alert can't be shown" });
  await expect(notice).toContainText("It isn't recorded yet, or it was deleted.");
  await notice.getByRole('button', { name: 'Dismiss' }).click();
  await expect(notice).toBeHidden();
  await expect(page).toHaveURL(/\/problems$/);
});

test('the old Incidents address leads to Problems', async ({ page }) => {
  await navigateTo(page, '/incidents?incident=7');
  await expect(page).toHaveURL(/\/problems\?problem=7$/);
  await expect(page.getByRole('heading', { name: 'Problems', level: 1 })).toBeVisible();
});

test('viewers cannot acknowledge', async ({ page, loginAsViewer }) => {
  await loginAsViewer();
  await navigateTo(page, '/problems');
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
  await row.getByRole('button', { name: `Delete ${name}` }).click();
  await page.getByRole('dialog', { name: `Delete ${name}?` }).getByRole('button', { name: 'Delete window' }).click();
  await expect(row).toHaveCount(0);
});
