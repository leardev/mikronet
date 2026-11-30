import { test, expect, expectAllFitViewport, expectNoHorizontalOverflow, expectPageRendered, navigateTo } from './fixtures';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/');
});

test('renders without horizontal overflow', async ({ page }) => {
  await expectNoHorizontalOverflow(page);
});

test('renders page content', async ({ page }) => {
  await expectPageRendered(page);
});

test('displays the page title', async ({ page }) => {
  expect((await page.locator('header').textContent()) ?? '').toContain('Dashboard');
});

test('shows the device table with seeded devices', async ({ page }) => {
  const text = (await page.locator('main').textContent()) ?? '';
  expect(text).toContain('Main Router');
  expect(text).toContain('Core Switch');
});

test('shows latency cards with seeded hosts', async ({ page }) => {
  const text = (await page.locator('main').textContent()) ?? '';
  expect(text).toContain('Google');
  expect(text).toContain('Cloudflare');
});

test('displays stats cards responsively', async ({ page }) => {
  await expectAllFitViewport(page, page.locator("[class*='card'], [class*='stat']"), 'Card', 5);
});
