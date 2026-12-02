import type { Page } from '@playwright/test';
import {
  test,
  expect,
  selectTab,
  expectAllFitViewport,
  expectFitsViewport,
  expectNoHorizontalOverflow,
  listRows,
  navigateTo,
  rowButton,
  sheet,
} from './fixtures';

async function openFirstClient(page: Page) {
  await navigateTo(page, '/clients');
  await rowButton(listRows(page, 'Clients').first()).click();
  await expect(sheet(page)).toBeVisible();
}

/** A detail tab, rendered either as a real tab or as a plain button. */
const detailTab = (page: Page, name: string) =>
  sheet(page).getByRole('tab', { name }).or(sheet(page).locator('button').filter({ hasText: name }));

test.describe('client detail', () => {
  test('opens as a full-screen sheet', async ({ page }) => {
    await openFirstClient(page);
    await expectFitsViewport(page, sheet(page), 'Sheet');
    await expect(sheet(page).getByRole('button', { name: 'Back' })).toBeInViewport();
  });

  test('overview tab shows client info', async ({ page }) => {
    await openFirstClient(page);
    await expect(page.locator("[class*='detail'], [class*='grid']").first()).toBeVisible();
    await expectNoHorizontalOverflow(page);
  });

  test('overview tab has name and icon editing', async ({ page }) => {
    await openFirstClient(page);
    const editInput = page.locator('input, [contenteditable]');
    if ((await editInput.count()) > 0) await expect(editInput.first()).toBeVisible();

    const iconGrid = page.locator("[class*='icon']");
    if ((await iconGrid.count()) > 0) await expectFitsViewport(page, iconGrid.first(), 'Icon grid');
  });

  test('traffic tab shows the application breakdown', async ({ page }) => {
    await openFirstClient(page);
    const tab = detailTab(page, 'Traffic');
    if ((await tab.count()) > 0) {
      await tab.first().click();
      await expectNoHorizontalOverflow(page);
    }
  });

  test('destinations tab shows top destinations', async ({ page }) => {
    await openFirstClient(page);
    const tab = detailTab(page, 'Destinations');
    if ((await tab.count()) > 0) {
      await tab.first().click();
      const cards = page.locator("[class*='destination'], [class*='card']");
      if ((await cards.count()) > 0) await expectFitsViewport(page, cards.first(), 'Destination card');
    }
  });

  test('sessions tab shows connection history', async ({ page }) => {
    await openFirstClient(page);
    const tab = detailTab(page, 'Sessions');
    if ((await tab.count()) > 0) {
      await tab.first().click();
      await expectNoHorizontalOverflow(page);
    }
  });
});

test.describe('traffic app detail', () => {
  async function openFirstApp(page: Page) {
    await navigateTo(page, '/traffic');
    await rowButton(listRows(page, 'Applications').first()).click();
    await expect(sheet(page)).toBeVisible();
  }

  test('opens as a full-screen sheet', async ({ page }) => {
    await openFirstApp(page);
    await expectFitsViewport(page, sheet(page), 'Sheet');
    await expectNoHorizontalOverflow(page);
  });

  test('destinations fit the viewport', async ({ page }) => {
    await openFirstApp(page);
    const destinations = sheet(page).locator("[class*='destination']");
    if ((await destinations.count()) > 0) await expectFitsViewport(page, destinations.first(), 'Destinations');
  });

  test("the phone's Back button closes it", async ({ page }) => {
    await openFirstApp(page);
    await page.goBack();
    await expect(sheet(page)).toHaveCount(0);
    await expect(page).toHaveURL(/\/traffic$/);
  });
});

test.describe('settings detail', () => {
  test('device edit modal fits the viewport', async ({ page }) => {
    await navigateTo(page, '/settings');
    expect((await page.locator('main').textContent()) ?? '').toContain('Main Router');

    const editButton = page.locator('button').filter({ hasText: /edit/i });
    if ((await editButton.count()) > 0) {
      await editButton.first().click();
      const modal = page.locator("[class*='modal'], [role='dialog']");
      if ((await modal.count()) > 0) await expectFitsViewport(page, modal.first(), 'Modal');
    }
  });

  test('data retention purge confirmation fits', async ({ page }) => {
    await navigateTo(page, '/settings');
    await selectTab(page, 'Data Retention');
    const purgeButton = page.locator('button').filter({ hasText: /purge/i });
    if ((await purgeButton.count()) > 0) {
      await purgeButton.first().click();
      await expectNoHorizontalOverflow(page);
    }
  });

  test('UniFi controller inputs use the available width', async ({ page }) => {
    await navigateTo(page, '/settings');
    await selectTab(page, 'Devices');
    await page.getByRole('button', { name: 'Add Device' }).click();
    await page.getByRole('button', { name: 'UniFi Controller' }).click();
    const inputs = page.getByRole('dialog', { name: 'Add UniFi Controller' }).locator('input, select');
    const viewport = page.viewportSize()!;
    const count = Math.min(await inputs.count(), 3);
    for (let i = 0; i < count; i++) {
      const box = await inputs.nth(i).boundingBox();
      if (box && box.width > 0)
        expect(box.width, `Input ${i} width ${box.width} is less than 40% of viewport`).toBeGreaterThanOrEqual(
          viewport.width * 0.4,
        );
    }
  });
});

test.describe('map country detail', () => {
  test('columns stack', async ({ page }) => {
    await navigateTo(page, '/map');
    await rowButton(listRows(page, 'Countries').first()).click();
    await page.waitForTimeout(300);
    await expectAllFitViewport(page, page.locator("[class*='detail'] [class*='col'], [class*='detail'] > div"), 'Column', 3);
  });

  test('summary stats fit', async ({ page }) => {
    await navigateTo(page, '/map');
    await rowButton(listRows(page, 'Countries').first()).click();
    await page.waitForTimeout(300);
    await expectNoHorizontalOverflow(page);
  });
});
