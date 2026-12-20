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
});
