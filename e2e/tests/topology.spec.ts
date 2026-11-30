import { test, expect, expectNoHorizontalOverflow, expectPageRendered, navigateTo, waitForLoading } from './fixtures';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/topology');
});

test('renders without horizontal overflow', async ({ page }) => {
  await expectNoHorizontalOverflow(page);
});

test('renders page content', async ({ page }) => {
  await expectPageRendered(page);
});

test('displays the page title', async ({ page }) => {
  expect((await page.locator('main').textContent()) ?? '').toMatch(/topology|network/i);
});

test('shows an SVG canvas for the topology graph', async ({ page }) => {
  await expect(page.locator('svg').first()).toBeVisible();
});

test('shows device nodes from seeded data', async ({ page }) => {
  expect((await page.locator('main').textContent()) ?? '').toContain('Router');
});

test('is navigable from the sidebar', async ({ page }) => {
  await navigateTo(page, '/');
  await page.getByRole('link', { name: 'Topology' }).click();
  await waitForLoading(page);
  await expect(page).toHaveURL(/\/topology/);
});
