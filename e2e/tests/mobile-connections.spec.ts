import { test, expect, navigateTo } from './fixtures';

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
