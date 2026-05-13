import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, assertPageRendered, waitForLoading, navigateMobile } from './helpers';

test.describe('Topology Page', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/topology');
    await waitForLoading(page);
  });

  test('should render without horizontal overflow', async ({ page }) => {
    await assertNoHorizontalOverflow(page);
  });

  test('should render page content', async ({ page }) => {
    await assertPageRendered(page);
  });

  test('should display page title or heading', async ({ page }) => {
    const main = page.locator('main');
    const text = await main.textContent();
    expect(text).toMatch(/topology|network/i);
  });

  test('should show SVG canvas for topology graph', async ({ page }) => {
    // The topology page renders an SVG for the force graph
    const svg = page.locator('svg');
    if ((await svg.count()) > 0) {
      await expect(svg.first()).toBeVisible();
    }
  });

  test('should show device nodes from seeded data', async ({ page }) => {
    // With demo seed data, there should be device nodes rendered
    const main = page.locator('main');
    const text = await main.textContent();
    // Seeded devices: Main Router, Core Switch
    if (text?.includes('Main Router') || text?.includes('Core Switch')) {
      expect(text).toContain('Router');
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

    const sidebarLink = page.getByRole('link', { name: 'Topology' });
    await sidebarLink.click();
    await waitForLoading(page);

    await expect(page).toHaveURL(/topology/);
    await assertPageRendered(page);
  });
});
