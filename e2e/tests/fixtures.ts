import { test as base, expect, errors, type APIRequestContext, type Locator, type Page } from '@playwright/test';

export { expect };

export type Role = 'admin' | 'viewer';
const USERS: Record<Role, string> = { admin: 'e2e-admin', viewer: 'e2e-viewer' };

type WorkerFixtures = {
  /** JWT from the backend's test-token endpoint (TEST_JWT_KEY); issued once per role and worker. */
  token: (role: Role) => Promise<string>;
};

type TestFixtures = {
  /** Authorization header for API requests as the given role. */
  authHeaders: (role: Role) => Promise<Record<string, string>>;
  /** Swaps the signed-in admin for a viewer and reloads the page. */
  loginAsViewer: () => Promise<void>;
};

async function fetchToken(api: APIRequestContext, role: Role): Promise<string> {
  const maxAttempts = 3;
  for (let attempt = 1; ; attempt++) {
    try {
      const response = await api.post('/api/v1/auth/test-token', { data: { username: USERS[role], role } });
      if (!response.ok()) throw new Error(`test-token returned HTTP ${response.status()}: ${await response.text()}`);
      const { token } = await response.json();
      if (typeof token !== 'string') throw new Error("test-token response had no 'token' field");
      return token;
    } catch (e) {
      if (attempt >= maxAttempts) throw e;
      await new Promise((r) => setTimeout(r, 2000 * attempt));
    }
  }
}

export const test = base.extend<TestFixtures, WorkerFixtures>({
  token: [
    async ({ playwright }, use, workerInfo) => {
      const api = await playwright.request.newContext({ baseURL: workerInfo.project.use.baseURL });
      const cache = new Map<Role, Promise<string>>();
      await use((role) => {
        let token = cache.get(role);
        if (!token) {
          token = fetchToken(api, role);
          cache.set(role, token);
        }
        return token;
      });
      await api.dispose();
    },
    { scope: 'worker' },
  ],

  // Every test starts signed in as admin on the dashboard. The token is seeded before the app's
  // scripts run, so the first load is already authenticated; a token set later (loginAsViewer) is kept.
  page: async ({ page, token }, use) => {
    const adminToken = await token('admin');
    await page.addInitScript((t) => {
      if (!localStorage.getItem('test_jwt_token')) localStorage.setItem('test_jwt_token', t);
    }, adminToken);
    await page.goto('/');
    await use(page);
  },

  authHeaders: async ({ token }, use) => {
    await use(async (role) => ({ Authorization: `Bearer ${await token(role)}` }));
  },

  loginAsViewer: async ({ page, token }, use) => {
    await use(async () => {
      const viewerToken = await token('viewer');
      await page.evaluate((t) => localStorage.setItem('test_jwt_token', t), viewerToken);
      await page.reload();
    });
  },
});

function isTimeout(e: unknown): boolean {
  return e instanceof errors.TimeoutError;
}

/**
 * Waits for spinners/skeletons to disappear. A timeout is ignored: some pages keep a loading
 * indicator (e.g. Devices with no real device reachable).
 */
export async function waitForLoading(page: Page, timeout = 10_000): Promise<void> {
  try {
    await page.waitForFunction(
      () => {
        const spinners = document.querySelectorAll('[class*="spinner"], [class*="skeleton"], [class*="loading"]');
        return spinners.length === 0 || [...spinners].every((el) => getComputedStyle(el).display === 'none');
      },
      undefined,
      { timeout },
    );
  } catch (e) {
    if (!isTimeout(e)) throw e;
  }
}

export async function navigateTo(page: Page, path: string): Promise<void> {
  await page.goto(path);
  await waitForLoading(page);
}

/** Waits for the network to settle (polling pages may never get there), then for loading indicators. */
export async function waitForContent(page: Page): Promise<void> {
  try {
    await page.waitForLoadState('networkidle', { timeout: 8000 });
  } catch (e) {
    if (!isTimeout(e)) throw e;
  }
  await waitForLoading(page, 5000);
}

/** A tab by its exact accessible name. */
export function getTab(page: Page, name: string): Locator {
  return page.getByRole('tab', { name, exact: true });
}

/**
 * Clicks a tab and waits until it is active. Tabs live in the URL query string, so the router update
 * is applied asynchronously and the new panel is not in the DOM right after the click.
 */
export async function selectTab(page: Page, name: string): Promise<void> {
  const tab = getTab(page, name);
  await tab.click();
  await expect(tab).toHaveAttribute('aria-selected', 'true');
}

