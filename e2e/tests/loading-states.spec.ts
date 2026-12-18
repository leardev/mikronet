import { test, expect, waitForContent, holdPageData, waitForPageSkeletons, expectSkeletonGaps, deviceId, type Page } from './fixtures';

// While a page loads, its skeletons sit inside the frames the loaded content uses (a table skeleton inside its
// Card, with no frame of its own) and keep the page's gaps: no two skeleton blocks touch.

/** Table skeletons are inside a Card and have no frame of their own; marks their cards for a later check. */
async function expectTableSkeletonsInCards(page: Page): Promise<number> {
  return page.evaluate(() => {
    const tables = [...document.querySelectorAll('main [class*="_skeletonTable_"]')];
    for (const t of tables) {
      const card = t.closest('[class*="_card_"]') as HTMLElement | null;
      if (!card) throw new Error('a table skeleton outside a card');
      if (getComputedStyle(t).borderTopWidth !== '0px') throw new Error('a table skeleton with its own frame');
      card.dataset.e2eSkeletonCard = '1';
    }
    return tables.length;
  });
}

for (const { name, path, table } of [
  { name: 'Connections', path: '/connections', table: true },
  { name: 'Devices', path: '/devices', table: true },
  { name: 'Clients', path: '/clients', table: true },
  { name: 'Dashboard', path: '/', table: false },
  { name: 'Traffic', path: '/traffic', table: true },
  { name: 'Settings › Alerts', path: '/settings?tab=alerts', table: true },
  { name: 'Map', path: '/map', table: true },
  { name: 'Watchdog', path: '/watchdog', table: true },
  { name: 'Reports', path: '/reports', table: true },
  { name: 'DNS', path: '/dns', table: true },
  { name: 'Security', path: '/security', table: true },
  { name: 'Device › Firewall', path: 'device:firewall', table: true },
  { name: 'Topology', path: '/topology', table: false },
  { name: 'Settings › Authentication', path: '/settings?tab=auth', table: true },
  // The device itself is still loading: the page's header, tab bar and a card
  { name: 'Device page', path: 'devicepage:', table: false },
]) {
  test(`${name}: skeletons sit in the loaded layout's frames, with gaps`, async ({ page }) => {
    const target = await resolve(page, path);
    // On a device tab the device itself loads, so the tab shows its own skeleton
    const release = await holdPageData(page, path.startsWith('device:') ? /\/api\/v1\/devices(\/[^/?]+)?(\?|$)/ : undefined);
    await page.goto(target);
    await waitForPageSkeletons(page);
    // A device tab first shows the page skeleton while the device loads; wait for the tab's own table
    if (table) await expect(page.locator('main [class*="_skeletonTable_"]').first()).toBeVisible();
    await expectSkeletonGaps(page);
    const tables = await expectTableSkeletonsInCards(page);
    if (table) expect(tables, 'table skeletons').toBeGreaterThan(0);
    // Screen readers: one "Loading…" for the page, the shapes themselves hidden
    await expect(page.locator('main [role="status"]').filter({ hasText: 'Loading…' })).toHaveCount(1);
    const shown = await page.locator('main [class*="_skeletonBlock_"]').evaluateAll(els => els.map(el => el.getAttribute('aria-hidden')));
    expect(shown.length, 'skeleton blocks').toBeGreaterThan(0);
    expect(shown.every(v => v === 'true'), 'every skeleton block is aria-hidden').toBe(true);

    release();
    await waitForContent(page);
    await expect(page.locator('main [class*="_skeletonBlock_"]')).toHaveCount(0);
    await expect(page.locator('main [role="status"][class*="_busyAnnouncer_"]')).toHaveText('');
    // The loaded table appears in the card that held its skeleton
    if (name === 'Connections' || name === 'Devices') {
      await expect(page.locator('main [data-e2e-skeleton-card] table').first()).toBeVisible();
    }
  });
}

/** A device page path ('device:<tab>' → that tab of Main Router), looked up before the API reads are held. */
async function resolve(page: Page, path: string): Promise<string> {
  if (!path.startsWith('device')) return path;
  await page.goto('/');
  const id = await deviceId(page, 'Main Router');
  return path === 'devicepage:' ? `/devices/${id}` : `/devices/${id}?tab=${path.slice('device:'.length)}`;
}

const card = (page: Page, title: string) =>
  page.locator('main [class*="_card_"]').filter({ has: page.locator('[class*="_cardHeader_"]', { hasText: new RegExp(`^${title}`) }) });

// These cards showed their "nothing here" message while their data was still loading
for (const { path, cards, empty } of [
  { path: '/dns', cards: ['Top Domains', 'Top Clients'], empty: /No (internet |local )?lookups in this time range/ },
  { path: '/security', cards: ['Incidents Over Time', 'Top Rules', 'Top Clients'], empty: /Nothing in this range/ },
]) {
  test(`${path}: its summary cards show skeletons, not "empty", while loading`, async ({ page }) => {
    const release = await holdPageData(page);
    await page.goto(path);
    await waitForPageSkeletons(page);
    for (const title of cards) {
      await expect(card(page, title).locator('[class*="_skeleton"]').first(), title).toBeVisible();
      await expect(card(page, title).getByText(empty), title).toHaveCount(0);
    }
    release();
    await waitForContent(page);
    await expect(page.locator('main [class*="_skeletonBlock_"]')).toHaveCount(0);
  });
}

test('skeletons stand still when the system asks for reduced motion', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' });
  const release = await holdPageData(page);
  await page.goto('/connections');
  await waitForPageSkeletons(page);
  const animations = await page.locator('main [class*="_skeleton_"]').evaluateAll(els => [...new Set(els.map(el => getComputedStyle(el).animationName))]);
  expect(animations).toEqual(['none']);
  release();
});
