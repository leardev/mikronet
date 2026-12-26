import { test, expect, navigateTo } from './fixtures';

test('a report can be deleted without scrolling the list sideways', async ({ page }) => {
  await page.route(url => url.pathname === '/api/v1/reports', route => route.request().method() === 'GET'
    ? route.fulfill({
      json: [{
        id: '00000000-0000-4000-8000-000000000001', deviceId: null, deviceName: null, periodStart: '2026-01-02T12:00:00Z', periodEnd: '2026-01-09T12:00:00Z',
        generatedAt: '2026-01-09T12:00:00Z', emailed: true, totalTxBytes: 1e9, totalRxBytes: 5e9, uptimePercent: 99.9, isManual: true,
      }],
    })
    : route.fallback());
  await navigateTo(page, '/reports');
  await expect(page.getByRole('button', { name: /^Delete report/ })).toBeInViewport({ ratio: 1 });
});
