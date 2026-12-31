import { test, expect, dialog, expectFitsViewport, expectNoHorizontalOverflow, listRows, navigateTo, sheet } from './fixtures';

test('published services: a list, with the details and visitors in a sheet', async ({ page }) => {
  await navigateTo(page, '/security?tab=services');
  const host = page.getByRole('button', { name: /NAS Server.*4 services.*3 visitors/ });
  await expect(host).toHaveAttribute('aria-expanded', 'false');
  await host.tap();
  await expect(listRows(page, 'Services of NAS Server')).toHaveCount(4);
  const row = listRows(page, 'Services of NAS Server').filter({ hasText: 'TCP 443' });
  for (const text of ['Photo gallery', 'HTTPS', '3 visitors']) await expect(row).toContainText(text);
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
  await expect(row).toBeVisible();
  await host.tap();
  await expect(row).toHaveCount(0);
  // What a search finds is in sight
  await page.getByRole('searchbox', { name: 'Search services' }).fill('https');
  await expect(page.getByRole('button', { name: /NAS Server.*1 of 4 services/ })).toHaveAttribute('aria-expanded', 'true');
  await expect(listRows(page, 'Services of NAS Server')).toHaveCount(1);
});

test('published services: a long name fits, and its dialog closes before the details', async ({ page }) => {
  let otherBytes = 1024;
  await page.route('**/api/v1/ids/services?*', async route => {
    const response = await route.fetch();
    const body = await response.json();
    const https = body.services.find((s: { clientIp: string; port: number }) => s.clientIp === '192.168.1.110' && s.port === 443);
    await route.fulfill({ response, json: { ...body, otherBytes, services: [{ ...https, name: 'Pictures and videos of the whole family since the year 1998, for everybody who asks for them' }] } });
  });
  await navigateTo(page, '/security?tab=services');
  const row = listRows(page, 'Published services');
  for (const text of ['NAS Server', 'Pictures and videos', '3 visitors']) await expect(row).toContainText(text);
  expect(await row.locator('[class*="subtitle"]').evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
  await expectNoHorizontalOverflow(page);
  await row.getByRole('button').tap();
  const details = sheet(page, 'TCP 443 on NAS Server');
  // The title has no room for all of it
  await expect(details.locator('dl')).toContainText(/for everybody who asks for them\s*TCP 443 HTTPS/);
  await details.getByRole('button', { name: 'Change name' }).tap();
  const editor = dialog(page, 'Change service name');
  await expectFitsViewport(page, editor.getByRole('textbox', { name: 'Name' }), 'Name');
  await expect(editor.getByRole('button', { name: 'Save' })).toBeVisible();
  await expectNoHorizontalOverflow(page);
  // Also after the list behind it got new data
  otherBytes = 5 * 1024;
  await expect(async () => {
    await page.evaluate(() => window.dispatchEvent(new Event('visibilitychange')));
    await expect(page.getByText('Another 5 KB came from')).toBeAttached({ timeout: 500 });
  }).toPass();
  await page.keyboard.press('Escape');
  await expect(editor).toHaveCount(0);
  await expect(details).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(details).toHaveCount(0);
});

test('published services: a name is saved and removed again', async ({ page, request, authHeaders }) => {
  // No other test uses this port, but an earlier try of this one may have left its name
  const cleared = await request.put('/api/v1/ids/services/name', { headers: await authHeaders('admin'), data: { client: '192.168.1.110', port: 465, name: '' } });
  expect(cleared.ok()).toBe(true);
  await navigateTo(page, `/security?tab=services&service=${encodeURIComponent('192.168.1.110|TCP|465')}`);
  const details = sheet(page, 'TCP 465 on NAS Server');
  const editor = dialog(page, 'Change service name');
  const save = async (name: string) => {
    await details.getByRole('button', { name: 'Change name' }).tap();
    await editor.getByRole('textbox', { name: 'Name' }).fill(name);
    await editor.getByRole('button', { name: 'Save' }).tap();
    await expect(editor).toHaveCount(0);
  };
  await save('Mail relay');
  await expect(details).toContainText('Mail relay, TCP 465 on NAS Server');
  await page.reload();
  await expect(details).toContainText('Mail relay, TCP 465 on NAS Server');
  await save('');
  await expect(details).toContainText('Mail server, TCP 465 on NAS Server');
});

test('published services: the facts about a host are not cut off', async ({ page }) => {
  await page.route('**/api/v1/ids/services?*', async route => {
    const response = await route.fetch();
    const body = await response.json();
    const services = body.services.filter((s: { clientIp: string }) => s.clientIp === '192.168.1.110')
      .map((s: { portForwards: object[] }) => ({ ...s, visitors: 1212, portForwards: s.portForwards.map(f => ({ ...f, dynamic: true })) }));
    await route.fulfill({ response, json: { ...body, services } });
  });
  await navigateTo(page, '/security?tab=services');
  const facts = page.getByRole('button', { name: /NAS Server/ }).locator('[class*="subtitle"]');
  await expect(facts).toContainText(/4 services, 4 UPnP.*1,212\+ visitors.*192\.168\.1\.110/);
  expect(await facts.evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
  await expectNoHorizontalOverflow(page);
});

test('published services: a shared address goes by its own name', async ({ page }) => {
  await page.route('**/api/v1/ids/services?*', async route => {
    const response = await route.fetch();
    const body = await response.json();
    const https = body.services.find((s: { clientIp: string; port: number }) => s.clientIp === '192.168.1.110' && s.port === 443);
    // The second one has a port forward, and nobody knows its host yet
    const services = [{ ...https, clientIp: '192.168.1.202', hostKey: '192.168.1.202', sharedName: 'Ingress' },
      { ...https, clientIp: '192.168.1.203', hostKey: '192.168.1.203', sharedName: 'Standby', clientKey: '192.168.1.203', clientId: null, clientName: null, visitors: 0, lastSeenAt: null }];
    await route.fulfill({ response, json: { ...body, services } });
  });
  await navigateTo(page, '/security?tab=services');
  const rows = listRows(page, 'Published services');
  await expect(rows.filter({ hasText: 'Ingress' })).toContainText('192.168.1.202');
  await rows.filter({ hasText: 'Ingress' }).getByRole('button').tap();
  await expect(sheet(page, 'TCP 443 on Ingress')).toContainText('NAS Server');
  await expectNoHorizontalOverflow(page);
  await page.goBack();
  await rows.filter({ hasText: 'Standby' }).getByRole('button').tap();
  await expect(sheet(page, 'TCP 443 on Standby')).toContainText('Not known');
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
