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

/**
 * Clicks a Settings tab and waits until it is active. The tab lives in the URL query string, so the
 * router update is applied asynchronously and the new panel is not in the DOM right after the click.
 */
export async function clickSettingsTab(page: Page, name: string): Promise<void> {
  const tab = page.getByRole('tab', { name, exact: true });
  await tab.click();
  await expect(tab).toHaveAttribute('aria-selected', 'true');
}

/** Opens the mobile menu (if closed) and follows a navigation link. */
export async function navigateMobile(page: Page, linkName: string): Promise<void> {
  // The hamburger toggles, so it is only clicked while the menu is closed, and then the test waits
  // for the open state. A blind second click after a fixed delay closes the menu again whenever a
  // busy runner handles the first click late, leaving the links off-screen.
  const openSelector = "[class*='sidebarMobileOpen']";
  const hamburger = page.locator('header button').first();
  if ((await page.locator(openSelector).count()) === 0) {
    // Force in case the sidebar overlay is covering it
    await hamburger.click({ force: true });
    try {
      await page.waitForSelector(openSelector, { timeout: 5000 });
    } catch (e) {
      if (!isTimeout(e)) throw e;
      // The click itself was lost (not merely slow): try once more
      await hamburger.click({ force: true });
      await page.waitForSelector(openSelector);
    }
  }

  await page.getByRole('link', { name: linkName }).click();
  await waitForLoading(page);
  await page.waitForTimeout(300);
}

export async function expectNoHorizontalOverflow(page: Page): Promise<void> {
  const hasOverflow = await page.evaluate(
    () => document.documentElement.scrollWidth > document.documentElement.clientWidth,
  );
  expect(hasOverflow, 'Page has horizontal overflow').toBe(false);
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

/** Checks the first `limit` matches of a locator against the viewport width. */
export async function expectAllFitViewport(page: Page, locator: Locator, label: string, limit: number): Promise<void> {
  const count = Math.min(await locator.count(), limit);
  for (let i = 0; i < count; i++) {
    const box = await locator.nth(i).boundingBox();
    if (box && box.width > 0) await expectFitsViewport(page, locator.nth(i), `${label} ${i}`);
  }
}
