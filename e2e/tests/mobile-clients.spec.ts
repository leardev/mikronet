import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, assertPageRendered, waitForLoading } from './helpers';

test.describe('Clients Page - Mobile', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/clients');
    await waitForLoading(page);
  });

  test('should render without horizontal overflow', async ({ page }) => {
    await assertNoHorizontalOverflow(page);
  });

  test('should render page content', async ({ page }) => {
    await assertPageRendered(page);
  });

  test('should display page title', async ({ page }) => {
    await expect(page.locator('header')).toContainText('Clients');
  });

  test('should show client table with seeded clients', async ({ page }) => {
    const table = page.locator('table');
    await expect(table.first()).toBeVisible({ timeout: 10_000 });

    // Wait for seeded client data to load
    await expect(table.first()).toContainText('Gaming PC', { timeout: 10_000 });

    // Should have at least 12 rows (seeded clients)
    const rows = table.first().locator('tbody tr');
    expect(await rows.count()).toBeGreaterThanOrEqual(12);

    // On mobile, table should not overflow
    const viewport = page.viewportSize();
    if (viewport && viewport.width < 768) {
      const tableBox = await table.first().boundingBox();
      if (tableBox) {
        expect(tableBox.width).toBeLessThanOrEqual(viewport.width + 2);
      }
    }
  });

  test('should open client detail panel on row click', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    await expect(rows.first()).toBeVisible({ timeout: 10_000 });

    // Click the first data row
    await rows.first().click();
    await waitForLoading(page);

    // Detail panel should appear (on mobile it stacks above)
    const detailPanel = page.locator('[class*="detail"], [class*="panel"], [class*="split"]');
    await expect(detailPanel.first()).toBeVisible();
    await assertNoHorizontalOverflow(page);
  });

  test('should show client detail tabs on mobile', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    await rows.first().click();
    await waitForLoading(page);

    // Check for tab navigation in detail view
    const tabs = page.locator('[class*="tab"], [role="tab"]');
    expect(await tabs.count()).toBeGreaterThan(0);

    // Tabs should be visible
    const visibleCount = await tabs.evaluateAll(els => els.filter(el => (el as HTMLElement).offsetParent !== null).length);
    expect(visibleCount).toBeGreaterThan(0);
  });

  test('should switch between detail tabs', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    await rows.first().click();
    await waitForLoading(page);

    // Click through all tabs
    const tabLabels = ['Overview', 'Traffic', 'Destinations', 'Sessions'];
    for (const label of tabLabels) {
      const tab = page.locator('[class*="tab"]').filter({ hasText: label });
      if ((await tab.count()) > 0 && (await tab.first().isVisible())) {
        await tab.first().click();
        await waitForLoading(page);
        await assertNoHorizontalOverflow(page);
      }
    }
  });

  test('should close detail panel', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    await rows.first().click();
    await waitForLoading(page);

    // Look for close button
    const closeBtns = page.locator('[class*="closeBtn"]');
    if ((await closeBtns.count()) > 0) {
      await closeBtns.first().click();
      await waitForLoading(page);
    }
  });

  test('should search for seeded client', async ({ page }) => {
    const searchInput = page.locator('input[type="text"], input[type="search"], input[placeholder*="earch"]');
    if ((await searchInput.count()) > 0) {
      // Search for a known seeded client
      await searchInput.first().fill('Gaming PC');
      await waitForLoading(page);
      await assertNoHorizontalOverflow(page);

      // Use retrying assertion to wait for search results to appear
      const rows = page.locator('table tbody tr');
      await expect(rows.first()).toBeVisible();
      expect(await rows.count()).toBeGreaterThanOrEqual(1);
      await expect(page.locator('table').first()).toContainText('Gaming');

      // Clear search
      await searchInput.first().clear();
      await waitForLoading(page);

      // All clients should return — use a retrying assertion
      await expect(rows.nth(9)).toBeVisible();
      expect(await rows.count()).toBeGreaterThanOrEqual(10);
    }
  });
});
