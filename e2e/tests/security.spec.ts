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

test('published services: says which router was not read, and who a port forward is open to', async ({ page }) => {
  await page.route('**/api/v1/ids/services?*', async route => {
    const response = await route.fetch();
    await route.fulfill({ response, json: { ...await response.json(), unreadRouters: ['Branch Router'] } });
  });
  await selectTab(page, 'Published services');
  await expect(page.getByText('The port forwards of Branch Router haven’t been read yet')).toBeVisible();
  await page.getByRole('button', { name: 'Game server, TCP/UDP 27015-27030' }).click();
  await expect(page.getByTestId('detail-panel')).toContainText('Only open to friends');
});

test('published services: groups those of one host, with its totals', async ({ page }) => {
  // A mail server with both families, and a cluster node with another address
  await page.route('**/api/v1/ids/services?*', async route => {
    const response = await route.fetch();
    const body = await response.json();
    const https = body.services.find((s: { port: number }) => s.port === 443);
    const service = (clientName: string | null, clientIp: string, hostKey: string, port: number, application: string | null, visitors: number, mb: number, isPublic = false) =>
      ({ ...https, clientName, clientIp, hostKey, port, application, visitors, txBytes: mb * 2 ** 20, rxBytes: 0, portForwards: [], public: isPublic ? { by: 'admin', at: https.lastSeenAt } : null });
    await route.fulfill({ response, json: { ...body, services: [
      service('mail', '10.5.0.7', '70', 25, 'Email (SMTP)', 12, 3, true),
      service('mail', '10.5.0.7', '70', 465, 'Email (SMTP)', 5, 2),
      service('mail', '2001:db8:9::7', '70', 993, 'Email (IMAP)', 4, 1),
      { ...service(null, '10.5.0.7', '70', 995, null, 0, 0), lastSeenAt: null, portForwards: [{ ...https.portForwards[0], externalPorts: '995', clientPorts: null, dynamic: true }] },
      service('node', '10.5.0.20', '10.5.0.20', 22, 'SSH', 1, 5),
      { ...service('node', '10.5.0.202', '10.5.0.202', 443, 'HTTPS', 2, 4), lastSeenAt: new Date(Date.parse(https.lastSeenAt) + 1000).toISOString() },
    ] } });
  });
  await selectTab(page, 'Published services');
  const rows = tableRows(page);
  const mail = rows.filter({ has: page.getByRole('button', { name: 'mail (10.5.0.7, 2001:db8:9::7)', exact: true }) });
  // Sorted by the traffic of the whole host; the node's addresses stay apart
  await expect(rows).toHaveCount(3);
  await expect(rows.nth(0)).toContainText('mail');
  await expect(rows.nth(1)).toContainText('10.5.0.20');
  await expect(rows.nth(2)).toContainText('10.5.0.202');
  for (const text of ['10.5.0.7 +1', '4 services, 1 UPnP', 'Email (SMTP), Email (IMAP), TCP 995', '12+', '6 MB', '1 of 4']) await expect(mail).toContainText(text);

  await expect(page.getByText('A + after the number of visitors means at least that many')).toBeVisible();

  const open = mail.getByRole('button');
  await expect(open).toHaveAttribute('aria-expanded', 'false');
  await open.press('Enter');
  await expect(open).toHaveAttribute('aria-expanded', 'true');
  await expect(rows).toHaveCount(7);
  await expect(rows.filter({ hasText: '2001:db8:9::7' })).toContainText('TCP 993');
  // Closing a service's details leaves its host open
  const smtps = page.getByRole('button', { name: 'TCP 465', exact: true });
  await smtps.click();
  await expect(page.getByTestId('detail-panel')).toContainText('TCP 465 on mail (10.5.0.7)');
  await smtps.click();
  await expect(page.getByTestId('detail-panel')).toHaveCount(0);
  await expect(rows).toHaveCount(7);
  // The hosts and the services within them follow the same column
  const order = async (header: string, texts: string[]) => {
    await page.getByRole('columnheader', { name: header }).click();
    for (const [i, text] of texts.entries()) await expect(rows.nth(i)).toContainText(text);
  };
  await order('Service', ['TCP 22', 'mail', 'TCP 25', 'TCP 465', 'TCP 993', 'TCP 995', 'TCP 443']);
  await order('Client', ['mail', 'TCP 25', 'TCP 465', 'TCP 995', 'TCP 993', '10.5.0.20', '10.5.0.202']);
  await order('Visitors', ['mail', 'TCP 25', 'TCP 465', 'TCP 993', 'TCP 995', '10.5.0.202', '10.5.0.20']);
  await order('Last used', ['10.5.0.202', 'mail']);
  await order('Traffic', ['mail', 'TCP 25', 'TCP 465', 'TCP 993', 'TCP 995', '10.5.0.20', '10.5.0.202']);
  await mail.click();
  await expect(rows).toHaveCount(3);

  // What a filter finds is in sight; the totals are still those of the host
  await page.getByRole('searchbox', { name: 'Search services' }).fill('imap');
  await expect(rows).toHaveCount(2);
  for (const text of ['1 of 4 services', '6 MB', '1 of 4']) await expect(mail).toContainText(text);
  await expect(rows.nth(1)).toContainText('TCP 993');
  // By the name of the host, also the service that doesn't know it
  await page.getByRole('searchbox', { name: 'Search services' }).fill('mail');
  await expect(rows).toHaveCount(5);
  await expect(rows.filter({ hasText: 'TCP 995' }).last()).toContainText('10.5.0.7');
  await page.getByRole('searchbox', { name: 'Search services' }).fill('');
  await expect(rows).toHaveCount(3);
  await page.getByRole('radio', { name: 'Not marked as public' }).click();
  await expect(mail).toContainText('3 of 4 services');
  await expect(rows).toHaveCount(6);
  await expect(page.getByRole('button', { name: 'TCP 25', exact: true })).toHaveCount(0);
  // Without the filter, the host is closed again, as the user left it
  await page.getByRole('radio', { name: 'All', exact: true }).click();
  await expect(rows).toHaveCount(3);
});

