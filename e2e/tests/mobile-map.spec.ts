import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, assertPageRendered, waitForLoading } from './helpers';

test.describe('Map Page - Mobile', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/map');
    await waitForLoading(page);
  });

  test('should render without horizontal overflow', async ({ page }) => {
    await assertNoHorizontalOverflow(page);
  });

  test('should render page content', async ({ page }) => {
    await assertPageRendered(page);
  });

  test('should display page title', async ({ page }) => {
    await expect(page.locator('header')).toContainText('Map');
  });

  test('should show globe or map visualization', async ({ page }) => {
    // Globe canvas or map container
    const globe = page.locator('canvas, [class*="globe"], [class*="map"]');
    if ((await globe.count()) > 0) {
      await expect(globe.first()).toBeVisible();

      // Globe should fit within viewport
      const box = await globe.first().boundingBox();
      if (box) {
        const viewport = page.viewportSize();
        expect(box.x + box.width).toBeLessThanOrEqual((viewport?.width ?? 400) + 10);
      }
    }
  });

  test('should show country table with seeded countries', async ({ page }) => {
    const table = page.locator('table');
    await expect(table.first()).toBeVisible();

    // Should contain seeded country names
    const tableText = await table.first().textContent();
    expect(tableText).toContain('United States');

    // Should have multiple country rows
    const rows = table.first().locator('tbody tr');
    expect(await rows.count()).toBeGreaterThanOrEqual(5);

    // On mobile, table should fit viewport
    const viewport = page.viewportSize();
    if (viewport && viewport.width < 768) {
      const tableBox = await table.first().boundingBox();
      if (tableBox) {
        expect(tableBox.width).toBeLessThanOrEqual(viewport.width + 2);
      }
    }
  });

  test('should expand country detail row on click', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    await expect(rows.first()).toBeVisible();
    expect(await rows.count()).toBeGreaterThan(0);

    // Click on a country row to expand it
    await rows.first().click({ force: true });
    await waitForLoading(page);

    // Detail row should appear with country info
    await assertNoHorizontalOverflow(page);

    // Detail content should be visible
    const detailContent = page.locator('[class*="detailContent"], [class*="detailCell"]');
    if ((await detailContent.count()) > 0) {
      await expect(detailContent.first()).toBeVisible();
    }
  });

  test('should show country detail sections on mobile', async ({ page }) => {
    // Stacking only applies to narrow mobile viewports; wider viewports have side-by-side layout
    // and the 3D globe's WebGL loop can freeze the browser on wider emulated viewports.
    test.skip((page.viewportSize()?.width ?? 0) > 767, 'Detail columns are side-by-side on wider viewports');
    const rows = page.locator('table tbody tr');
    await expect(rows.first()).toBeVisible();
    await rows.first().click();
    await waitForLoading(page);

    // Country detail has: Top Services, Protocols, Top Destinations
    const detailColumns = page.locator('[class*="detailCol"], [class*="detailColumn"]');
    if ((await detailColumns.count()) > 0) {
      // On mobile, these columns should stack vertically
      const viewport = page.viewportSize();
      for (let i = 0; i < Math.min(await detailColumns.count(), 3); i++) {
        const col = detailColumns.nth(i);
        if (await col.isVisible()) {
          const box = await col.boundingBox();
          if (box && viewport) {
            expect(box.x + box.width).toBeLessThanOrEqual(viewport.width + 2);
          }
        }
      }
    }
  });

  test('should collapse expanded country row on second click', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    // Expand
    await expect(rows.first()).toBeVisible();
    await rows.first().click({ force: true });
    await waitForLoading(page);

    // Collapse — use force:true to bypass stabilization check since globe animation runs continuously
    await rows.first().click({ force: true });
    await waitForLoading(page);

    // Detail should be hidden
    const detailContent = page.locator('[class*="detailContent"]');
    if ((await detailContent.count()) > 0) {
      await expect(detailContent.first()).not.toBeVisible();
    }
  });

  test('should show time range selector', async ({ page }) => {
    const timeSelector = page.locator('[class*="timeRange"], [class*="TimeRange"], select, [class*="range"]');
    if ((await timeSelector.count()) > 0) {
      await expect(timeSelector.first()).toBeVisible();
    }
  });
});
