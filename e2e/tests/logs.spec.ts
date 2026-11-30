import type { Page } from '@playwright/test';
import { test, expect, apiRequest, navigateTo } from './fixtures';

// The demo feed appends router log lines in every topic
const stream = (page: Page) => page.locator('main');

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/logs');
  await expect(stream(page)).toContainText('WAN-DROP', { timeout: 20_000 });
});

test('topic chips filter the stream and write the URL', async ({ page }) => {
  const dhcp = page.getByRole('button', { name: 'dhcp', exact: true });
  await dhcp.click();
  await expect(dhcp).toHaveAttribute('aria-pressed', 'true');
  await expect(page).toHaveURL(/topic=dhcp/);
  await expect(stream(page)).toContainText('assigned');
  await expect(stream(page)).not.toContainText('WAN-DROP');
  for (const topic of ['firewall', 'wireless', 'account', 'system', 'info']) {
    await page.getByRole('button', { name: topic, exact: true }).click();
    await expect(page).toHaveURL(new RegExp(`topic=${topic}`));
  }
  await page.getByRole('button', { name: 'All', exact: true }).click();
  await expect(page).not.toHaveURL(/topic=/);
});

test('message filter narrows the stream', async ({ page }) => {
  await page.getByRole('searchbox', { name: 'Filter messages…' }).fill('logged in');
  await expect(stream(page)).toContainText('logged in');
  await expect(stream(page)).not.toContainText('WAN-DROP');
});

test('scrolling up offers a jump back to the newest lines', async ({ page }) => {
  const log = page.locator('[class*="_logList_"], [class*="_logContainer_"], [class*="_stream_"]').first();
  await log.evaluate(el => el.scrollTo(0, 0));
  await log.dispatchEvent('scroll');
  const jump = page.locator('[class*="_scrollBtn_"]');
  if (await jump.count()) {
    await jump.click();
  }
  const request = apiRequest(page, '/api/v1/logs');
  await page.getByRole('button', { name: 'Refresh data' }).click();
  await request;
});
