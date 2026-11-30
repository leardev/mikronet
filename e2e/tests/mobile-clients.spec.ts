import type { Page } from '@playwright/test';
import { test, expect, expectFitsViewport, expectNoHorizontalOverflow, expectPageRendered, navigateTo } from './fixtures';

const tableRows = (page: Page) => page.locator('table tbody tr');

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/clients');
});

test('renders without horizontal overflow', async ({ page }) => {
  await expectNoHorizontalOverflow(page);
});

test('renders page content', async ({ page }) => {
  await expectPageRendered(page);
});

test('displays the page title', async ({ page }) => {
  expect((await page.locator('header').textContent()) ?? '').toContain('Clients');
});

test('shows the client table with seeded clients', async ({ page }) => {
  const table = page.locator('table');
  await expect(table).toBeVisible();
  expect((await table.textContent()) ?? '').toContain('Gaming PC');
  expect(await tableRows(page).count(), 'Expected at least 12 client rows').toBeGreaterThanOrEqual(12);
  await expectFitsViewport(page, table, 'Table', 1);
});

test('opens the client detail panel on row click', async ({ page }) => {
  await tableRows(page).first().click();
  await expect(page.locator("[class*='detail'], [class*='panel'], [class*='split']").first()).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('shows client detail tabs', async ({ page }) => {
  await tableRows(page).first().click();
  await expect(page.locator("[class*='tab'], [role='tablist']").first()).toBeVisible();
});

test('switches between detail tabs', async ({ page }) => {
  await tableRows(page).first().click();
  for (const name of ['Overview', 'Traffic', 'Destinations', 'Sessions']) {
    const tab = page.getByRole('tab', { name }).or(page.locator('button').filter({ hasText: name }));
    if ((await tab.count()) > 0) {
      await tab.first().click();
      await expectPageRendered(page);
    }
  }
});

test('closes the detail panel', async ({ page }) => {
  await tableRows(page).first().click();
  const close = page.locator("[class*='close'], button[aria-label*='close'], button[aria-label*='Close']");
  if ((await close.count()) > 0) await close.first().click();
});

test('searches for a seeded client', async ({ page }) => {
  const search = page.locator("input[type='search'], input[placeholder*='earch']").first();
  await search.fill('Gaming PC');
  // Waiting assertions instead of a fixed delay: a busy runner can take longer than 500 ms to filter
  // and re-render the list
  await expect(page.locator('main')).toContainText('Gaming PC');

  // Clearing the search brings at least 10 rows back
  await search.fill('');
  await expect(tableRows(page).nth(9)).toBeAttached();
});
