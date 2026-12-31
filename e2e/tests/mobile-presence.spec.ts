import { test, expect, expectNoHorizontalOverflow, navigateTo } from './fixtures';

const now = Date.now();
const iso = (minutesAgo: number) => new Date(now - minutesAgo * 60_000).toISOString();

test("who's home fits the phone screen", async ({ page }) => {
  await page.route('**/api/v1/presence?**', route => route.fulfill({
    json: {
      awayAfterMinutes: 10, from: iso(1440), to: iso(0),
      people: [{
        key: 'person:alexandra with a long name', name: 'Alexandra with a long name', home: true, since: iso(60), intervals: [{ from: iso(60), to: iso(0) }],
        devices: [
          { clientId: 2, name: 'iPhone 15 Pro', icon: 'phone', home: true, lastSeenAt: iso(0), isRandomizedMac: false, intervals: [] },
          { clientId: 3, name: 'Apple Watch Ultra', icon: 'watch', home: false, lastSeenAt: iso(200), isRandomizedMac: false, intervals: [] },
        ],
      }],
    },
  }));
  await navigateTo(page, '/presence');
  await expect(page.getByText('Alexandra with a long name').first()).toBeVisible();
  await expect(page.getByRole('link', { name: /Apple Watch Ultra/ })).toBeVisible();
  await expectNoHorizontalOverflow(page);

  // The narrow axis keeps the 6-hour labels only
  const axis = page.getByTestId('presence-axis');
  await expect.poll(() => axis.getByText(/^(00|06|12|18):00/).filter({ visible: true }).count()).toBeGreaterThanOrEqual(3);
  await expect(axis.getByText(/^(03|09|15|21):00/).filter({ visible: true })).toHaveCount(0);
  await expect(axis.getByText('now')).toBeVisible();

  // A tap shows the time, until the next tap elsewhere; at the very end of the bar it still fits
  const bar = page.getByRole('img', { name: /^Alexandra with a long name: At home/ });
  const tooltip = page.getByTestId('presence-tooltip');
  const { width } = (await bar.boundingBox())!;
  await bar.tap({ position: { x: width - 2, y: 8 } });
  await expect(tooltip).toContainText('Home since');
  await expectNoHorizontalOverflow(page);
  await page.getByText('Last 24 hours').tap();
  await expect(tooltip).toHaveCount(0);
});

test('the presence history fits the phone screen and opens the device', async ({ page }) => {
  await page.route('**/api/v1/presence/stays?**', route => route.fulfill({
    json: {
      total: 60, page: 1, pageSize: 25,
      items: [
        { clientId: 2, name: 'iPhone 15 Pro of a guest with a long name', icon: 'phone', macAddress: 'AA:BB:CC:00:00:02', person: 'Alexandra with a long name', from: iso(125), to: null },
        { clientId: 2, name: 'iPhone 15 Pro of a guest with a long name', icon: 'phone', macAddress: 'AA:BB:CC:00:00:02', person: null, from: iso(9000), to: iso(3000) },
      ],
    },
  }));
  await navigateTo(page, '/presence?tab=history');
  const rows = page.getByRole('list', { name: 'Presence history' }).getByRole('listitem');
  await expect(rows).toHaveCount(2);
  await expect(rows.first()).toContainText('Still home');
  await expect(rows.first()).toContainText('2h 5m');
  await expect(page.getByRole('searchbox', { name: 'Search the history' })).toBeVisible();
  await expectNoHorizontalOverflow(page);
  await rows.first().getByRole('button').click();
  await expect(page).toHaveURL(/\/clients\?client=2&tab=sessions/);
});
