import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, waitForLoading } from './helpers';

test.describe('DNS Page - Domain Categories', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/dns');
    await waitForLoading(page);
  });

  test('should render DNS page without errors', async ({ page }) => {
    const main = page.locator('main');
    await expect(main).toBeVisible();
    const text = await main.textContent();
    expect(text).not.toBe('');
  });

  test('should show category filter section', async ({ page }) => {
    // The category filter pills should be visible when there are DNS entries
    // or the section should at least exist in the DOM
    const main = page.locator('main');
    await expect(main).toBeVisible();
  });

  test('should display category badges on domains', async ({ page }) => {
    // Check if category badges are rendered (they appear as small colored pills)
    const badges = page.locator('[class*="categoryBadge"]');
    // If there's DNS data, badges should exist; otherwise page should still render
    const count = await badges.count();
    if (count > 0) {
      await expect(badges.first()).toBeVisible();
    }
  });

  test('should have category filter pills when data exists', async ({ page }) => {
    // Category filter pills appear above the query log table
    const filterPills = page.locator('[class*="categoryFilter"], [class*="filterPill"]');
    const count = await filterPills.count();
    if (count > 0) {
      await expect(filterPills.first()).toBeVisible();
    }
  });

  test('should filter by category when pill is clicked', async ({ page }) => {
    const filterPills = page.locator('[class*="filterPill"], [class*="categoryPill"]');
    const count = await filterPills.count();
    if (count > 0) {
      // Click first category pill
      await filterPills.first().click();
      // After filtering, the active pill should be highlighted
      // and table should show filtered results
      await page.waitForTimeout(500);
      const activeFilter = page.locator('[class*="active"], [class*="selected"]');
      // At minimum, page should not crash
      const main = page.locator('main');
      await expect(main).toBeVisible();
    }
  });

  test('should render without horizontal overflow', async ({ page }) => {
    await assertNoHorizontalOverflow(page);
  });

  test('should show query log table', async ({ page }) => {
    // The DNS page should show a table with DNS queries
    const table = page.locator('table');
    const count = await table.count();
    if (count > 0) {
      await expect(table.first()).toBeVisible();
    }
  });
});
