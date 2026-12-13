import { test, expect, navigateTo, tableRows } from './fixtures';

// Rows that open something on click have a button for the keyboard
for (const { path, opened } of [
  { path: '/security', opened: 'Evidence' },
  { path: '/traffic', opened: 'Ports & Protocols' },
  { path: '/map', opened: 'Share of Total' },
]) {
  test(`${path}: a row opens and closes with the keyboard`, async ({ page }) => {
    await navigateTo(page, path);
    const row = tableRows(page).getByRole('button', { expanded: false }).first();
    await expect(row).toBeVisible();
    const name = await row.innerText();
    const button = tableRows(page).getByRole('button', { name, exact: true }).first();
    await button.focus();
    await page.keyboard.press('Enter');
    await expect(button).toHaveAttribute('aria-expanded', 'true');
    await expect(page.locator('main')).toContainText(opened);
    await button.focus();
    await page.keyboard.press('Enter');
    await expect(page.locator('main')).not.toContainText(opened);
  });
}
