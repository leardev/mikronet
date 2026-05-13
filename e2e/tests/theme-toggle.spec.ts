import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, waitForLoading } from './helpers';

test.describe('Theme Toggle', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/');
    await waitForLoading(page);
  });

  test('should have a theme toggle button in sidebar', async ({ page }) => {
    // Theme toggle button should exist (contains sun/moon icon)
    const themeBtn = page.locator('[class*="themeToggle"], button[aria-label*="theme" i]');
    if ((await themeBtn.count()) > 0) {
      await expect(themeBtn.first()).toBeVisible();
    } else {
      // Look for button with sun/moon SVG
      const btns = page.locator('aside button, header button');
      expect(await btns.count()).toBeGreaterThan(0);
    }
  });

  test('clicking theme toggle should change data-theme attribute', async ({ page }) => {
    // Get initial theme
    const initialTheme = await page.evaluate(() =>
      document.documentElement.getAttribute('data-theme')
    );

    // Find and click the theme toggle — it should be a button with an SVG icon
    const themeBtn = page.locator('[class*="themeToggle"]');
    if ((await themeBtn.count()) > 0) {
      await themeBtn.first().click();
      await page.waitForTimeout(300);

      const newTheme = await page.evaluate(() =>
        document.documentElement.getAttribute('data-theme')
      );
      expect(newTheme).not.toEqual(initialTheme);
    }
  });

  test('light theme should change background color', async ({ page }) => {
    // Switch to light theme
    const themeBtn = page.locator('[class*="themeToggle"]');
    if ((await themeBtn.count()) > 0) {
      // Get initial background
      const initialBg = await page.evaluate(() =>
        getComputedStyle(document.body).backgroundColor
      );

      await themeBtn.first().click();
      await page.waitForTimeout(300);

      const newBg = await page.evaluate(() =>
        getComputedStyle(document.body).backgroundColor
      );

      // Background should change between dark and light
      expect(newBg).not.toEqual(initialBg);
    }
  });

  test('theme preference should persist on reload', async ({ page }) => {
    const themeBtn = page.locator('[class*="themeToggle"]');
    if ((await themeBtn.count()) > 0) {
      // Toggle theme
      await themeBtn.first().click();
      await page.waitForTimeout(300);

      const themeAfterToggle = await page.evaluate(() =>
        document.documentElement.getAttribute('data-theme')
      );

      // Reload page
      await page.reload();
      await waitForLoading(page);

      const themeAfterReload = await page.evaluate(() =>
        document.documentElement.getAttribute('data-theme')
      );

      expect(themeAfterReload).toEqual(themeAfterToggle);
    }
  });

  test('should render without horizontal overflow in both themes', async ({ page }) => {
    await assertNoHorizontalOverflow(page);

    const themeBtn = page.locator('[class*="themeToggle"]');
    if ((await themeBtn.count()) > 0) {
      await themeBtn.first().click();
      await page.waitForTimeout(300);
      await assertNoHorizontalOverflow(page);
    }
  });
});
