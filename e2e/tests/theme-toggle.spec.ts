import type { Page } from '@playwright/test';
import { test, expect, expectNoHorizontalOverflow, navigateTo, waitForLoading } from './fixtures';

// The Dark | Light switch in the sidebar: "toggling" picks the theme that isn't active
const themeSwitch = (page: Page) => page.getByRole('radiogroup', { name: 'Theme' });
const themeToggle = (page: Page) => themeSwitch(page).getByRole('radio', { checked: false });
const dataTheme = (page: Page) => page.locator('html').getAttribute('data-theme');

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/');
});

test('has a theme switch that shows the active theme', async ({ page }) => {
  await expect(themeSwitch(page)).toBeVisible();
  await expect(themeSwitch(page).getByRole('radio', { name: 'Dark' })).toBeChecked();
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