test('published services: a link to a service opens its host, and a host that is alone is open', async ({ page }) => {
  await navigateTo(page, `/security?tab=services&service=${encodeURIComponent('192.168.1.110|TCP|443')}`);
  const host = page.getByRole('button', { name: 'NAS Server (192.168.1.110)', exact: true });
  await expect(host).toHaveAttribute('aria-expanded', 'true');
  await expect(page.getByRole('button', { name: 'Photo gallery, TCP 443', exact: true })).toBeVisible();
  await expect(page.getByTestId('detail-panel')).toContainText('Photo gallery, TCP 443 on NAS Server');

  await page.route('**/api/v1/ids/services?*', async route => {
    const response = await route.fetch();
    const body = await response.json();
    await route.fulfill({ response, json: { ...body, services: body.services.filter((s: { clientIp: string }) => s.clientIp === '192.168.1.110') } });
  });
  await navigateTo(page, '/security?tab=services');
  await expect(host).toHaveAttribute('aria-expanded', 'true');
  await expect(tableRows(page)).toHaveCount(5);
});

test('published services: tells the addresses of one host apart, down to their live flows', async ({ page }) => {
  // As a Kubernetes node that also answers for a load balancer address
  await page.route('**/api/v1/ids/services?*', async route => {
    const response = await route.fetch();
    const body = await response.json();
    const https = body.services.find((s: { clientIp: string; port: number }) => s.clientIp === '192.168.1.110' && s.port === 443);
    const services = [{ ...https, hostKey: '192.168.1.110' }, { ...https, clientIp: '192.168.1.202', hostKey: '192.168.1.202', portForwards: [], public: null }];
    await route.fulfill({ response, json: { ...body, services } });
  });
  await selectTab(page, 'Published services');
  const rows = tableRows(page).filter({ hasText: 'TCP 443' }).filter({ hasText: 'NAS Server' });
  await expect(rows).toHaveCount(2);
  const panel = page.getByTestId('detail-panel');
  for (const ip of ['192.168.1.202', '192.168.1.110']) {
    await rows.filter({ hasText: ip }).getByRole('button', { name: 'TCP 443' }).click();
    await expect(panel).toContainText(`TCP 443 on NAS Server (${ip})`);
  }
  // The live flows are those of the address, not of the whole host
  await panel.getByRole('link', { name: 'Show live flows' }).click();
  await expect(page).toHaveURL(/client=192\.168\.1\.110&/);
  const visitor = tableRows(page).filter({ hasText: 'dsl-24.example.net' });
  await expect(visitor).toHaveCount(1);
  await page.goto(page.url().replace('192.168.1.110', '192.168.1.202'));
  await expect(page.getByText('No matching connections')).toBeVisible();
  // The client's name in a row takes the filter by address back
  await page.goBack();
  await visitor.getByRole('button', { name: 'NAS Server' }).click();
  await expect(page).not.toHaveURL(/client=/);
});

