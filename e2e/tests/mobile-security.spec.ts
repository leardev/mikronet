import { test, expect, dialog, expectFitsViewport, expectNoHorizontalOverflow, listRows, navigateTo, sheet } from './fixtures';

test('published services: a list, with the details and visitors in a sheet', async ({ page }) => {
  await navigateTo(page, '/security?tab=services');
  const row = listRows(page, 'Published services').filter({ hasText: 'TCP 443' });
  await expect(row).toContainText('NAS Server');
  await expect(row).toContainText('3 visitors');
  await expect(row).toContainText('192.168.1.110');
  await expectNoHorizontalOverflow(page);
  await row.getByRole('button').tap();
  const details = sheet(page, 'TCP 443 on NAS Server');
  await expect(details).toContainText('Photo gallery');
  await expect(details).toContainText('dsl-24.example.net');
  // The desktop tests mark this service in the meantime
  await expect(details.getByRole('button', { name: /^(Mark as public|Remove public mark)$/ })).toBeVisible();
  await expectNoHorizontalOverflow(page);
  await page.goBack();
  await expect(details).toHaveCount(0);
});

test('incidents: one about a visited client names the address that was visited', async ({ page }) => {
  await page.route('**/api/v1/ids/incidents?*', async route => {
    const response = await route.fetch();
    const body = await response.json();
    const [first, ...rest] = body.items;
    const visited = { ...first, title: 'Visited service', inbound: true, clientName: 'NAS Server', clientIp: '192.168.1.202' };
    await route.fulfill({ response, json: { ...body, items: [visited, ...rest] } });
  });
  await navigateTo(page, '/security');
  await expect(listRows(page, 'Incidents').filter({ hasText: 'Visited service' })).toContainText('192.168.1.202');
  await expectNoHorizontalOverflow(page);
});

test('connections: a filter by address says which one it is', async ({ page }) => {
  await navigateTo(page, '/connections?client=192.168.1.110&direction=in&hideIdle=0');
  await expect(page.getByRole('button', { name: /NAS Server \(192\.168\.1\.110\)/ })).toBeVisible();
});

test('mutes: client addresses can be entered', async ({ page }) => {
  await navigateTo(page, '/security?tab=mutes');
  await page.getByRole('button', { name: 'Add mute' }).tap();
  const editor = dialog(page, 'Add mute');
  const addresses = editor.getByRole('textbox', { name: 'Client addresses' });
  await addresses.fill('10.0.0.5, nas');
  await expect(editor.getByText('nas is not an address')).toBeVisible();
  await expectFitsViewport(page, addresses, 'Client addresses');
  await addresses.fill('2001:db8:1234:5678::9-2001:db8:1234:5678::10');
  await expect(editor.getByText('Only the addresses below')).toBeVisible();
  await expect(editor.getByRole('button', { name: 'Add mute' })).toBeEnabled();
  await expectNoHorizontalOverflow(page);
});
