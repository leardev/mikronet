import type { Page } from '@playwright/test';
import { test, expect, apiRequest, exerciseTimeRange, navigateTo, tableRows } from './fixtures';

const rankItem = (page: Page, text: string) => page.locator('[class*="_rankItem_"]').filter({ hasText: text }).first();

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/dns');
  await expect(tableRows(page).first()).toBeVisible();
});

test('category chips filter domains and write the URL', async ({ page }) => {
  const gaming = page.getByRole('group', { name: 'Category' }).getByRole('button', { name: /^Gaming, / });
  await gaming.click();
  await expect(gaming).toHaveAttribute('aria-pressed', 'true');
  await expect(page).toHaveURL(/category=/);
  await expect(page.locator('main')).toContainText('steamcommunity.com');
  await expect(rankItem(page, 'github.com')).toHaveCount(0);
  await page.getByRole('button', { name: 'All', exact: true }).click();
  await expect(page).not.toHaveURL(/category=/);
  await expect(rankItem(page, 'github.com')).toBeVisible();
});

test('a top domain shows its clients; a client of it shows its domains as well', async ({ page }) => {
  await rankItem(page, 'www.netflix.com').click();
  await expect(page).toHaveURL(/domain=www\.netflix\.com/);
  // The clients card on the right turns into the domain's clients
  await expect(page.locator('main')).toContainText('Clients querying www.netflix.com');
  await expect(page.getByText('Top Clients', { exact: true })).toHaveCount(0);
  await page.getByRole('button', { name: 'Show top clients' }).click();
  await expect(page).not.toHaveURL(/domain=/);
  await expect(page.getByText('Top Clients', { exact: true })).toBeVisible();
  await rankItem(page, 'www.netflix.com').click();
  const clientsOfDomain = page.locator('[class*="_columns_"] > *').nth(1).locator('[class*="_rankItem_"]');
  await clientsOfDomain.first().click();
  await expect(page).toHaveURL(/client=/);
  // Both stay selected: the domain's clients on the right, the client's domains on the left
  await expect(page.locator('main')).toContainText('Domains queried by');
  await expect(page).toHaveURL(/domain=www\.netflix\.com/);
  await page.getByRole('button', { name: 'Show top domains' }).click();
  await expect(page).not.toHaveURL(/client=/);
  await page.getByRole('button', { name: 'Show top clients' }).click();
  await expect(page).not.toHaveURL(/domain=/);
  await rankItem(page, '192.168.1.100').click();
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
  await expect(tableRows(page).first()).toContainText('192.168.1.100');
  await expect(tableRows(page).filter({ hasText: '192.168.1.101' })).toHaveCount(0);
  await page.getByRole('button', { name: /^×/ }).click();
  await expect(page).not.toHaveURL(/client=/);
});

test('query log: client and domain cells select, filter box narrows', async ({ page }) => {
  await tableRows(page).first().locator('td').nth(1).locator('[class*="_clickable_"]').click();
  await expect(page).toHaveURL(/client=/);
  await page.getByRole('button', { name: /^×/ }).click();
  await tableRows(page).first().locator('td').nth(2).locator('[class*="_clickable_"]').click();
  await expect(page).toHaveURL(/domain=/);
  await page.goto('/dns');
  const filter = page.getByRole('searchbox', { name: 'Filter by domain…' });
  await filter.fill('github');
  await expect(tableRows(page).first()).toContainText('github.com');
  await expect(tableRows(page).filter({ hasText: 'netflix' })).toHaveCount(0);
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

test('scope switch: internet by default, local and all in the URL', async ({ page }) => {
  const scope = page.getByRole('radiogroup', { name: 'Lookups' });
  await expect(scope.getByRole('radio', { name: 'Internet' })).toHaveAttribute('aria-checked', 'true');
  await expect(rankItem(page, 'github.com')).toBeVisible();
  await scope.getByRole('radio', { name: 'Local network' }).click();
  await expect(page).toHaveURL(/scope=local/);
  await expect(rankItem(page, 'github.com')).toHaveCount(0);
  await scope.getByRole('radio', { name: 'All' }).click();
  await expect(page).toHaveURL(/scope=all/);
  await expect(rankItem(page, 'github.com')).toBeVisible();
  await scope.getByRole('radio', { name: 'Internet' }).click();
  await expect(page).not.toHaveURL(/scope=/);
});

test('category chips show their domain counts and are keyboard operable', async ({ page }) => {
  const chip = page.getByRole('group', { name: 'Category' }).getByRole('button', { name: /^Gaming, \d+ domains?$/ });
  await expect(chip).toBeVisible();
  await chip.focus();
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/category=gaming/);
  await expect(rankItem(page, 'github.com')).toHaveCount(0);
  await rankItem(page, 'steamcommunity.com').focus();
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/domain=steamcommunity\.com/);
});

test('country and network of all listed domains come from one request', async ({ page }) => {
  const info = { countryCode: 'US', countryName: 'United States', asName: 'Example Networks', asDomain: 'example.net' };
  const asked: string[][] = [];
  await page.route('**/api/v1/dns/domain-info*', route => {
    const { domains } = route.request().postDataJSON() as { domains: string[] };
    asked.push(domains);
    // Nothing is known about Netflix the first time
    return route.fulfill({ json: Object.fromEntries(domains.filter(d => asked.length > 1 || d !== 'www.netflix.com').map(d => [d, info])) });
  });
  await navigateTo(page, '/dns');
  await expect(rankItem(page, 'github.com')).toContainText('Example Networks');
  await expect(rankItem(page, 'www.netflix.com')).not.toContainText('Example Networks');
  expect(asked).toHaveLength(1);
  expect(asked[0]).toEqual(expect.arrayContaining(['github.com', 'www.netflix.com']));

  // The domains of a selected client are asked for the same way
  await rankItem(page, '192.168.1.100').click();
  await expect(page.locator('main')).toContainText('Domains queried by');
  const domains = page.locator('[class*="_columns_"] > *').first().locator('[class*="_rankItem_"]');
  await expect(domains.first()).toBeVisible();
  await expect(domains.filter({ hasNotText: 'Example Networks' })).toHaveCount(0);
  expect(asked).toHaveLength(2);
});
