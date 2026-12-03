import { PAGES, bottomNav, expect, expectFitsViewport, expectNoHorizontalOverflow, listRows, navigateTo, rowButton, sheet, test } from './fixtures';

// iPhone 15 held sideways: wider than the 767px breakpoint, but still a phone
test.use({ viewport: { width: 852, height: 393 } });

for (const [name, path] of PAGES) {
  test(`${name} uses the mobile layout`, async ({ page }) => {
    await navigateTo(page, path);
    await expect(bottomNav(page)).toBeVisible();
    await expect(page.locator('aside')).toHaveCount(0);
    await expectNoHorizontalOverflow(page);
  });
}

test('a client opens as a full-screen sheet on every tab', async ({ page }) => {
  await navigateTo(page, '/clients');
  await rowButton(listRows(page, 'Clients').first()).click();
  await expectFitsViewport(page, sheet(page), 'Sheet');
  for (const tab of ['Overview', 'Traffic', 'Details', 'Sessions']) {
    await sheet(page).getByRole('tab', { name: tab }).click();
    await expectNoHorizontalOverflow(page);
  }
});
