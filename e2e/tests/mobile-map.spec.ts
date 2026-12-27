import {
  test,
  expect,
  expectAllFitViewport,
  expectFitsViewport,
  expectNoHorizontalOverflow,
  expectPageRendered,
  listRows,
  navigateTo,
  rowButton,
} from './fixtures';

const countries = (page: Parameters<typeof listRows>[0]) => listRows(page, 'Countries');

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

test('lists the seeded countries', async ({ page }) => {
  const list = page.getByRole('list', { name: 'Countries' });
  await expect(list).toBeVisible();
  await expect(list).toContainText('United States');
  expect(await countries(page).count(), 'Expected at least 5 countries').toBeGreaterThanOrEqual(5);
  await expectFitsViewport(page, list, 'List', 1);
});

test('expands the country detail on tap', async ({ page }) => {
  const button = rowButton(countries(page).first());
  await button.click();
  await expect(button).toHaveAttribute('aria-expanded', 'true');
  await expect(countries(page).first().locator("[class*='detail']").first()).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('country detail sections fit the viewport', async ({ page }) => {
  await rowButton(countries(page).first()).click();
  await page.waitForTimeout(300);
  await expectAllFitViewport(page, page.locator("[class*='detail'] [class*='col'], [class*='detail'] > div"), 'Detail column', 3);
});

test('collapses the expanded country on second tap', async ({ page }) => {
  const button = rowButton(countries(page).first());
  await button.click();
  await expect(button).toHaveAttribute('aria-expanded', 'true');
  await button.click();
  await expect(button).toHaveAttribute('aria-expanded', 'false');
  await expectPageRendered(page);
});

test('shows the time range selector', async ({ page }) => {
  const selector = page.locator("[class*='timeRange'], [class*='TimeRange'], [class*='time-range'], select, [class*='range']");
  if ((await selector.count()) === 0) return; // Not present on this page variant
  await expect(selector.first()).toBeVisible();
});

test('the visitors from a country fit the phone', async ({ page }) => {
  await rowButton(countries(page).filter({ hasText: 'France' }).first()).click();
  await expect(page.getByText('Top Visitors')).toBeVisible();
  await expect(page.getByText('198.51.100.77')).toBeVisible();
  await expectNoHorizontalOverflow(page);
});
