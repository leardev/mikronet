import { test, expect, expectNoHorizontalOverflow, listRows, navigateTo, sheet } from './fixtures';

test('published services: a list, with the details and visitors in a sheet', async ({ page }) => {
  await navigateTo(page, '/security?tab=services');
  const row = listRows(page, 'Published services').filter({ hasText: 'TCP 443' });
  await expect(row).toContainText('NAS Server');
  await expect(row).toContainText('3 visitors');
  await expectNoHorizontalOverflow(page);
  await row.getByRole('button').tap();
  const details = sheet(page, 'TCP 443 on NAS Server');
  await expect(details).toContainText('Photo gallery');
  await expect(details).toContainText('dsl-24.example.net');
  // The desktop tests mark this service in the meantime
  await expect(details.getByRole('button', { name: /^(Mark as public|Remove public mark)$/ })).toBeVisible();
  await expectNoHorizontalOverflow(page);
  await page.goBack();
  await expect(details).toHaveCount(0);
});
