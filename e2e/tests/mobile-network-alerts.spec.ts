import { test, expect, dialog, expectFitsViewport, expectNoHorizontalOverflow, navigateTo, selectTab } from './fixtures';

// The alert rule dialog's hints for the network alerts fit a phone.

test('network alert hints fit the rule dialog on a phone', async ({ page }) => {
  await navigateTo(page, '/settings');
  await selectTab(page, 'Alerts');
  await page.getByRole('button', { name: /Add Rule/ }).click();
  const d = dialog(page, 'Add Alert Rule');
  const type = d.getByLabel('Event Type');
  for (const [value, hint] of [
    ['InterfaceErrors', 'judged by the Monitoring Thresholds'],
    ['LinkSpeedDrop', 'Wake-on-LAN'],
    ['DuplicateIp', 'Two devices answer for the same IP address.'],
    ['RogueDhcp', 'Needs DHCP alerts set up on the router.'],
    ['UploadAnomaly', 'never checked'],
  ]) {
    await type.selectOption(value);
    const text = d.getByText(hint);
    await expect(text).toBeVisible();
    await expectFitsViewport(page, text, `${value} hint`);
    await expectNoHorizontalOverflow(page);
  }
  await d.getByRole('button', { name: 'Cancel' }).click();
});