test('published services: a shared address goes by its own name and says which client had it last', async ({ page }) => {
  await page.route('**/api/v1/ids/services?*', async route => {
    const response = await route.fetch();
    const body = await response.json();
    const https = body.services.find((s: { clientIp: string; port: number }) => s.clientIp === '192.168.1.110' && s.port === 443);
    const services = [{ ...https, hostKey: '192.168.1.110' }, { ...https, clientIp: '192.168.1.202', hostKey: '192.168.1.202', sharedName: 'Ingress' }];
    await route.fulfill({ response, json: { ...body, services } });
  });
  await selectTab(page, 'Published services');
  const row = tableRows(page).filter({ hasText: 'Ingress' });
  await expect(row).toContainText('192.168.1.202');
  await row.getByRole('button', { name: 'TCP 443' }).click();
  const panel = page.getByTestId('detail-panel');
  await expect(panel).toContainText('TCP 443 on Ingress (192.168.1.202)');
  await expect(panel).toContainText('Last client');
  await expect(panel.getByRole('link', { name: 'NAS Server' })).toBeVisible();
  // It is found by the client as well
  await page.getByRole('searchbox', { name: 'Search services' }).fill('nas server');
  await expect(tableRows(page)).toHaveCount(2);
});

test('an incident that came back shows how old its evidence is, and a large transfer can be marked as public', async ({ page }) => {
  let evidenceAge = 2 * 60 * 60 * 1000;
  let ruleId = 'inbound-transfer';
  await page.route(/\/api\/v1\/ids\/incidents\/\d+$/, async route => {
    const response = await route.fetch();
    const { incident, evidence } = await response.json();
    const time = new Date(Date.parse(incident.lastSeenAt) - evidenceAge).toISOString();
    await route.fulfill({
      response,
      json: {
        incident: { ...incident, ruleId, inbound: true, protocol: 'TCP', port: 8443, isOpen: true, servicePublic: false },
        evidence: [0, 1].map(() => ({ ...evidence[0], time })),
      },
    });
  });
  await expect(page.getByRole('columnheader', { name: 'Last seen' })).toBeVisible();
  await tableRows(page).filter({ hasText: 'Work Laptop' }).first().click();
  const panel = page.getByTestId('detail-panel');
  await expect(panel.getByRole('button', { name: 'Mark service as public' })).toBeVisible();
  await expect(panel.getByRole('columnheader', { name: 'Time' })).toBeVisible();
  // About one address of the client, so the flows are those of the address
  const flows = panel.getByRole('link', { name: 'Show live flows' });
  await expect(flows).toHaveAttribute('href', /client=192\.168\.1\.\d+&/);

  evidenceAge = 0;
  await page.reload();
  await expect(panel.getByRole('button', { name: 'Mark service as public' })).toBeVisible();
  await expect(panel.getByRole('columnheader', { name: 'Peer' })).toBeVisible();
  await expect(panel.getByRole('columnheader', { name: 'Time' })).toHaveCount(0);

  // About the client with all of its addresses
  ruleId = 'threat-intel';
  await page.reload();
  await expect(flows).toHaveAttribute('href', /client=([0-9A-F]{2}%3A){5}[0-9A-F]{2}&/);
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

for (const severity of ['warning', 'critical']) {
  test(`an address that moved to another host can be muted by itself: ${severity}`, async ({ page }) => {
    await page.route(/\/api\/v1\/ids\/incidents\/\d+$/, async route => {
      const response = await route.fetch();
      const { incident, evidence } = await response.json();
      await route.fulfill({ response, json: { incident: { ...incident, ruleId: 'arp-conflict', ruleTitle: 'ARP conflict', severity, clientIp: '192.168.1.202' }, evidence } });
    });
    let saved: { ruleIds: string[]; clients: string[] } | undefined;
    await page.route('**/api/v1/ids/suppressions', async route => {
      if (route.request().method() !== 'POST') return route.fallback();
      saved = route.request().postDataJSON();
      await route.fulfill({ status: 201, json: {} });
    });
    await tableRows(page).first().click();
    await page.getByRole('button', { name: 'Mute…' }).click();
    const mute = dialog(page, 'Mute detections');
    const address = mute.getByRole('radio', { name: '"ARP conflict" for the address 192.168.1.202' });
    // Muting that of a network device by default would hide the next takeover, too
    await expect(address).toBeChecked({ checked: severity === 'warning' });
    await address.check();
    await mute.getByRole('button', { name: 'Mute', exact: true }).click();
    await expect(mute).toHaveCount(0);
    expect(saved).toMatchObject({ ruleIds: ['arp-conflict'], clients: ['192.168.1.202'] });
  });
}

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
  const addresses = editor.getByRole('textbox', { name: 'Client addresses' });
  await expect(editor.getByText('Any client', { exact: true })).toBeVisible();
  for (const wrong of ['nas', '10.0.0', '10.0.0.300', '10.0.0.0/33', '10.0.0.9-10.0.0.5', '10.0.0.5-2001:db8::1', '2001:db8::1::2', '2001:db8::/129', '2001:db8::ff-2001:db8::1', 'AA:BB:CC:00:00:01']) {
    await addresses.fill(`10.0.0.5, ${wrong}`);
    await expect(editor.getByText(`${wrong} is not an address`)).toBeVisible();
    await expect(editor.getByRole('button', { name: 'Add mute' })).toBeDisabled();
  }
  await addresses.fill('10.0.0.5, 10.0.0.192/27, 2001:db8:9::/64, 10.0.0.50-10.0.0.69, 2001:db8:1234:5678::9-2001:db8:1234:5678::10');
  await expect(editor.getByText('Only the addresses below')).toBeVisible();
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
  await expect(row).toContainText('10.0.0.192/27');
  await row.getByRole('switch', { name: 'Disable mute' }).click();
  await expect(row.getByRole('switch', { name: 'Enable mute' })).toBeVisible();
  await row.getByRole('switch', { name: 'Enable mute' }).click();

  await row.getByRole('button', { name: 'Edit mute' }).click();
  const edit = dialog(page, 'Edit mute');
  await expect(edit.getByRole('textbox', { name: 'Client addresses' })).toHaveValue('10.0.0.5, 10.0.0.192/27, 2001:db8:9::/64, 10.0.0.50-10.0.0.69, 2001:db8:1234:5678::9-2001:db8:1234:5678::10');
  await edit.getByPlaceholder('e.g. Backup server SSH').fill(`${name} edited`);
  await edit.getByRole('button', { name: 'Save', exact: true }).click();
  const edited = tableRows(page).filter({ hasText: `${name} edited` });
  await expect(edited).toBeVisible();
  await edited.getByRole('button', { name: 'Remove mute' }).click();
  await expect(edited).toHaveCount(0);
});

