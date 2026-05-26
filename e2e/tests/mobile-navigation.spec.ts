import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, assertPageRendered, waitForLoading } from './helpers';

test.describe('Mobile Navigation', () => {
  test.beforeEach(async ({ page }) => {
    // Hamburger menu only appears below the 767px mobile breakpoint
    test.skip((page.viewportSize()?.width ?? 0) > 767, 'Hamburger menu not available on wider viewports');
  });

  test('should show hamburger menu on mobile', async ({ page }) => {
    await page.goto('/');
    await waitForLoading(page);

    // Sidebar should not be visible by default on mobile
    const sidebar = page.locator('aside');
    await expect(sidebar).not.toHaveClass(/sidebarMobileOpen/);

    // Hamburger button should be visible
    const menuBtn = page.locator('header button').first();
    await expect(menuBtn).toBeVisible();
  });

  test('should open and close mobile menu', async ({ page }) => {
    await page.goto('/');
    await waitForLoading(page);

    const menuBtn = page.locator('header button').first();

    // Open menu
    await menuBtn.click();
    const sidebar = page.locator('aside');
    await expect(sidebar).toHaveClass(/sidebarMobileOpen/);

    // Verify nav links are visible
    await expect(page.getByRole('link', { name: 'Dashboard' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Clients' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Traffic' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Map' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Topology' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'DNS' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Logs' })).toBeVisible();
    await expect(page.getByRole('link', { name: 'Settings' })).toBeVisible();

    // Close menu via overlay (click right side, outside the 260px sidebar)
    const overlay = page.locator('[class*="overlay"]');
    const viewport = page.viewportSize()!;
    await overlay.click({ position: { x: viewport.width - 30, y: viewport.height / 2 } });
    await expect(sidebar).not.toHaveClass(/sidebarMobileOpen/);
  });

  test('should close menu on navigation', async ({ page }) => {
    await page.goto('/');
    await waitForLoading(page);

    const menuBtn = page.locator('header button').first();
    await menuBtn.click();

    // Navigate to Clients
    await page.getByRole('link', { name: 'Clients' }).click();
    await waitForLoading(page);

    // Sidebar should close after navigation
    const sidebar = page.locator('aside');
    await expect(sidebar).not.toHaveClass(/sidebarMobileOpen/);

    // Should display Clients breadcrumb
    await expect(page.locator('header')).toContainText('Clients');
  });

  test('should navigate to all pages via mobile menu', async ({ page }) => {
    const pages = [
      { name: 'Dashboard', url: '/' },
      { name: 'Clients', url: '/clients' },
      { name: 'Traffic', url: '/traffic' },
      { name: 'Map', url: '/map' },
      { name: 'Settings', url: '/settings' },
    ];

    for (const p of pages) {
      await page.goto('/');
      await waitForLoading(page);

      const menuBtn = page.locator('header button').first();
      await menuBtn.click();
      await page.getByRole('link', { name: p.name }).click();
      await waitForLoading(page);

      expect(page.url()).toContain(p.url === '/' ? '' : p.url);
      await expect(page.locator('header')).toContainText(p.name);
    }
  });
});
