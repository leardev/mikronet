import type { Page } from '@playwright/test';
import { test, expect, exerciseTimeRange, expectSortableColumns, navigateTo } from './fixtures';

const rows = (page: Page) => page.locator('main table tbody tr');

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/map');
  await expect(rows(page).first()).toBeVisible();
});

test('country table sorts by every column', async ({ page }) => {
  await expectSortableColumns(page.locator('main table'), ['Country', 'Download', 'Upload', 'Connections', 'Total']);
});

test('a country row expands into its detail and collapses again', async ({ page }) => {
  const us = rows(page).filter({ hasText: 'United States' }).first();
  await us.click();
  await expect(us).toHaveClass(/rowSelected/);
  await us.click();
  await expect(us).not.toHaveClass(/rowSelected/);
});

test('external-only and time range', async ({ page }) => {
  const external = page.getByRole('button', { name: 'External Only' });
  await external.click();
  await expect(external).toHaveClass(/active/);
  await external.click();
  await exerciseTimeRange(page);
});
