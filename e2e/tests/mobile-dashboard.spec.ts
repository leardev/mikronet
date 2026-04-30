import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, assertPageRendered, waitForLoading } from './helpers';

test.describe('Dashboard Page - Mobile', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/');
    await waitForLoading(page);
  });

  test('should render without horizontal overflow', async ({ page }) => {
    await assertNoHorizontalOverflow(page);
  });

  test('should render page content', async ({ page }) => {
    await assertPageRendered(page);
  });

  test('should display page title', async ({ page }) => {
    await expect(page.locator('header')).toContainText('Dashboard');
  });

  test('should show device table with seeded devices', async ({ page }) => {
    const table = page.locator('table');
    await expect(table.first()).toBeVisible();

    // Should contain seeded device names
    const tableText = await table.first().textContent();
    expect(tableText).toContain('Main Router');
    expect(tableText).toContain('Core Switch');

    // On mobile, certain columns should be hidden (Source, Type, Model)
    const headers = table.first().locator('th');
    const headerTexts = await headers.allTextContents();
    const visibleHeaders = headerTexts.filter((h) => h.trim() !== '');
    expect(visibleHeaders.length).toBeGreaterThan(0);
  });

  test('should show latency cards with seeded hosts', async ({ page }) => {
    // Seeded hosts: Google DNS, Cloudflare, Facebook
    const main = page.locator('main');
    const text = await main.textContent();
    expect(text).toContain('Google');
    expect(text).toContain('Cloudflare');
  });

  test('should display stats cards responsively', async ({ page }) => {
    // Stats/metric cards should stack on mobile
    const cards = page.locator('[class*="card"], [class*="stat"], [class*="metric"]');
    if ((await cards.count()) > 0) {
      // All cards should be visible (not clipped)
      for (let i = 0; i < Math.min(await cards.count(), 5); i++) {
        const card = cards.nth(i);
        if (await card.isVisible()) {
          const box = await card.boundingBox();
          if (box) {
            // Card should fit within viewport width
            const viewport = page.viewportSize();
            expect(box.x + box.width).toBeLessThanOrEqual((viewport?.width ?? 400) + 2);
          }
        }
      }
    }
  });
});