/** Opens the Settings page on a tab. */
export async function openSettingsTab(page: Page, name: string): Promise<void> {
  await navigateTo(page, '/settings');
  await selectTab(page, name);
}

/** The demo data has a UniFi console. For tests that add one: the page sees none. */
export async function withoutUnifiConsole(page: Page) {
  await page.route('**/api/v1/unifi/config', route => (route.request().method() === 'GET' ? route.fulfill({ status: 204 }) : route.fallback()));
}

/** Body rows of the tables in the page content. */
export function tableRows(page: Page): Locator {
  return page.locator('main table tbody tr');
}

/** Items of a mobile list (the phone layout's stand-in for a table), by the list's accessible name. */
export function listRows(page: Page, list: string): Locator {
  return page.locator('main').getByRole('list', { name: list, exact: true }).getByRole('listitem');
}

/** The tappable part of a mobile list item. */
export function rowButton(row: Locator): Locator {
  return row.getByRole('button').first();
}

/** The full-screen detail sheet (mobile), or a bottom sheet, by its title. */
export function sheet(page: Page, title?: string | RegExp): Locator {
  return title === undefined
    ? page.locator("[role='dialog'][aria-modal='true']")
    : page.getByRole('dialog', { name: title });
}

/** The mobile bottom navigation bar. */
export function bottomNav(page: Page): Locator {
  return page.getByRole('navigation', { name: 'Sections' });
}

/** Bottom-bar labels that differ from the section names */
const BOTTOM_TAB_LABELS: Record<string, string> = { Dashboard: 'Home' };

/**
 * Follows a section link on mobile: from the bottom bar when the section has a tab there, otherwise
 * from the "More" sheet.
 */
export async function navigateMobile(page: Page, linkName: string): Promise<void> {
  if (TRAFFIC_TABS.includes(linkName)) {
    await navigateMobile(page, 'Traffic');
    await trafficViews(page).getByRole('link', { name: linkName, exact: true }).click();
    await waitForLoading(page);
    return;
  }
  // The bar starts without the sections that can be turned off, or without any before sign-in. Clients is one
  // that belongs in it, so once it shows, every section is in its place.
  await expect(bottomNav(page).getByRole('link', { name: 'Clients', exact: true })).toBeVisible({ timeout: 15_000 });
  const tab = bottomNav(page).getByRole('link', { name: BOTTOM_TAB_LABELS[linkName] ?? linkName, exact: true });
  if ((await tab.count()) > 0) {
    await tab.click();
  } else {
    const more = page.getByRole('dialog').getByRole('link', { name: linkName, exact: true });
    if ((await more.count()) === 0) await bottomNav(page).getByRole('button', { name: 'More' }).click();
    await more.click();
    await expect(more).toBeHidden();
  }
  await waitForLoading(page);
}

/**
 * Nothing can be scrolled sideways: not the document, and not the page content or an open sheet, which
 * scroll on their own (the document is clipped, so it never overflows because of them).
 */
export async function expectNoHorizontalOverflow(page: Page): Promise<void> {
  const overflowing = await page.evaluate(() =>
    [document.documentElement, ...document.querySelectorAll('main, [class*="fullScreenBody"], [class*="bottomBody"]')]
      .filter((el) => el.scrollWidth > el.clientWidth)
      .map((el) => `${el.tagName.toLowerCase()} (${el.scrollWidth}px in ${el.clientWidth}px)`),
  );
  expect(overflowing, 'Page has horizontal overflow').toEqual([]);
}

export async function expectPageRendered(page: Page): Promise<void> {
  const main = page.locator('main');
  await expect(main).toBeVisible();
  const text = await main.textContent();
  expect(text?.trim(), 'Main element has no text content').toBeTruthy();
}

/** Asserts that the element (if it has a box) is no wider than the viewport plus `tolerance` px. */
export async function expectFitsViewport(page: Page, locator: Locator, label: string, tolerance = 0): Promise<void> {
  const box = await locator.boundingBox();
  if (!box) return;
  const viewport = page.viewportSize()!;
  expect(box.width, `${label} width ${box.width} exceeds viewport ${viewport.width}`).toBeLessThanOrEqual(
    viewport.width + tolerance,
  );
}

/**
 * Asserts the open desktop detail panel (DetailPanel) after scrolling the page to the end of the
 * list beside it and the panel's body to its end: the panel is stuck `--sticky-top` below the top
 * bar, ends inside the window, and only its body scrolled, so the header with Close stays in view.
 * Call with a window short enough for the panel's content to overflow.
 */
