import { PAGES, bottomNav, expect, navigateMobile, navigateTo, sheet, test } from './fixtures';

// The four sections with a tab in the bottom bar; the rest are in the "More" sheet
const TABS = ['Home', 'Devices', 'Clients', 'Security'];
const IN_MORE = PAGES.map(([name]) => name).filter(name => !['Dashboard', 'Devices', 'Clients', 'Security'].includes(name));

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/');
});

test('shows the bottom navigation instead of a sidebar', async ({ page }) => {
  const nav = bottomNav(page);
  await expect(nav).toBeVisible();
  for (const name of TABS) await expect(nav.getByRole('link', { name, exact: true })).toBeVisible();
  await expect(nav.getByRole('button', { name: 'More' })).toBeVisible();
  await expect(page.locator('aside')).toHaveCount(0);
  // The bar sits at the bottom of the screen
  const box = await nav.boundingBox();
  expect(box!.y + box!.height).toBeGreaterThan(page.viewportSize()!.height - 2);
});

test('marks the current section', async ({ page }) => {
  await expect(bottomNav(page).getByRole('link', { name: 'Home' })).toHaveAttribute('aria-current', 'page');
  await navigateTo(page, '/topology');
  // Sections without a tab light up "More"
  await expect(bottomNav(page).getByRole('button', { name: 'More' })).toHaveClass(/bottomTabActive/);
});

test('opens and closes the More sheet', async ({ page }) => {
  await bottomNav(page).getByRole('button', { name: 'More' }).click();
  const more = sheet(page);
  await expect(more).toBeVisible();
  for (const name of IN_MORE) await expect(more.getByRole('link', { name, exact: true })).toBeVisible();
  await expect(more.getByRole('radiogroup', { name: 'Theme' })).toBeVisible();

  await more.getByRole('button', { name: 'Close' }).click();
  await expect(more).toBeHidden();
});

test('closes the More sheet on navigation', async ({ page }) => {
  await navigateMobile(page, 'Topology');
  await expect(sheet(page)).toHaveCount(0);
  await expect(page.locator('header')).toContainText('Topology');
});

test('navigates to all pages', async ({ page }) => {
  for (const [name, path] of PAGES) {
    await navigateMobile(page, name);
    await expect(page).toHaveURL(new RegExp(`${path === '/' ? '/$' : path}`));
  }
});

test('page actions move into the top bar menu', async ({ page }) => {
  await navigateTo(page, '/clients');
  await expect(page.getByRole('button', { name: 'Refresh data' })).toHaveCount(0);
  await page.getByRole('button', { name: 'More actions' }).click();
  const menu = page.getByRole('menu');
  await expect(menu.getByRole('menuitem', { name: 'Refresh' })).toBeVisible();
  await expect(menu.getByRole('menuitem', { name: 'Export CSV' })).toBeVisible();
  await expect(menu.getByRole('menuitemcheckbox', { name: 'External traffic only' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(menu).toBeHidden();
});
