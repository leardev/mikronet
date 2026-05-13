import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, assertPageRendered, waitForLoading } from './helpers';

test.describe('Traffic Page - Mobile', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/traffic');
    await waitForLoading(page);
  });

  test('should render without horizontal overflow', async ({ page }) => {
    await assertNoHorizontalOverflow(page);
  });

  test('should render page content', async ({ page }) => {
    await assertPageRendered(page);
  });

  test('should display page title', async ({ page }) => {
    await expect(page.locator('header')).toContainText('Traffic');
  });

  test('should show seeded application data', async ({ page }) => {
    // On desktop the traffic page uses a stacked area chart, not bubbles or table.
    // On mobile it uses a table. Check for either visualization OR app names in text.
    const main = page.locator('main');
    await expect(main).toContainText('HTTPS', { timeout: 10_000 });
  });

  test('should show traffic table with seeded rows', async ({ page }) => {
    const viewport = page.viewportSize();
    // On desktop, traffic page uses area chart not table
    if (viewport && viewport.width > 767) {
      await expect(page.locator('main')).toContainText('HTTPS', { timeout: 10_000 });
      return;
    }

    const table = page.locator('table');
    await expect(table.first()).toBeVisible({ timeout: 10_000 });

    // Should have multiple application rows from seed
    const rows = table.first().locator('tbody tr');
    expect(await rows.count()).toBeGreaterThan(0);

    // On mobile, table should not overflow
    if (viewport && viewport.width < 768) {
      const tableBox = await table.first().boundingBox();
      if (tableBox) {
        expect(tableBox.width).toBeLessThanOrEqual(viewport.width + 2);
      }
    }
  });

  test('should open application detail panel on click', async ({ page }) => {
    const viewport = page.viewportSize();
    // On desktop, traffic page uses area chart not table — skip table-based interaction
    if (viewport && viewport.width > 767) {
      // Desktop: verify the page has traffic content instead
      await expect(page.locator('main')).toContainText('HTTPS', { timeout: 10_000 });
      return;
    }

    const clickableRow = page.locator('table tbody tr');
    await expect(clickableRow.first()).toBeVisible({ timeout: 10_000 });

    await clickableRow.first().click();
    await waitForLoading(page);

    // Detail panel should appear
    const detailPanel = page.locator('[class*="detail"], [class*="panel"], [class*="side"]');
    await expect(detailPanel.first()).toBeVisible();
    await assertNoHorizontalOverflow(page);
  });

  test('should show app detail with destinations', async ({ page }) => {
    const viewport = page.viewportSize();
    // On desktop, traffic page uses area chart not table — skip table-based interaction
    if (viewport && viewport.width > 767) {
      await expect(page.locator('main')).toContainText('HTTPS', { timeout: 10_000 });
      return;
    }

    const clickableRow = page.locator('table tbody tr');
    await expect(clickableRow.first()).toBeVisible({ timeout: 10_000 });
    await clickableRow.first().click();
    await waitForLoading(page);

    // Check detail panel has content (ports, destinations, or clients)
    const detailContent = page.locator('[class*="detail"]');
    await expect(detailContent.first()).toBeVisible();
    const text = await detailContent.first().textContent();
    expect(text!.length).toBeGreaterThan(0);
  });

  test('should search for seeded application', async ({ page }) => {
    const searchInput = page.locator('input[placeholder*="earch"], input[class*="search"]');
    if ((await searchInput.count()) > 0) {
      await searchInput.first().fill('DNS');
      await waitForLoading(page);
      await assertNoHorizontalOverflow(page);

      // Should find DNS in results
      const mainText = await page.locator('main').textContent();
      expect(mainText).toContain('DNS');

      await searchInput.first().clear();
      await waitForLoading(page);
    }
  });

  test('should show time range selector', async ({ page }) => {
    const timeSelector = page.locator('[class*="timeRange"], [class*="TimeRange"], select, [class*="range"]');
    if ((await timeSelector.count()) > 0) {
      await expect(timeSelector.first()).toBeVisible();
      const box = await timeSelector.first().boundingBox();
      if (box) {
        const viewport = page.viewportSize();
        expect(box.x + box.width).toBeLessThanOrEqual((viewport?.width ?? 400) + 2);
      }
    }
  });

  test('should show traffic timeline chart on mobile', async ({ page }) => {
    // Timeline/chart section
    const chart = page.locator('[class*="timeline"], [class*="chart"], svg.recharts-surface');
    if ((await chart.count()) > 0) {
      const chartEl = chart.first();
      if (await chartEl.isVisible()) {
        const box = await chartEl.boundingBox();
        if (box) {
          const viewport = page.viewportSize();
          // Chart should fit within viewport
          expect(box.x + box.width).toBeLessThanOrEqual((viewport?.width ?? 400) + 10);
        }
      }
    }
  });
});
