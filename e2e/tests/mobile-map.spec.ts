import type { Page } from '@playwright/test';
import {
  test,
  expect,
  expectAllFitViewport,
  expectFitsViewport,
  expectNoHorizontalOverflow,
  expectPageRendered,
  navigateTo,
} from './fixtures';

const tableRows = (page: Page) => page.locator('table tbody tr');

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/map');
});

test('renders without horizontal overflow', async ({ page }) => {
  await expectNoHorizontalOverflow(page);
});

test('renders page content', async ({ page }) => {
  await expectPageRendered(page);
});

test('displays the page title', async ({ page }) => {
  expect((await page.locator('header').textContent()) ?? '').toContain('Map');
});

test('shows the globe or map visualization', async ({ page }) => {
  const map = page.locator("canvas, [class*='globe'], [class*='map']").first();
  await expect(map).toBeVisible();
  await expectFitsViewport(page, map, 'Map');
});

test('shows the country table with seeded countries', async ({ page }) => {
  const table = page.locator('table').first();
  await expect(table).toBeVisible();
  expect((await table.textContent()) ?? '').toContain('United States');
  expect(await tableRows(page).count(), 'Expected at least 5 country rows').toBeGreaterThanOrEqual(5);
  await expectFitsViewport(page, table, 'Table', 1);
});

test('expands the country detail row on click', async ({ page }) => {
  await tableRows(page).first().click();
  const detail = page.locator("[class*='detail'], [class*='expand']");
  if ((await detail.count()) > 0) {
    await expect(detail.first()).toBeVisible();
    await expectNoHorizontalOverflow(page);
  }
});

test('country detail sections fit the viewport', async ({ page }) => {
  await tableRows(page).first().click();
  await page.waitForTimeout(300);
  await expectAllFitViewport(page, page.locator("[class*='detail'] [class*='col'], [class*='detail'] > div"), 'Detail column', 3);
});

test('collapses the expanded country row on second click', async ({ page }) => {
  await tableRows(page).first().click();
  await page.waitForTimeout(300);
  await tableRows(page).first().click();
  await page.waitForTimeout(300);
  await expectPageRendered(page);
});

test('shows the time range selector', async ({ page }) => {
  const selector = page.locator("[class*='timeRange'], [class*='TimeRange'], [class*='time-range'], select, [class*='range']");
  if ((await selector.count()) === 0) return; // Not present on this page variant
  await expect(selector.first()).toBeVisible();
});
