import { test, expect, expectNoHorizontalOverflow, listRows, navigateTo } from './fixtures';

test('active filters show as chips that clear them; an excluded value reads as "not"', async ({ page }) => {
  await navigateTo(page, '/connections?protocol=!UDP');
  const chip = page.getByRole('button', { name: 'Remove filter Protocol: not UDP' });
  await expect(chip).toBeVisible();
  await chip.click();
  await expect(chip).toHaveCount(0);
  await expect(page).not.toHaveURL(/protocol=/);
  // Several excluded values must not read like included ones
  await navigateTo(page, '/connections?application=!DNS,!Steam');
  await expect(page.getByRole('button', { name: 'Remove filter not 2 apps' })).toBeVisible();
});

test('focus mode is desktop only: a shared link opens the normal page', async ({ page }) => {
  await navigateTo(page, '/connections?focus=1');
  await expect(page.getByRole('list', { name: 'Connections' })).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole('navigation', { name: 'Traffic views' })).toBeVisible();
  await expect(page.getByRole('button', { name: /focus/i })).toHaveCount(0);
});

test('incoming connections are marked, and the direction filter shows as a chip', async ({ page }) => {
  await navigateTo(page, '/connections?direction=in');
  const rows = listRows(page, 'Connections');
  await expect(rows).toHaveCount(1);
  await expect(rows.first()).toContainText('dsl-24.example.net');
  await expect(rows.first().getByText('Incoming', { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Remove filter Direction: Incoming' }).click();
  await expect.poll(() => rows.count()).toBeGreaterThan(1);
});

test('says how many flows are missing when there are too many', async ({ page }) => {
  await page.route('**/api/v1/connections/active*', async route => {
    const response = await route.fetch();
    await route.fulfill({ response, headers: { ...response.headers(), 'x-unlisted-connections': '1234' } });
  });
  await navigateTo(page, '/connections');
  await expect(page.getByText("1,234 more open flows aren't listed")).toBeVisible();
  await expectNoHorizontalOverflow(page);
});
