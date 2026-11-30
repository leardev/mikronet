import type { Page } from '@playwright/test';
import { test, expect, apiRequest, exerciseTimeRange, navigateTo } from './fixtures';

const queryRows = (page: Page) => page.locator('main table tbody tr');
const rankItem = (page: Page, text: string) => page.locator('[class*="_rankItem_"]').filter({ hasText: text }).first();

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/dns');
  await expect(queryRows(page).first()).toBeVisible();
});

test('category chips filter domains and write the URL', async ({ page }) => {
  const gaming = page.getByRole('button', { name: 'Gaming', exact: true });
  await gaming.click();
  await expect(gaming).toHaveAttribute('aria-pressed', 'true');
  await expect(page).toHaveURL(/category=/);
  await expect(page.locator('main')).toContainText('steamcommunity.com');
  await expect(rankItem(page, 'github.com')).toHaveCount(0);
  await page.getByRole('button', { name: 'All', exact: true }).click();
  await expect(page).not.toHaveURL(/category=/);
  await expect(rankItem(page, 'github.com')).toBeVisible();
});

test('a top domain shows its clients; picking a client switches to that client', async ({ page }) => {
  await rankItem(page, 'www.netflix.com').click();
  await expect(page).toHaveURL(/domain=www\.netflix\.com/);
  await expect(page.locator('main')).toContainText('Clients querying');
  await page.locator('[class*="_rankItem_"]').filter({ hasText: /^192\.168\.1\./ }).first().click();
  await expect(page).toHaveURL(/client=192\.168\.1\./);
  // Clicking the selected domain again deselects it
  await page.getByRole('button', { name: /^×/ }).click();
  await expect(page).not.toHaveURL(/client=/);
  await rankItem(page, 'www.netflix.com').click();
  await rankItem(page, 'www.netflix.com').click();
  await expect(page).not.toHaveURL(/domain=/);
});

test('a top client filters the query log to its domains', async ({ page }) => {
  await rankItem(page, '192.168.1.100').click();
  await expect(page).toHaveURL(/client=192\.168\.1\.100/);
  await expect(queryRows(page).first()).toContainText('192.168.1.100');
  await expect(queryRows(page).filter({ hasText: '192.168.1.101' })).toHaveCount(0);
  await page.getByRole('button', { name: /^×/ }).click();
  await expect(page).not.toHaveURL(/client=/);
});

test('query log: client and domain cells select, filter box narrows', async ({ page }) => {
  await queryRows(page).first().locator('td').nth(1).locator('[class*="_clickable_"]').click();
  await expect(page).toHaveURL(/client=/);
  await page.getByRole('button', { name: /^×/ }).click();
  await queryRows(page).first().locator('td').nth(2).locator('[class*="_clickable_"]').click();
  await expect(page).toHaveURL(/domain=/);
  await page.goto('/dns');
  const filter = page.getByRole('searchbox', { name: 'Filter by domain…' });
  await filter.fill('github');
  await expect(queryRows(page).first()).toContainText('github.com');
  await expect(queryRows(page).filter({ hasText: 'netflix' })).toHaveCount(0);
});

test('query log pages forward and back', async ({ page }) => {
  const next = page.getByRole('button', { name: 'Next page' }).last();
  await expect(page.locator('main')).toContainText(/Page 1 of \d+/);
  await next.click();
  await expect(page.locator('main')).toContainText(/Page 2 of \d+/);
  await page.getByRole('button', { name: 'Previous page' }).last().click();
  await expect(page.locator('main')).toContainText(/Page 1 of \d+/);
});

test('time range and refresh', async ({ page }) => {
  await exerciseTimeRange(page);
  const request = apiRequest(page, '/api/v1/dns/');
  await page.getByRole('button', { name: 'Refresh data' }).click();
  await request;
});
