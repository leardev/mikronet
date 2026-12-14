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

test('the log is tall enough to read, and the page scrolls to its end', async ({ page }) => {
  await navigateTo(page, '/logs');
  const log = page.locator('[class*="_logContainer_"]');
  await expect(log).toBeVisible();
  expect((await log.boundingBox())!.height).toBeGreaterThanOrEqual(393 - 120 - 1);
  const gap = await page.locator('main').evaluate(el => {
    el.scrollTo(0, el.scrollHeight);
    const card = el.querySelector('[class*="_cardFill_"]')!.getBoundingClientRect();
    return { below: el.getBoundingClientRect().bottom - card.bottom, padding: parseFloat(getComputedStyle(el).paddingBottom) };
  });
  expect(Math.abs(gap.below - gap.padding)).toBeLessThanOrEqual(1);
});
