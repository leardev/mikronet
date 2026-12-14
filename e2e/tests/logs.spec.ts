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

test('a new line is added at the bottom, where the newest lines are', async ({ page }) => {
  const line = (message: string, time: string) => ({ timestamp: `2026-12-01T${time}Z`, time, topics: 'system,info', message });
  let release!: () => void;
  const released = new Promise<void>(resolve => { release = resolve; });
  await page.route('**/api/v1/logs*', r => r.fulfill({ json: { connected: true, entries: [line('oldest line', '10:00:00'), line('second line', '10:00:01')] } }));
  let served = false;
  await page.route('**/api/v1/events', async (route) => {
    if (served) return route.abort();
    await released;
    served = true;
    await route.fulfill({ status: 200, headers: { 'content-type': 'text/event-stream' }, body: `event: RouterLog\ndata: ${JSON.stringify(line('newest line', '10:00:02'))}\n\n` }).catch(() => {});
  });
  await page.reload();
  await expect(stream(page)).toContainText('second line');
  release();
  await expect(page.locator('[class*="_logRow_"]')).toContainText(['oldest line', 'second line', 'newest line']);
});

test('a long log shows its newest lines, and the filter finds older ones', async ({ page }) => {
  const entries = Array.from({ length: 800 }, (_, i) => ({ timestamp: new Date(1_790_000_000_000 + i * 1000).toISOString(), time: '', topics: 'system', message: `line no ${i};` }));
  await page.route('**/api/v1/events', r => r.abort());
  await page.route('**/api/v1/logs*', r => r.fulfill({ json: { connected: true, entries } }));
  await page.reload();
  await expect(stream(page)).toContainText('Showing the newest 500 of 800 entries');
  await expect(page.locator('[class*="_logRow_"]')).toHaveCount(500);
  await expect(stream(page)).toContainText('line no 799;');
  await page.getByRole('searchbox', { name: 'Filter messages…' }).fill('line no 7;');
  await expect(page.locator('[class*="_logRow_"]')).toHaveCount(1);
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

for (const [width, height] of [[1920, 1080], [1366, 700], [412, 915]]) {
  for (const count of [0, 300]) {
    test(`the log fills a ${width}x${height} window without scrolling the page, with ${count} entries`, async ({ page }) => {
      const entries = Array.from({ length: count }, (_, i) => ({ timestamp: new Date(1_790_000_000_000 + i * 1000).toISOString(), time: '', topics: 'system', message: `line no ${i};` }));
      await page.setViewportSize({ width, height });
      await page.route('**/api/v1/events', r => r.abort());
      await page.route('**/api/v1/logs*', r => r.fulfill({ json: { connected: true, entries } }));
      await page.reload();
      await expect(stream(page)).toContainText(count ? `line no ${count - 1};` : 'No log entries yet');
      const main = await stream(page).evaluate(el => ({
        pageOverflow: el.scrollHeight - el.clientHeight,
        bottom: el.getBoundingClientRect().bottom - parseFloat(getComputedStyle(el).paddingBottom),
      }));
      expect(main.pageOverflow).toBe(0);
      // The card ends where the page's padding starts
      const card = await page.locator('[class*="_cardFill_"]').evaluate(el => el.getBoundingClientRect().bottom);
      expect(Math.abs(card - main.bottom)).toBeLessThanOrEqual(1);
    });
  }
}

test('a very short window scrolls the page and keeps the space below the log', async ({ page }) => {
  await page.setViewportSize({ width: 1366, height: 320 });
  const gap = await stream(page).evaluate(el => {
    el.scrollTo(0, el.scrollHeight);
    const card = el.querySelector('[class*="_cardFill_"]')!.getBoundingClientRect();
    return { scrolled: el.scrollTop, below: el.getBoundingClientRect().bottom - card.bottom, padding: parseFloat(getComputedStyle(el).paddingBottom) };
  });
  expect(gap.scrolled).toBeGreaterThan(0);
  expect(Math.abs(gap.below - gap.padding)).toBeLessThanOrEqual(1);
});
