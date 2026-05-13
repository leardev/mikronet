import { test, expect, Page } from '@playwright/test';
import { assertNoHorizontalOverflow, waitForLoading } from './helpers';

/** Click the theme toggle button — opens mobile sidebar if needed */
async function clickThemeToggle(page: Page) {
  const viewport = page.viewportSize();
  const isMobileViewport = viewport != null && viewport.width <= 767;

  if (isMobileViewport) {
    await page.locator('header button').first().click();
    await page.waitForTimeout(400); // sidebar animation
  }
  const themeBtn = page.getByRole('button', { name: /light mode|dark mode/i });
  await expect(themeBtn).toBeVisible({ timeout: 5_000 });
  await themeBtn.click();
  await page.waitForTimeout(300);
}

test.describe('Theme Toggle', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/');
    await waitForLoading(page);
  });

  test('should have a theme toggle button', async ({ page }) => {
    const viewport = page.viewportSize();
    const isMobileViewport = viewport != null && viewport.width <= 767;

    if (isMobileViewport) {
      await page.locator('header button').first().click();
      await page.waitForTimeout(400);
    }
    const themeBtn = page.getByRole('button', { name: /light mode|dark mode/i });
    await expect(themeBtn).toBeVisible({ timeout: 5_000 });
  });

  test('clicking theme toggle should change data-theme attribute', async ({ page }) => {
    const initialTheme = await page.evaluate(() =>
      document.documentElement.getAttribute('data-theme')
    );

    await clickThemeToggle(page);

    const newTheme = await page.evaluate(() =>
      document.documentElement.getAttribute('data-theme')
    );
    expect(newTheme).not.toEqual(initialTheme);
  });

  test('light theme should change background color', async ({ page }) => {
    const initialBg = await page.evaluate(() =>
      getComputedStyle(document.body).backgroundColor
    );

    await clickThemeToggle(page);

    const newBg = await page.evaluate(() =>
      getComputedStyle(document.body).backgroundColor
    );
    expect(newBg).not.toEqual(initialBg);
  });

  test('theme preference should persist on reload', async ({ page }) => {
    await clickThemeToggle(page);

    const themeAfterToggle = await page.evaluate(() =>
      document.documentElement.getAttribute('data-theme')
    );

    await page.reload();
    await waitForLoading(page);

    const themeAfterReload = await page.evaluate(() =>
      document.documentElement.getAttribute('data-theme')
    );
    expect(themeAfterReload).toEqual(themeAfterToggle);
  });

  test('should render without horizontal overflow in both themes', async ({ page }) => {
    await assertNoHorizontalOverflow(page);
    await clickThemeToggle(page);
    await assertNoHorizontalOverflow(page);
  });
});
