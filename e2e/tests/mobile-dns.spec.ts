import type { Page } from '@playwright/test';
import { test, expect, expectNoHorizontalOverflow, navigateTo } from './fixtures';

const rankItem = (page: Page, text: string) => page.locator('[class*="_rankItem_"]').filter({ hasText: text }).first();

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/dns');
  await expect(rankItem(page, 'github.com')).toBeVisible();
});

test('renders without horizontal overflow, with every category chip and no "more" toggle', async ({ page }) => {
  await expectNoHorizontalOverflow(page);
  const chips = page.getByRole('group', { name: 'Category' });
  await expect(chips.getByRole('button', { name: /^Gaming, / })).toBeAttached();
  await expect(chips.getByRole('button', { name: /more$/ })).toHaveCount(0);
});

test('the scope switch works by touch', async ({ page }) => {
  await page.getByRole('radio', { name: 'Local network' }).tap();
  await expect(page).toHaveURL(/scope=local/);
  await expect(rankItem(page, 'github.com')).toHaveCount(0);
  await page.getByRole('radio', { name: 'Internet' }).tap();
  await expect(rankItem(page, 'github.com')).toBeVisible();
});

test('tapping a domain brings its clients into view; going back restores the top clients', async ({ page }) => {
  await rankItem(page, 'www.netflix.com').tap();
  await expect(page).toHaveURL(/domain=www\.netflix\.com/);
  const back = page.getByRole('button', { name: 'Show top clients' });
  await expect(back).toBeInViewport();
  await back.tap();
  await expect(page).not.toHaveURL(/domain=/);
  await expect(page.getByText('Top Clients', { exact: true })).toBeVisible();
  await expectNoHorizontalOverflow(page);
});
