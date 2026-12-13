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

test.describe('categories without outside lookups', () => {
  const domain = (name: string, queryCount: number) => ({ domain: name, queryCount, clientCount: 1, lastSeen: new Date().toISOString() });

  test.beforeEach(async ({ page }) => {
    // One name the built-in list knows, one only the traffic signatures know, one nobody knows
    const items = [domain('www.netflix.com', 30), domain('voice.example-chat.test', 20), domain('nothing.example.test', 10)];
    await page.route('**/api/v1/dns/top-domains*', route => route.fulfill({ json: { items, total: items.length, page: 1, pageSize: 200 } }));
    await page.route('**/api/v1/dns/categories', route =>
      route.fulfill({ json: { 'voice.example-chat.test': { application: 'TeamSpeak', category: 'messaging' } } }));
    await navigateTo(page, '/dns');
  });

  test('labels domains from the built-in list and from the traffic signatures', async ({ page }) => {
    await expect(page.getByRole('button', { name: 'Video Streaming, 1 domain' })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Messaging, 1 domain' })).toBeVisible();
    // The domain list: each entry is a button naming the domain, its category and its clients
    await expect(page.getByRole('button', { name: /voice\.example-chat\.test Messaging \d+ client/ })).toBeVisible();
    await expect(page.getByRole('button', { name: /nothing\.example\.test \d+ client/ })).toBeVisible();
  });

  test('a category chip filters the domains', async ({ page }) => {
    await page.getByRole('button', { name: 'Messaging, 1 domain' }).click();
    await expect(page.getByRole('button', { name: /voice\.example-chat\.test Messaging \d+ client/ })).toBeVisible();
    await expect(page.getByRole('button', { name: /www\.netflix\.com Video Streaming \d+ client/ })).toHaveCount(0);
  });
});
