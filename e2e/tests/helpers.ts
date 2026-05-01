import { expect, Page } from '@playwright/test';

/**
 * Shared helpers for mobile E2E tests.
 */

/** Open the mobile hamburger menu and navigate to a page */
export async function navigateMobile(page: Page, label: string) {
  // Open mobile menu
  const menuBtn = page.locator('button').filter({ has: page.locator('svg') }).first();
  // The menu button is the first button in the topbar
  const topbarBtn = page.locator('header button').first();
  await topbarBtn.click();

  // Click nav item
  await page.getByRole('link', { name: label }).click();

  // Wait for navigation to settle
  await page.waitForLoadState('domcontentloaded');
}

/** Assert no horizontal overflow on mobile */
export async function assertNoHorizontalOverflow(page: Page) {
  const overflow = await page.evaluate(() => {
    return document.documentElement.scrollWidth > document.documentElement.clientWidth;
  });
  expect(overflow).toBe(false);
}

/** Assert the page rendered without crashing (no error boundaries / blank screens) */
export async function assertPageRendered(page: Page) {
  // The main content area should have some content
  const main = page.locator('main');
  await expect(main).toBeVisible();
  // Should not show an empty page
  const content = await main.textContent();
  // Even with no data, there should be some UI structure (headings, labels, etc.)
  expect(content).not.toBe('');
}

/** Ensure the page is authenticated before proceeding. If the login prompt appears,
 *  inject a test JWT token and reload. */
async function ensureAuthenticated(page: Page) {
  const loginPrompt = page.locator('text=Sign in to access the network dashboard');

  // Wait for DOM to be ready so auth hook has read localStorage
  await page.waitForLoadState('domcontentloaded').catch(() => {});

  // Check if the login prompt is visible (auth resolved to unauthenticated)
  const visible = await loginPrompt.isVisible().catch(() => false);
  if (!visible) return;

  // Login prompt appeared — inject token directly
  const baseURL = page.url().split('/').slice(0, 3).join('/');
  const res = await page.request.post(`${baseURL}/api/v1/auth/test-token`, {
    data: { username: 'e2e-admin', role: 'admin' },
  });
  if (res.ok()) {
    const { token } = await res.json();
    await page.evaluate((t) => {
      localStorage.setItem('test_jwt_token', t);
    }, token);
    await page.reload();
    await page.waitForLoadState('domcontentloaded').catch(() => {});
  }
}

/** Wait for any loading spinners or skeleton loaders to disappear and ensure auth is complete */
export async function waitForLoading(page: Page) {
  // Ensure we're authenticated (handles storageState race conditions)
  await ensureAuthenticated(page);
  // Wait for spinners/loaders to disappear (passes immediately if none exist)
  await expect(page.locator('[class*="spinner"], [class*="loading"], [class*="Loader"]')).toHaveCount(0);
  // Wait for React Query skeleton loaders to disappear
  await expect(page.locator('[class*="skeleton"]')).toHaveCount(0);
}
