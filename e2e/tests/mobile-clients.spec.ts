import { test, expect, expectFitsViewport, expectNoHorizontalOverflow, expectPageRendered, listRows, navigateTo, rowButton, sheet } from './fixtures';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/clients');
});

const clients = (page: Parameters<typeof listRows>[0]) => listRows(page, 'Clients');

test('renders without horizontal overflow', async ({ page }) => {
  await expectNoHorizontalOverflow(page);
});

test('renders page content', async ({ page }) => {
  await expectPageRendered(page);
});

test('displays the page title', async ({ page }) => {
  expect((await page.locator('header').textContent()) ?? '').toContain('Clients');
});

test('lists the seeded clients with address and rates', async ({ page }) => {
  await expect(page.locator('main table')).toHaveCount(0);
  const list = page.getByRole('list', { name: 'Clients' });
  await expect(list).toBeVisible();
  expect(await clients(page).count(), 'Expected at least 12 clients').toBeGreaterThanOrEqual(12);
  const gamingPc = clients(page).filter({ hasText: 'Gaming PC' });
  await expect(gamingPc).toContainText('192.168.1.100');
  await expect(gamingPc).toContainText(/bps/);
  await expectFitsViewport(page, list, 'List', 1);
});

test('sorts with the sort control', async ({ page }) => {
  await page.getByLabel('Sort by').selectOption('ipAddress');
  await expect(clients(page).first()).toContainText('192.168.1.100');
});

test('filters live in a sheet', async ({ page }) => {
  await page.getByRole('button', { name: 'Filters' }).click();
  const filters = sheet(page, 'Filters');
  await expect(filters).toBeVisible();
  await filters.getByLabel('Source').selectOption('UniFi');
  await filters.getByRole('button', { name: 'Done' }).click();
  await expect(page.getByRole('button', { name: /Filters\s*1/ })).toBeVisible();
});

test('opens the client detail as a full-screen sheet in view', async ({ page }) => {
  // A row further down: the sheet must not open off-screen above it
  const row = clients(page).nth(9);
  await row.scrollIntoViewIfNeeded();
  await rowButton(row).click();
  const detail = sheet(page);
  await expect(detail).toBeVisible();
  const box = await detail.boundingBox();
  expect(box!.y).toBe(0);
  expect(box!.height).toBeGreaterThanOrEqual(page.viewportSize()!.height - 1);
  await expectNoHorizontalOverflow(page);
});

test('shows client detail tabs', async ({ page }) => {
  await rowButton(clients(page).first()).click();
  await expect(sheet(page).getByRole('tablist')).toBeVisible();
});

test('switches between detail tabs', async ({ page }) => {
  await rowButton(clients(page).first()).click();
  for (const name of ['Overview', 'Traffic', 'Details', 'Sessions']) {
    const tab = sheet(page).getByRole('tab', { name });
    await tab.click();
    await expect(tab).toHaveAttribute('aria-selected', 'true');
  }
});

test('closes the detail sheet with its back arrow', async ({ page }) => {
  await rowButton(clients(page).first()).click();
  await sheet(page).getByRole('button', { name: 'Back' }).click();
  await expect(sheet(page)).toHaveCount(0);
  await expect(page).not.toHaveURL(/client=/);
});

test("the phone's Back button closes the detail sheet", async ({ page }) => {
  await rowButton(clients(page).first()).click();
  await expect(sheet(page)).toBeVisible();
  // Switching tabs replaces the entry, so one Back still returns to the list
  await sheet(page).getByRole('tab', { name: 'Traffic' }).click();
  await page.goBack();
  await expect(sheet(page)).toHaveCount(0);
  await expect(page).toHaveURL(/\/clients$/);
});

test('searches for a seeded client', async ({ page }) => {
  const search = page.locator("input[type='search']").first();
  await search.fill('Gaming PC');
  // Waiting assertions instead of a fixed delay: a busy runner can take longer than 500 ms to filter
  // and re-render the list
  await expect(clients(page)).toHaveCount(1);

  // Clearing the search brings at least 10 rows back
  await search.fill('');
  await expect(clients(page).nth(9)).toBeAttached();
});