test('published services: visitors, port forwards, and marking one as public with undo', async ({ page }) => {
  await selectTab(page, 'Published services');
  const row = (name: string) => tableRows(page).filter({ has: page.getByRole('button', { name, exact: true }) });
  const nas = row('NAS Server (192.168.1.110)');
  for (const text of ['192.168.1.110', '4 services', 'Mail server, Photo gallery']) await expect(nas).toContainText(text);
  await nas.click();
  const https = row('Photo gallery, TCP 443');
  for (const text of ['192.168.1.110', 'TCP 443 HTTPS', '443 → 8443', 'DE', 'FR', 'US']) await expect(https).toContainText(text);
  // Opened by UPnP, and a range that nobody used: neither has a port to mark yet, or a visitor
  await expect(row('UDP 9308')).toContainText('UPnP');
  await expect(row('Game server, TCP/UDP 27015-27030')).toContainText('Not in this time range');
  await expect(row('Game server, TCP/UDP 27015-27030').getByRole('switch')).toHaveCount(0);

  await https.getByRole('button', { name: 'TCP 443' }).click();
  const panel = page.getByTestId('detail-panel');
  for (const text of ['dsl-24.example.net', '2001:db8:77::1', 'Photo gallery', 'Main Router', 'Not marked']) await expect(panel).toContainText(text);
  await expect(panel.getByRole('link', { name: 'Show live flows' })).toHaveAttribute('href', /direction=in/);

  const search = page.getByRole('searchbox', { name: 'Search services' });
  await search.fill('game server');
  await expect(tableRows(page).filter({ hasText: 'Gaming PC' })).toBeVisible();
  await expect(https).toHaveCount(0);
  await search.fill('');
  await page.getByRole('columnheader', { name: 'Client' }).click();
  await expect(page.locator('main table').first().locator('tbody tr').first()).toContainText('Gaming PC');

  const mark = https.getByRole('switch', { name: 'TCP 443 on NAS Server (192.168.1.110) is public' });
  await mark.click();
  await expect(page.getByText('TCP 443 on NAS Server (192.168.1.110) marked as public')).toBeVisible();
  await expect(mark).toBeChecked();
  await expect(panel).toContainText(/Marked .* by/);
  await page.getByRole('radio', { name: 'Not marked as public' }).click();
  await expect(https).toHaveCount(0);
  await expect(row('UDP 9308')).toBeVisible();
  await page.getByRole('button', { name: 'Undo' }).click();
  await expect(https).toBeVisible();
  await expect(panel).toContainText('Not marked');
});

