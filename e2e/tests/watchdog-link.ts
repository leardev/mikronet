import type { Page } from '@playwright/test';

export const TARGET = '00000000-0000-0000-0000-000000000000';
export const CHANGE = 'mail.example.com now answers 192.0.2.2';

/**
 * Answers the Watchdog page with `targets` targets, the first of which changed `hoursAgo`; the overview's newest
 * changes don't include it. Returns the link of the alert about that change.
 */
export async function alertLink(page: Page, { hoursAgo, targets = 1 }: { hoursAgo: number; targets?: number }): Promise<string> {
  const at = new Date(Date.now() - hoursAgo * 3_600_000);
  const change = {
    id: 1, targetId: TARGET, targetLabel: 'Target 0', hostname: 'mail.example.com', checkType: 'Dns', kind: 'DnsChanged',
    previousValue: '192.0.2.1', currentValue: '192.0.2.2', message: CHANGE, timestamp: at.toISOString(),
  };
  const list = Array.from({ length: targets }, (_, i) => ({
    id: TARGET.slice(0, -2) + String(i).padStart(2, '0'), label: `Target ${i}`, hostname: i ? `host${i}.example.com` : 'mail.example.com',
    checkType: 'Dns', dnsServer: null, checkIntervalSeconds: 180, enabled: true, sortOrder: i, latencyWindowMinutes: 15, latencyChangePercent: 50,
    lastValue: '192.0.2.2', lastLatencyMs: null, lastSuccess: true, lastError: null, lastCheckedAt: null, lastChangedAt: null,
  }));
  await page.route(url => url.pathname === '/api/v1/watchdog', r => r.fulfill({
    json: { summary: { totalTargets: targets, enabledTargets: targets, failingTargets: 0, changesInRange: 0 }, targets: list, events: [] },
  }));
  await page.route('**/api/v1/watchdog/events?*', r => {
    const query = new URL(r.request().url()).searchParams;
    const found = targets > 0 && query.get('targetId') === TARGET && Number(query.get('hours')) >= hoursAgo;
    return r.fulfill({ json: found ? [change] : [] });
  });
  return `/watchdog?target=${TARGET}&at=${Math.floor(at.getTime() / 1000) + 5}`;
}