export async function expectStickyDetailPanel(page: Page): Promise<void> {
  const close = page.getByRole('button', { name: 'Close', exact: true });
  await expect(close).toBeVisible();
  const box = await page.locator('main').evaluate(main => {
    const panel = main.querySelector('[data-testid="detail-panel"]')!;
    // Scroll until the end of the list row is in view: the panel sticks only inside its row
    const row = panel.parentElement!.getBoundingClientRect();
    const pad = parseFloat(getComputedStyle(main).paddingBottom);
    main.scrollBy(0, row.bottom - (main.getBoundingClientRect().bottom - pad));
    // Card renders its header first and its body last
    const body = panel.lastElementChild as HTMLElement;
    body.scrollTo(0, body.scrollHeight);
    const m = main.getBoundingClientRect();
    const p = panel.getBoundingClientRect();
    const stickyTop = parseFloat(getComputedStyle(panel).top);
    return { top: p.top - m.top, stickyTop, below: m.bottom - p.bottom, bodyScrolled: body.scrollTop > 0 };
  });
  expect(Math.abs(box.top - box.stickyTop), `panel top ${box.top}, sticky top ${box.stickyTop}`).toBeLessThanOrEqual(1);
  expect(box.below).toBeGreaterThanOrEqual(0);
  expect(box.bodyScrolled).toBe(true);
  await expect(close).toBeInViewport();
}

/** Checks the first `limit` matches of a locator against the viewport width. */
export async function expectAllFitViewport(page: Page, locator: Locator, label: string, limit: number): Promise<void> {
  const count = Math.min(await locator.count(), limit);
  for (let i = 0; i < count; i++) {
    const box = await locator.nth(i).boundingBox();
    if (box && box.width > 0) await expectFitsViewport(page, locator.nth(i), `${label} ${i}`);
  }
}

// ── Interaction helpers shared by the page specs ──