test('published services: go by their own name, else by the comment of a forward for just that port', async ({ page }) => {
  let name: string | null = null;
  let fail = true;
  await page.route('**/api/v1/ids/services?*', async route => {
    const response = await route.fetch();
    const body = await response.json();
    const https = body.services.find((s: { clientIp: string; port: number }) => s.clientIp === '192.168.1.110' && s.port === 443);
    const [forward] = https.portForwards;
    const service = (port: number, change: object) => ({ ...https, port, name: null, portForwards: [{ ...forward, externalPorts: String(port), ...change }] });
    await route.fulfill({ response, json: { ...body, services: [
      { ...service(443, {}), name },
      service(8080, { externalPorts: '8000-8999', comment: 'Everything else' }),
      service(9308, { dynamic: true, comment: 'Totally legit' }),
      { ...service(22, {}), portForwards: [] },
    ] } });
  });
  await page.route('**/api/v1/ids/services/name', async route => {
    if (fail) return route.fulfill({ status: 400, json: { error: 'Enter a name of up to 100 characters.' } });
    const saved = route.request().postDataJSON();
    expect(saved).toMatchObject({ client: '192.168.1.110', port: 443 });
    name = saved.name || null;
    await route.fulfill({ json: { changed: true } });
  });
  await selectTab(page, 'Published services');
  const service = (text: string) => page.getByRole('button', { name: text, exact: true });
  for (const text of ['Photo gallery, TCP 443', 'TCP 8080', 'TCP 9308', 'TCP 22']) await expect(service(text)).toBeVisible();

  await service('Photo gallery, TCP 443').click();
  const panel = page.getByTestId('detail-panel');
  await panel.getByRole('button', { name: 'Change name' }).click();
  const add = dialog(page, 'Change service name');
  // Nothing outside the dialog can be clicked, not even the top bar
  expect(await page.evaluate(() => !!document.elementFromPoint(innerWidth - 5, 5)?.closest('[data-modal]'))).toBe(true);
  await expect(add).toContainText('the comment of the port forward is shown: “Photo gallery”');
  const save = add.getByRole('button', { name: 'Save' });
  await expect(save).toBeDisabled();
  await add.getByRole('textbox', { name: 'Name' }).fill('Family pictures');
  await save.click();
  await expect(add).toContainText('Enter a name of up to 100 characters.');
  await expect(add.getByRole('textbox', { name: 'Name' })).toHaveValue('Family pictures');
  fail = false;
  await add.getByRole('textbox', { name: 'Name' }).press('Enter');
  await expect(add).toHaveCount(0);
  await expect(page.getByText('Service name saved')).toBeVisible();
  await expect(service('Family pictures, TCP 443')).toBeVisible();
  await expect(panel).toContainText('Family pictures, TCP 443 on NAS Server (192.168.1.110)');
  // The comment is still there, and finds it as well
  await expect(panel).toContainText('Photo gallery');
  for (const text of ['family', 'gallery']) {
    await page.getByRole('searchbox', { name: 'Search services' }).fill(text);
    await expect(service('Family pictures, TCP 443')).toBeVisible();
    await expect(service('TCP 22')).toHaveCount(0);
  }

  await panel.getByRole('button', { name: 'Change name' }).click();
  const edit = dialog(page, 'Change service name');
  await edit.getByRole('textbox', { name: 'Name' }).fill('');
  await edit.getByRole('button', { name: 'Save' }).click();
  await expect(page.getByText('Service name removed')).toBeVisible();
  await expect(service('Photo gallery, TCP 443')).toBeVisible();

  // By name, then those without one by port
  await page.getByRole('searchbox', { name: 'Search services' }).fill('');
  await page.getByRole('columnheader', { name: 'Service' }).click();
  const names = tableRows(page).getByRole('button', { name: /(TCP) \d+$/ });
  await expect(names).toHaveText(['Photo gallery', 'TCP 22', 'TCP 8080', 'TCP 9308']);
});

