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

test('clicking a device opens its details; clicking the canvas closes them', async ({ page }) => {
  const router = page.getByRole('group').filter({ hasText: 'Main Router' }).first();
  await router.click();
  const tooltip = page.locator('[class*="_tooltip_"]').filter({ hasText: 'Main Router' });
  await expect(tooltip).toBeVisible();
  await page.locator('.react-flow__pane').click({ position: { x: 5, y: 5 } });
  await expect(tooltip).toHaveCount(0);
});

test('zoom controls and fit view', async ({ page }) => {
  const viewport = page.locator('.react-flow__viewport');
  const before = await viewport.getAttribute('style');
  await page.locator('.react-flow__controls-zoomin').click();
  await expect.poll(() => viewport.getAttribute('style')).not.toBe(before);
  await page.locator('.react-flow__controls-zoomout').click();
  await page.locator('.react-flow__controls-fitview').click();
});

test('refresh re-reads the device configuration', async ({ page }) => {
  const request = page.waitForRequest(r => r.url().includes('/api/v1/devices/refresh-config') || r.url().includes('/api/v1/topology'));
  await page.getByRole('button', { name: 'Refresh data' }).click();
  await request;
});