/** Clicks the time-range presets (all of them by default) and the custom range, checking that each becomes the active one. */
export async function exerciseTimeRange(
  page: Page,
  scope: Locator = page.locator('main'),
  presets: string[] = ['10m', '1h', '3h', '6h', '1w', '1d'],
): Promise<void> {
  for (const label of presets) {
    const button = scope.getByRole('button', { name: label, exact: true }).first();
    await button.click();
    await expect(button).toHaveClass(/active/);
  }
  const custom = scope.getByRole('button', { name: 'Custom range' }).first();
  await custom.click();
  await expect(page.getByText('From', { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Apply', exact: true }).click();
  await expect(custom).toHaveClass(/active/);
  // Back to the default so later steps see the usual data
  await scope.getByRole('button', { name: '1d', exact: true }).first().click();
}

/** The `d` of the sort chevron in a column header, or null while the column is not sorted. */
async function sortIcon(header: Locator): Promise<string | null> {
  const path = header.locator('svg path').first();
  return (await path.count()) ? path.getAttribute('d') : null;
}

/** Clicks each sortable header twice: the column becomes sorted and the direction flips. */
export async function expectSortableColumns(table: Locator, headers: string[]): Promise<void> {
  for (const name of headers) {
    const header = table.getByRole('columnheader', { name, exact: true });
    await header.click();
    await expect.poll(() => sortIcon(header), { message: `${name} shows a sort direction` }).not.toBeNull();
    const first = await sortIcon(header);
    await header.click();
    await expect.poll(() => sortIcon(header), { message: `${name} flips its sort direction` }).not.toBe(first);
  }
}

/** Text of the given column (0-based) in every body row. */
export async function columnTexts(table: Locator, index: number): Promise<string[]> {
  return table.locator('tbody tr').evaluateAll(
    (rows, i) => rows.map(r => (r.children[i] as HTMLElement | undefined)?.innerText.trim() ?? ''),
    index,
  );
}

/** Opens a filter dropdown (FilterCombobox / ColumnPicker) by its button label. */
export async function openDropdown(page: Page, label: string): Promise<Locator> {
  await page.getByRole('button', { name: label, exact: true }).first().click();
  const panel = page.locator('[class*="_panel_"]').filter({ has: page.locator('[class*="_panelTitle_"]') }).last();
  await expect(panel).toBeVisible();
  return panel;
}

export function dialog(page: Page, name: string): Locator {
  return page.getByRole('dialog', { name });
}

/** Resolves when the app requests the API path (prefix match, ignoring the query string). */
export function apiRequest(page: Page, path: string, method = 'GET') {
  return page.waitForRequest(r => r.method() === method && new URL(r.url()).pathname.startsWith(path), { timeout: 10_000 });
}

/** Clicks and waits for the file download it starts. */
export async function expectDownload(page: Page, trigger: Locator, filename: RegExp): Promise<void> {
  const [download] = await Promise.all([page.waitForEvent('download'), trigger.click()]);
  expect(download.suggestedFilename()).toMatch(filename);
}

/** A name that differs per run, for rows tests create on the shared backend. */
export function unique(prefix: string): string {
  return `${prefix} ${Date.now().toString(36)}${Math.random().toString(36).slice(2, 5)}`;
}

/** Pages that are tabs of the Traffic section instead of having their own menu entry. */
export const TRAFFIC_TABS = ['Connections', 'Map'];

/** The tabs of the Traffic section. */
export function trafficViews(page: Page): Locator {
  return page.getByRole('navigation', { name: 'Traffic views' });
}

/** Every page: those in the menu and the tabs of the Traffic section. */
export const PAGES: [name: string, path: string][] = [
  ['Dashboard', '/'],
  ['Devices', '/devices'],
  ['Clients', '/clients'],
  ['Traffic', '/traffic'],
  ['Connections', '/connections'],
  ['Problems', '/problems'],
  ['Security', '/security'],
  ['Map', '/map'],
  ['Topology', '/topology'],
  ['DNS', '/dns'],
  ['Watchdog', '/watchdog'],
  ['Logs', '/logs'],
  ['Reports', '/reports'],
  ['Settings', '/settings'],
];

/** The id of a device by name (the device pages have dynamic URLs). */
export async function deviceId(page: Page, name: string): Promise<string> {
  return page.evaluate(async (n) => {
    const res = await fetch('/api/v1/devices', { headers: { Authorization: `Bearer ${localStorage.getItem('test_jwt_token')}` } });
    const list: { id: string; name: string }[] = await res.json();
    const d = list.find(x => x.name === n);
    if (!d) throw new Error(`no device named ${n}`);
    return d.id;
  }, name);
}

/** Opens a device page (optionally a tab with more query parameters) and waits for it. */
export async function openDevice(page: Page, name: string, query = ''): Promise<string> {
  const id = await deviceId(page, name);
  await navigateTo(page, `/devices/${id}${query ? `?${query}` : ''}`);
  await expect(page.locator('main h1')).toHaveText(name);
  return id;
}

/* ── Loading states ── */

/** API calls the app shell needs to show a page at all; everything else is the page's own data. */
const SHELL_API = /\/api\/v1\/(auth\/|settings\/branding|modules|events|dashboard\/layout)/;

/** Holds the page's API reads (except `pass`) until the returned function is called, so the loading state stays on screen. */
export async function holdPageData(page: Page, pass?: RegExp): Promise<() => void> {
  let release!: () => void;
  const gate = new Promise<void>(r => { release = r; });
  await page.route(/\/api\/v1\//, async route => {
    const url = route.request().url();
    if (route.request().method() !== 'GET' || SHELL_API.test(url) || pass?.test(url)) return route.fallback();
    await gate;
    await route.fallback().catch(() => {});
  });
  return release;
}

/** Waits for the page's own skeletons (past the sign-in check and the code-loading placeholder). */
export async function waitForPageSkeletons(page: Page): Promise<void> {
  await page.waitForFunction(
    () => document.querySelectorAll('nav a[href]').length > 0
      && !document.querySelector('[class*="_skeletonPage_"]')
      && !!document.querySelector('main [class*="_skeletonBlock_"]'),
  );
}

/** Every pair of skeleton blocks and skeleton stat cards on screen is at least `min` px apart. */
export async function expectSkeletonGaps(page: Page, min = 8): Promise<void> {
  const touching = await page.evaluate((min) => {
    const els = [...document.querySelectorAll('main [class*="_skeletonBlock_"], main [class*="_skeletonStatCard_"]')]
      .filter(el => (el as HTMLElement).offsetParent !== null);
    const bad: string[] = [];
    for (let i = 0; i < els.length; i++) {
      for (let j = i + 1; j < els.length; j++) {
        const a = els[i], b = els[j];
        if (a.contains(b) || b.contains(a)) continue;
        const r = a.getBoundingClientRect(), s = b.getBoundingClientRect();
        const dx = Math.max(s.left - r.right, r.left - s.right);
        const dy = Math.max(s.top - r.bottom, r.top - s.bottom);
        if (Math.max(dx, dy) < min) bad.push(`${Math.round(Math.max(dx, dy))}px between blocks ${i} and ${j}`);
      }
    }
    return bad;
  }, min);
  expect(touching, 'skeleton blocks closer than the page gap').toEqual([]);
}
