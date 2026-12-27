import { PAGES, TRAFFIC_TABS, bottomNav, expect, navigateMobile, navigateTo, sheet, test, trafficViews, expectNoHorizontalOverflow } from './fixtures';

// The four sections with a tab in the bottom bar; the rest are in the "More" sheet
const TABS = ['Home', 'Devices', 'Clients', 'Security'];
const IN_MORE = PAGES.map(([name]) => name).filter(name => !['Dashboard', 'Devices', 'Clients', 'Security', ...TRAFFIC_TABS].includes(name));

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/');
});

test('shows the bottom navigation instead of a sidebar', async ({ page }) => {
  const nav = bottomNav(page);
  await expect(nav).toBeVisible();
  for (const name of TABS) await expect(nav.getByRole('link', { name, exact: true })).toBeVisible();
  await expect(nav.getByRole('button', { name: 'More' })).toBeVisible();
  await expect(page.locator('aside')).toHaveCount(0);
  // The bar sits at the bottom of the screen
  const box = await nav.boundingBox();
  expect(box!.y + box!.height).toBeGreaterThan(page.viewportSize()!.height - 2);
});

test('the bottom bar clears the system inset without stacking its own space on it', async ({ page }) => {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Emulation.setSafeAreaInsetsOverride', { insets: { bottom: 34 } });
  const nav = bottomNav(page);
  await expect(nav).toHaveCSS('padding-bottom', '26px');
  const box = await nav.boundingBox();
  expect(box!.y + box!.height).toBeCloseTo(page.viewportSize()!.height, 0);
  // Labels stay above the system's area
  const label = await nav.getByText('Home', { exact: true }).boundingBox();
  expect(label!.y + label!.height).toBeLessThanOrEqual(page.viewportSize()!.height - 34);
});

// Chromium doesn't have the iOS bug this rule works around; this checks that the rule applies to the
// installed app and never makes the page taller than the screen.
test('installed app: the page is exactly as tall as the screen', async ({ page }) => {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Emulation.setSafeAreaInsetsOverride', { insets: { top: 59, bottom: 34 } });
  // display-mode can't be emulated here, so switch the installed-app rules on
  const switched = await page.evaluate(() => {
    const rules = [...document.styleSheets].flatMap((sheet) => [...sheet.cssRules])
      .filter((r): r is CSSMediaRule => r instanceof CSSMediaRule && r.media.mediaText.includes('display-mode: standalone'));
    for (const rule of rules) rule.media.mediaText = 'all';
    return rules.length;
  });
  expect(switched).toBeGreaterThan(0);
  const html = await page.evaluate(() => ({
    minHeight: getComputedStyle(document.documentElement).minHeight,
    height: document.documentElement.getBoundingClientRect().height,
  }));
  expect(html.minHeight).not.toBe('auto');
  expect(html.minHeight).not.toBe('0px');
  expect(html.height).toBeCloseTo(page.viewportSize()!.height, 0);
  const nav = await bottomNav(page).boundingBox();
  expect(nav!.y + nav!.height).toBeCloseTo(page.viewportSize()!.height, 0);
});

test('marks the current section', async ({ page }) => {
  await expect(bottomNav(page).getByRole('link', { name: 'Home' })).toHaveAttribute('aria-current', 'page');
  await navigateTo(page, '/topology');
  // Sections without a tab light up "More"
  await expect(bottomNav(page).getByRole('button', { name: 'More' })).toHaveClass(/bottomTabActive/);
});

test('opens and closes the More sheet', async ({ page }) => {
  await bottomNav(page).getByRole('button', { name: 'More' }).click();
  const more = sheet(page);
  await expect(more).toBeVisible();
  for (const name of IN_MORE) await expect(more.getByRole('link', { name, exact: true })).toBeVisible();
  await expect(more.getByRole('radiogroup', { name: 'Theme' })).toBeVisible();

  await more.getByRole('button', { name: 'Close' }).click();
  await expect(more).toBeHidden();
});

test('closes the More sheet on navigation', async ({ page }) => {
  await navigateMobile(page, 'Topology');
  await expect(sheet(page)).toHaveCount(0);
  await expect(page.locator('header')).toContainText('Topology');
});

test('navigates to all pages', async ({ page }) => {
  for (const [name, path] of PAGES) {
    await navigateMobile(page, name);
    await expect(page).toHaveURL(new RegExp(`${path === '/' ? '/$' : path}`));
  }
});

