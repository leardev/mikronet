import {
  test,
  expect,
  selectTab,
  expectFitsViewport,
  expectNoHorizontalOverflow,
  expectPageRendered,
  navigateTo,
  getTab,
  withoutUnifiConsole,
} from './fixtures';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/settings');
});

test('renders without horizontal overflow', async ({ page }) => {
  await expectNoHorizontalOverflow(page);
});

test('renders page content', async ({ page }) => {
  await expectPageRendered(page);
});

test('displays the page title', async ({ page }) => {
  expect((await page.locator('header').textContent()) ?? '').toContain('Settings');
});

test('shows the settings tabs', async ({ page }) => {
  await expect(page.locator("[role='tablist'], [class*='tab']").first()).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('switches between tabs', async ({ page }) => {
  for (const name of ['Devices', 'Traffic', 'Data Retention', 'UniFi Integration']) {
    if ((await getTab(page, name).count()) > 0) {
      await selectTab(page, name);
      await expectPageRendered(page);
    }
  }
});

test('devices are managed on the Devices page', async ({ page }) => {
  await expect(getTab(page, 'Devices')).toHaveCount(0);
  await navigateTo(page, '/devices');
  await expect(page.locator('main')).toContainText('Main Router');
  await expect(page.getByRole('button', { name: 'Add Device' })).toBeVisible();
});

test('the Devices page opens the add device modal', async ({ page }) => {
  await navigateTo(page, '/devices');

  const addButton = page.locator('button').filter({ hasText: /add/i });
  if ((await addButton.count()) === 0) return;
  await addButton.first().click();
  await page.waitForTimeout(500);

  const modal = page.locator("[class*='modal'], [role='dialog']");
  if ((await modal.count()) === 0) return;

  await expect(modal.first()).toBeVisible();
  expect(await modal.first().locator('input').count()).toBeGreaterThan(0);
  await expectFitsViewport(page, modal.first(), 'Modal');
});

test('Data Retention tab shows retention inputs', async ({ page }) => {
  await selectTab(page, 'Data Retention');
  await expect(page.locator("input[type='number']").first()).toHaveValue(/^\d+$/);
});

test('Data Retention tab shows purge buttons', async ({ page }) => {
  await selectTab(page, 'Data Retention');
  await expect(page.locator('button').filter({ hasText: /purge|reset/i }).first()).toBeVisible();
});

test('Traffic tab shows the DNS enrichment toggle', async ({ page }) => {
  await selectTab(page, 'Traffic');
  await expect(page.locator("[class*='switch'], [role='switch'], input[type='checkbox']").first()).toBeVisible();
});

for (const tab of ['General', 'Modules', 'Authentication', 'Alerts', 'Audit Log']) {
  test(`${tab} tab fits the screen`, async ({ page }) => {
    await selectTab(page, tab);
    await expect(getTab(page, tab)).toHaveAttribute('aria-selected', 'true');
    await expectNoHorizontalOverflow(page);
  });
}

test('latency targets are added and deleted on a phone', async ({ page }) => {
  await selectTab(page, 'Alerts');
  const name = `phone target ${Date.now()}`;
  await page.getByLabel('Name (optional)').fill(name);
  await page.getByLabel('Host or IP address').fill('2001:db8::53');
  await page.getByRole('button', { name: 'Add target' }).click();
  const row = page.getByRole('row').filter({ hasText: name });
  await expect(row).toContainText('2001:db8::53');
  await expectNoHorizontalOverflow(page);
  await row.getByRole('button', { name: `Delete ${name}` }).click();
  await page.getByRole('dialog').getByRole('button', { name: 'Delete target' }).click();
  await expect(page.getByRole('row').filter({ hasText: name })).toHaveCount(0);
});

test('UniFi controller dialog fits the screen', async ({ page }) => {
  await withoutUnifiConsole(page);
  await navigateTo(page, '/devices');
  await page.getByRole('button', { name: 'Add Device' }).click();
  await page.getByRole('button', { name: 'UniFi Controller' }).click();
  await expect(page.getByRole('dialog', { name: 'Add UniFi Controller' })).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('the settings backup fits the screen', async ({ page }) => {
  await expect(page.getByRole('button', { name: 'Export', exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Import', exact: true })).toBeVisible();
  await expectNoHorizontalOverflow(page);
  await page.getByRole('button', { name: 'Export', exact: true }).click();
  const exp = page.getByRole('dialog', { name: 'Export settings' });
  await expectFitsViewport(page, exp, 'Export dialog');
  await expect(exp.getByRole('button', { name: 'Export', exact: true })).toBeInViewport();
});

test('shared addresses fit the screen, with long names and IPv6 ranges', async ({ page }) => {
  await page.route('**/api/v1/shared-addresses', route => route.fulfill({ json: [{
    id: 'a', name: 'kubernetes-ingress-production-frankfurt-with-a-long-name', holderCount: 1,
    addresses: ['10.77.0.192/27', '2001:db8:1111:2222:3333:4444:5555:0-2001:db8:1111:2222:3333:4444:5555:ffff'],
    holders: [{ ip: '2001:db8:1111:2222:3333:4444:5555:200', mac: 'AA:BB:CC:00:00:0A', clientId: 1, clientName: 'worker-node-2', isCurrent: true, lastSeenAt: new Date().toISOString() }],
  }] }));
  await navigateTo(page, '/settings');
  const entry = page.getByRole('listitem').filter({ has: page.getByRole('button', { name: /^Edit kubernetes-ingress/ }) });
  await expect(entry).toContainText('is on worker-node-2');
  await expectNoHorizontalOverflow(page);
  await expectFitsViewport(page, entry, 'shared address');
  await entry.getByRole('button', { name: /^Edit/ }).click();
  await expect(page.getByRole('dialog', { name: 'Edit shared address' }).getByRole('button', { name: 'Save' })).toBeInViewport();
});
