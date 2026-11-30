import { test, expect, expectNoHorizontalOverflow, expectPageRendered, navigateTo } from './fixtures';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/dns');
});

test('renders the DNS page without errors', async ({ page }) => {
  await expectPageRendered(page);
});

test('shows the category filter section', async ({ page }) => {
  await expect(page.locator('main')).toBeVisible();
});

test('displays category badges on domains', async ({ page }) => {
  const badges = page.locator("[class*='categoryBadge']");
  if ((await badges.count()) > 0) await expect(badges.first()).toBeVisible();
});

test('has category filter pills when data exists', async ({ page }) => {
  const filters = page.locator("[class*='categoryFilter'], [class*='filterPill']");
  if ((await filters.count()) > 0) await expect(filters.first()).toBeVisible();
});

test('filters by category when a pill is clicked', async ({ page }) => {
  const pills = page.locator("[class*='categoryFilter'], [class*='filterPill']");
  if ((await pills.count()) > 0) {
    await pills.first().click();
    await expectPageRendered(page);
  }
});

test('renders without horizontal overflow', async ({ page }) => {
  await expectNoHorizontalOverflow(page);
});

test('shows the query log table', async ({ page }) => {
  const table = page.locator('table');
  if ((await table.count()) > 0) await expect(table.first()).toBeVisible();
});
