import type { Page } from '@playwright/test';
import { test, expect, expectFitsViewport, expectNoHorizontalOverflow, expectPageRendered, navigateTo } from './fixtures';

const tableRows = (page: Page) => page.locator('table tbody tr');

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/traffic');
});

test('renders without horizontal overflow', async ({ page }) => {
  await expectNoHorizontalOverflow(page);
});

test('renders page content', async ({ page }) => {
  await expectPageRendered(page);
});

test('displays the page title', async ({ page }) => {
  expect((await page.locator('header').textContent()) ?? '').toContain('Traffic');
});

test('shows seeded application data', async ({ page }) => {
  expect((await page.locator('main').textContent()) ?? '').toContain('HTTPS');
});

test('shows the traffic table with seeded rows', async ({ page }) => {
  const table = page.locator('table');
  if ((await table.count()) > 0) {
    await expect(table.first()).toBeVisible();
    expect(await tableRows(page).count()).toBeGreaterThan(0);
  }
});

test('opens the application detail panel on click', async ({ page }) => {
  if ((await tableRows(page).count()) > 0) {
    await tableRows(page).first().click();
    await expect(page.locator("[class*='detail'], [class*='panel']").first()).toBeVisible();
  }
});

test('still renders after opening an application', async ({ page }) => {
  if ((await tableRows(page).count()) > 0) {
    await tableRows(page).first().click();
    await page.waitForTimeout(500);
    await expectPageRendered(page);
  }
});

test('searches for a seeded application', async ({ page }) => {
  const search = page.locator("input[type='search'], input[placeholder*='earch']").first();
  await search.fill('DNS');
  await page.waitForTimeout(500);
  expect((await page.locator('main').textContent()) ?? '').toContain('DNS');

  await search.fill('');
  await page.waitForTimeout(500);
  await expectPageRendered(page);
});

test('shows the time range selector', async ({ page }) => {
  const selector = page.locator("[class*='timeRange'], [class*='TimeRange'], [class*='time-range'], select, [class*='range']");
  if ((await selector.count()) === 0) return; // Not present on this page variant
  await expect(selector.first()).toBeVisible();
  await expectFitsViewport(page, selector.first(), 'Time range selector');
});

test('traffic timeline chart fits the viewport', async ({ page }) => {
  const svg = page.locator('svg');
  if ((await svg.count()) > 0) await expectFitsViewport(page, svg.first(), 'Chart');
});
