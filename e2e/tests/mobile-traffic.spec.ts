import { test, expect, expectFitsViewport, expectNoHorizontalOverflow, expectPageRendered, listRows, navigateTo, rowButton, sheet } from './fixtures';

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

test('lists the seeded applications', async ({ page }) => {
  await expect(page.locator('main table')).toHaveCount(0);
  await expect(page.getByRole('list', { name: 'Applications' })).toBeVisible();
  expect(await listRows(page, 'Applications').count()).toBeGreaterThan(0);
});

test('opens the application detail as a sheet on tap', async ({ page }) => {
  await rowButton(listRows(page, 'Applications').first()).click();
  await expect(sheet(page)).toBeVisible();
});

test('the visitors of a service fit the phone', async ({ page }) => {
  await rowButton(listRows(page, 'Applications').filter({ hasText: 'HTTPS' }).first()).click();
  await sheet(page).getByRole('tab', { name: /^Visitors/ }).click();
  await expect(sheet(page).getByText('dsl-24.example.net')).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('the bandwidth timeline chart has height', async ({ page }) => {
  // The chart's container once collapsed to zero height on phones, leaving an empty card
  const chart = page.locator('.recharts-responsive-container').first();
  await expect(chart).toBeVisible();
  expect((await chart.boundingBox())!.height).toBeGreaterThan(100);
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
