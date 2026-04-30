import { test, expect, Page } from '@playwright/test';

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
  await page.waitForLoadState('networkidle');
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

/** Wait for any loading spinners to disappear */
export async function waitForLoading(page: Page) {
  // Wait a short time for spinners/loaders to appear, then wait for them to disappear
  await page.waitForTimeout(500);
  const spinners = page.locator('[class*="spinner"], [class*="loading"], [class*="Loader"]');
  if ((await spinners.count()) > 0) {
    await spinners.first().waitFor({ state: 'hidden', timeout: 10_000 }).catch(() => {});
  }
}
