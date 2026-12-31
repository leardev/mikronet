import { test, expect, expectNoHorizontalOverflow, navigateTo } from './fixtures';
import { CHANGE, alertLink } from './watchdog-link';

test("an alert's link scrolls to the change once, not again for another target", async ({ page }) => {
  // Enough targets that the changes start below the screen
  await navigateTo(page, await alertLink(page, { hoursAgo: 30, targets: 20 }));
  await expect(page.getByText(CHANGE)).toBeInViewport();
  await expectNoHorizontalOverflow(page);

  const row = page.getByRole('row').filter({ hasText: 'host1.example.com' });
  await row.scrollIntoViewIfNeeded();
  await row.getByRole('cell').first().tap();
  await expect(page).toHaveURL(/target=00000000-0000-0000-0000-000000000001/);
  await expect(page.getByText('No changes recorded')).toBeAttached();
  await expect(row).toBeInViewport();
});