test('traffic pages are tabs that fit the screen', async ({ page }) => {
  await navigateTo(page, '/map');
  const views = trafficViews(page);
  await expect(views.getByRole('link')).toHaveText(['Applications', 'Connections', 'Map']);
  await expect(views.getByRole('link', { name: 'Map' })).toHaveAttribute('aria-current', 'page');
  for (const link of await views.getByRole('link').all()) {
    const box = (await link.boundingBox())!;
    expect(box.height).toBeGreaterThanOrEqual(44);
    expect(box.x + box.width).toBeLessThanOrEqual(page.viewportSize()!.width);
  }
  await bottomNav(page).getByRole('button', { name: 'More' }).click();
  await expect(sheet(page).getByRole('link', { name: 'Traffic', exact: true })).toHaveAttribute('aria-current', 'page');
});

test('search opens full screen from the top bar', async ({ page, request, authHeaders }) => {
  // The backend first records its problems 15 s after it started, longer than the search below waits for them
  const headers = await authHeaders('admin');
  await expect.poll(async () => {
    const response = await request.get('/api/v1/incidents?status=all&hours=24', { headers });
    expect(response.ok()).toBe(true);
    return response.text();
  }, { timeout: 30_000 }).toContain('BGP');
  await page.getByRole('button', { name: 'Open search' }).click();
  const palette = sheet(page, 'Search');
  await expect(palette.getByRole('combobox')).toBeFocused();
  const box = (await palette.boundingBox())!;
  expect([box.x, box.y, box.width, box.height]).toEqual([0, 0, page.viewportSize()!.width, page.viewportSize()!.height]);
  await palette.getByRole('combobox').fill('8.8.8.8');
  const option = palette.getByRole('option', { name: /Live connections/ });
  expect((await option.boundingBox())!.height).toBeGreaterThanOrEqual(44);
  // Long labels are cut off instead of widening the list
  await palette.getByRole('combobox').fill('main router');
  await expect(palette.getByRole('option', { name: /BGP/ })).toBeVisible();
  expect(await palette.getByRole('listbox').evaluate(el => el.scrollWidth <= el.clientWidth)).toBe(true);
  await palette.getByRole('button', { name: 'Close search' }).click();
  await expect(palette).toHaveCount(0);

  await page.getByRole('button', { name: 'Open search' }).click();
  await palette.getByRole('combobox').fill('8.8.8.8');
  await option.tap();
  await expect(page).toHaveURL(/\/connections\?destination=8\.8\.8\.8/);
  await expect(palette).toHaveCount(0);
  await expectNoHorizontalOverflow(page);
});

test('swiping tabs sideways does not move anything vertically', async ({ page }) => {
  await navigateTo(page, '/settings');
  const tabs = page.getByRole('tablist').first();
  const { scrollHeight, clientHeight, overflowY } = await tabs.evaluate((el) => ({
    scrollHeight: el.scrollHeight, clientHeight: el.clientHeight, overflowY: getComputedStyle(el).overflowY,
  }));
  expect(scrollHeight).toBe(clientHeight);
  expect(overflowY).toBe('hidden');

  const box = (await tabs.boundingBox())!;
  const x = box.x + box.width / 2;
  const y = box.y + box.height / 2;
  const cdp = await page.context().newCDPSession(page);
  const touch = (type: 'touchStart' | 'touchMove' | 'touchEnd', dx = 0, dy = 0) =>
    cdp.send('Input.dispatchTouchEvent', { type, touchPoints: type === 'touchEnd' ? [] : [{ x: x + dx, y: y + dy }] });
  const pull = page.locator('[class*="pullIndicator"]');

  // Sideways with a downward drift: not a pull-to-refresh
  await touch('touchStart');
  for (const step of [10, 30, 60, 90]) await touch('touchMove', -step, step / 3);
  await expect(pull).toHaveCount(0);
  expect((await tabs.boundingBox())!.y).toBe(box.y);
  await touch('touchEnd');

  // Straight down still pulls
  await touch('touchStart');
  for (const step of [10, 30, 60]) await touch('touchMove', 0, step);
  await expect(pull).toBeVisible();
  await touch('touchEnd');
});

test('page actions move into the top bar menu', async ({ page }) => {
  await navigateTo(page, '/clients');
  await expect(page.getByRole('button', { name: 'Refresh data' })).toHaveCount(0);
  await page.getByRole('button', { name: 'More actions' }).click();
  const menu = page.getByRole('menu');
  await expect(menu.getByRole('menuitem', { name: 'Refresh' })).toBeVisible();
  await expect(menu.getByRole('menuitem', { name: 'Export CSV' })).toBeVisible();
  await expect(menu.getByRole('menuitemcheckbox', { name: 'External traffic only' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(menu).toBeHidden();
});
