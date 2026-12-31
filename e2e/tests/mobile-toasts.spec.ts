import { bottomNav, expect, expectNoHorizontalOverflow, navigateTo, test } from './fixtures';

test('toasts sit above the bottom bar, also with a system inset', async ({ page }) => {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send('Emulation.setSafeAreaInsetsOverride', { insets: { bottom: 34 } });
  // Answered here: the name is shared with the other tests
  await page.route('**/api/v1/settings/branding', route =>
    route.request().method() === 'PUT' ? route.fulfill({ json: { instanceName: 'Home Lab' } }) : route.fallback());
  await navigateTo(page, '/settings');
  await page.getByLabel('Instance name').fill('Home Lab');
  await page.getByRole('button', { name: 'Save', exact: true }).click();

  const toast = page.locator('[class*="_toast_"]').filter({ hasText: 'Instance name saved' });
  await expect(toast).toBeVisible();
  const box = (await toast.boundingBox())!;
  const nav = (await bottomNav(page).boundingBox())!;
  expect(box.y + box.height).toBeLessThan(nav.y);
  expect(nav.y - (box.y + box.height)).toBeLessThan(20);
  await expectNoHorizontalOverflow(page);
});

test('an alert with its details button and the reminder to set the address fit a phone', async ({ page }) => {
  await page.route('**/api/v1/alerts/rules', r => r.fulfill({ json: [
    { id: 'r1', name: 'Security', eventType: 'IdsIncident', channel: 'Webhook', threshold: 2, cooldownMinutes: 15, enabled: true, createdAt: '2026-12-30T10:00:00Z' },
  ] }));
  await page.route('**/api/v1/alerts/settings', r => r.fulfill({ json: {} }));
  await page.route('**/api/v1/events', r => r.fulfill({
    headers: { 'content-type': 'text/event-stream' },
    body: 'event: AlertTriggered\ndata: {"severity":"warning","message":"living-room-tv.example.internal holds 1,500 tracked connections across 80 peers, and this message goes on for long enough that a phone could not show all of it next to the button","link":"/security?incident=7"}\n\n',
  }));
  await navigateTo(page, '/settings?tab=alerts');
  await expect(page.getByRole('button', { name: 'Add address' })).toBeVisible();
  const show = page.locator('[class*="_toast_"]').getByRole('button', { name: 'Show details' }).first();
  await expect(show).toBeVisible();
  await expectNoHorizontalOverflow(page);
  // Cut to four lines
  expect((await page.locator('[class*="_toast_"] [class*="_message_"]').first().boundingBox())!.height).toBeLessThanOrEqual(80);
  await show.tap();
  await expect(page).toHaveURL(/\/security\?incident=7$/);
});
