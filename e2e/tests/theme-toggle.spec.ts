import type { Page } from '@playwright/test';
import { test, expect, expectNoHorizontalOverflow, navigateTo, waitForLoading } from './fixtures';

const themeToggle = (page: Page) => page.getByRole('button', { name: /light mode|dark mode/i });
const dataTheme = (page: Page) => page.locator('html').getAttribute('data-theme');

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/');
});

test('has a theme toggle button', async ({ page }) => {
  await expect(themeToggle(page)).toBeVisible();
});

test('toggling the theme changes the data-theme attribute', async ({ page }) => {
  const before = await dataTheme(page);
  await themeToggle(page).click();
  expect(await dataTheme(page)).not.toBe(before);
});

test('light theme changes the background color', async ({ page }) => {
  const background = () => page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  const before = await background();
  await themeToggle(page).click();
  expect(await background()).not.toBe(before);
});

test('theme preference persists on reload', async ({ page }) => {
  await themeToggle(page).click();
  const afterToggle = await dataTheme(page);

  await page.reload();
  await waitForLoading(page);

  expect(await dataTheme(page)).toBe(afterToggle);
});

test('renders without horizontal overflow in both themes', async ({ page }) => {
  await expectNoHorizontalOverflow(page);
  await themeToggle(page).click();
  await expectNoHorizontalOverflow(page);
});
