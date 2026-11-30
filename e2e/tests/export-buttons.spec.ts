import type { Page } from '@playwright/test';
import { test, expect, navigateTo } from './fixtures';

const exportButton = (page: Page) => page.locator('button').filter({ hasText: /export|download/i });

test('clients page shows an export button', async ({ page }) => {
  await navigateTo(page, '/clients');
  await expect(exportButton(page).first()).toBeVisible();
});

test('traffic page shows an export button', async ({ page }) => {
  await navigateTo(page, '/traffic');
  await expect(exportButton(page).first()).toBeVisible();
});

test('export button opens a dropdown', async ({ page }) => {
  await navigateTo(page, '/clients');
  await exportButton(page).first().click();

  const csvOption = page.locator("[class*='dropdown'], [role='menu']").filter({ hasText: /csv/i });
  await expect(csvOption.first()).toBeVisible();
});

test('export dropdown has download links', async ({ page }) => {
  await navigateTo(page, '/clients');
  await exportButton(page).first().click();

  expect(await page.locator("a[href*='/export/']").count(), 'No export download links found').toBeGreaterThan(0);
});