test('published services: only a single port can be named', async ({ page }) => {
  await selectTab(page, 'Published services');
  const panel = page.getByTestId('detail-panel');
  await page.getByRole('button', { name: 'Game server, TCP/UDP 27015-27030' }).click();
  await expect(panel).toContainText('Each can be named or marked as public once it has visitors');
  await expect(panel.getByRole('button', { name: /(Add|Change) name/ })).toHaveCount(0);
  await page.getByRole('button', { name: 'UDP 9308' }).click();
  await expect(panel.getByRole('button', { name: 'Add name' })).toBeVisible();
});

test('an incident about an exposed service can mark it as public', async ({ page, request, authHeaders }) => {
  // Another test may have acknowledged it
  const headers = await authHeaders('admin');
  const { items } = await (await request.get('/api/v1/ids/incidents?status=open&rule=port-forward', { headers })).json();
  expect(items.length).toBeGreaterThan(0);
  for (const { id } of items) expect((await request.delete(`/api/v1/ids/incidents/${id}/acknowledge`, { headers })).ok()).toBe(true);
  await navigateTo(page, '/security?status=open&rule=port-forward');
  await tableRows(page).filter({ hasText: 'TCP 443 exposed to the internet' }).first().click();
  const mark = page.getByRole('button', { name: 'Mark service as public' });
  await mark.click();
  await expect(mark).toHaveCount(0);
  await expect(page.getByTestId('detail-panel')).toContainText(/Acknowledged.*by/);
  await page.getByRole('link', { name: 'Service is marked as public' }).click();
  await expect(page.getByTestId('detail-panel')).toContainText('TCP 443 on NAS Server');
  const toggle = page.getByRole('switch', { name: 'TCP 443 on NAS Server (192.168.1.110) is public' });
  await expect(toggle).toBeChecked();
  await toggle.click();
  await expect(toggle).not.toBeChecked();
});

test('viewers see published services but cannot mark them', async ({ page, loginAsViewer }) => {
  await loginAsViewer();
  await navigateTo(page, '/security?tab=services');
  await page.getByRole('button', { name: 'NAS Server (192.168.1.110)', exact: true }).click();
  await page.getByRole('button', { name: 'Photo gallery, TCP 443', exact: true }).click();
  await expect(page.getByTestId('detail-panel')).toContainText('dsl-24.example.net');
  await expect(page.getByRole('switch')).toHaveCount(0);
  await expect(page.getByRole('button', { name: /(Add|Change) name/ })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Mark as public' })).toHaveCount(0);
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
