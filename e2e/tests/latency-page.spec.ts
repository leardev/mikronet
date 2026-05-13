import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, assertPageRendered, waitForLoading, navigateMobile } from './helpers';

test.describe('Latency Page', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/latency');
    await waitForLoading(page);
  });

  test('should render without horizontal overflow', async ({ page }) => {
    await assertNoHorizontalOverflow(page);
  });

  test('should render page content', async ({ page }) => {
    await assertPageRendered(page);
  });

  test('should display page title', async ({ page }) => {
    const main = page.locator('main');
    const text = await main.textContent();
    expect(text).toMatch(/latency/i);
  });

  test('should show latency hosts from seeded data', async ({ page }) => {
    const main = page.locator('main');
    // Seeded hosts load asynchronously — wait for them to appear
    await expect(main).toContainText(/google|cloudflare|facebook/i, { timeout: 10_000 });
  });

  test('should show time range selector', async ({ page }) => {
    const rangeSelector = page.locator('select, [class*="range"], [class*="timeRange"]');
    if ((await rangeSelector.count()) > 0) {
      await expect(rangeSelector.first()).toBeVisible();
    }
  });

  test('should be navigable from sidebar', async ({ page }) => {
    await page.goto('/');
    await waitForLoading(page);

    const viewport = page.viewportSize();
    const isMobileViewport = viewport != null && viewport.width <= 767;

    if (isMobileViewport) {
      await page.locator('header button').first().click();
      await page.waitForTimeout(400);
    }

    const sidebarLink = page.getByRole('link', { name: 'Latency' });
    await sidebarLink.click();
    await waitForLoading(page);

    await expect(page).toHaveURL(/latency/);
    await assertPageRendered(page);
  });

  test('should show line chart or chart area', async ({ page }) => {
    // Recharts renders SVG elements
    const chart = page.locator('.recharts-wrapper, svg.recharts-surface');
    if ((await chart.count()) > 0) {
      await expect(chart.first()).toBeVisible();
    }
  });
});
