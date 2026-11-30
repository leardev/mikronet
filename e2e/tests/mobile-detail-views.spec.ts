import type { Page } from '@playwright/test';
import {
  test,
  expect,
  clickSettingsTab,
  expectAllFitViewport,
  expectFitsViewport,
  expectNoHorizontalOverflow,
  navigateTo,
} from './fixtures';

const tableRows = (page: Page) => page.locator('table tbody tr');

async function openFirstClient(page: Page) {
  await navigateTo(page, '/clients');
  await tableRows(page).first().click();
}

/** A detail tab, rendered either as a real tab or as a plain button. */
const detailTab = (page: Page, name: string) =>
  page.getByRole('tab', { name }).or(page.locator('button').filter({ hasText: name }));

test.describe('client detail', () => {
  test('panel stacks above the table', async ({ page }) => {
    await openFirstClient(page);
    const panel = page.locator("[class*='detail'], [class*='panel']");
    if ((await panel.count()) > 0) await expectFitsViewport(page, panel.first(), 'Panel');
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
  test('panel stacks', async ({ page }) => {
    await navigateTo(page, '/traffic');
    if ((await tableRows(page).count()) > 0) {
      await tableRows(page).first().click();
      await page.waitForTimeout(500);
      await expectNoHorizontalOverflow(page);
    }
  });

  test('ports section does not overflow', async ({ page }) => {
    await navigateTo(page, '/traffic');
    if ((await tableRows(page).count()) > 0) {
      await tableRows(page).first().click();
      await expectNoHorizontalOverflow(page);
    }
  });

  test('destinations fit the viewport', async ({ page }) => {
    await navigateTo(page, '/traffic');
    if ((await tableRows(page).count()) > 0) {
      await tableRows(page).first().click();
      const destinations = page.locator("[class*='destination']");
      if ((await destinations.count()) > 0) await expectFitsViewport(page, destinations.first(), 'Destinations');
    }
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
    await clickSettingsTab(page, 'Data Retention');
    const purgeButton = page.locator('button').filter({ hasText: /purge/i });
    if ((await purgeButton.count()) > 0) {
      await purgeButton.first().click();
      await expectNoHorizontalOverflow(page);
    }
  });

  test('UniFi controller inputs use the available width', async ({ page }) => {
    await navigateTo(page, '/settings');
    await clickSettingsTab(page, 'Devices');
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
    if ((await tableRows(page).count()) > 0) {
      await tableRows(page).first().click();
      await page.waitForTimeout(300);
      await expectAllFitViewport(page, page.locator("[class*='detail'] [class*='col'], [class*='detail'] > div"), 'Column', 3);
    }
  });

  test('summary stats fit', async ({ page }) => {
    await navigateTo(page, '/map');
    if ((await tableRows(page).count()) > 0) {
      await tableRows(page).first().click();
      await page.waitForTimeout(300);
      await expectNoHorizontalOverflow(page);
    }
  });
});
