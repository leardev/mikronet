import type { Page } from '@playwright/test';
import {
  test,
  expect,
  clickSettingsTab,
  expectFitsViewport,
  expectNoHorizontalOverflow,
  expectPageRendered,
  navigateTo,
} from './fixtures';

const settingsTab = (page: Page, name: string) => page.getByRole('tab', { name, exact: true });

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/settings');
});

test('renders without horizontal overflow', async ({ page }) => {
  await expectNoHorizontalOverflow(page);
});

test('renders page content', async ({ page }) => {
  await expectPageRendered(page);
});

test('displays the page title', async ({ page }) => {
  expect((await page.locator('header').textContent()) ?? '').toContain('Settings');
});

test('shows the settings tabs', async ({ page }) => {
  await expect(page.locator("[role='tablist'], [class*='tab']").first()).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('switches between tabs', async ({ page }) => {
  for (const name of ['Devices', 'Traffic', 'Data Retention', 'UniFi Integration']) {
    if ((await settingsTab(page, name).count()) > 0) {
      await clickSettingsTab(page, name);
      await expectPageRendered(page);
    }
  }
});

test('Devices tab shows the device list', async ({ page }) => {
  if ((await settingsTab(page, 'Devices').count()) > 0) await clickSettingsTab(page, 'Devices');
  expect((await page.locator('main').textContent()) ?? '').toContain('Main Router');
});

test('Devices tab opens the add device modal', async ({ page }) => {
  if ((await settingsTab(page, 'Devices').count()) > 0) await clickSettingsTab(page, 'Devices');

  const addButton = page.locator('button').filter({ hasText: /add/i });
  if ((await addButton.count()) === 0) return;
  await addButton.first().click();
  await page.waitForTimeout(500);

  const modal = page.locator("[class*='modal'], [role='dialog']");
  if ((await modal.count()) === 0) return;

  await expect(modal.first()).toBeVisible();
  expect(await modal.first().locator('input').count()).toBeGreaterThan(0);
  await expectFitsViewport(page, modal.first(), 'Modal');
});

test('Data Retention tab shows retention inputs', async ({ page }) => {
  await clickSettingsTab(page, 'Data Retention');
  await expect(page.locator("input[type='number']").first()).toHaveValue(/^\d+$/);
});

test('Data Retention tab shows purge buttons', async ({ page }) => {
  await clickSettingsTab(page, 'Data Retention');
  await expect(page.locator('button').filter({ hasText: /purge|reset/i }).first()).toBeVisible();
});

test('Traffic tab shows the DNS enrichment toggle', async ({ page }) => {
  await clickSettingsTab(page, 'Traffic');
  await expect(page.locator("[class*='switch'], [role='switch'], input[type='checkbox']").first()).toBeVisible();
});

for (const tab of ['General', 'Modules', 'Authentication', 'Alerts', 'Audit Log']) {
  test(`${tab} tab fits the screen`, async ({ page }) => {
    await clickSettingsTab(page, tab);
    await expect(settingsTab(page, tab)).toHaveAttribute('aria-selected', 'true');
    await expectNoHorizontalOverflow(page);
  });
}

test('UniFi controller dialog fits the screen', async ({ page }) => {
  await clickSettingsTab(page, 'Devices');
  await page.getByRole('button', { name: 'Add Device' }).click();
  await page.getByRole('button', { name: 'UniFi Controller' }).click();
  await expect(page.getByRole('dialog', { name: 'Add UniFi Controller' })).toBeVisible();
  await expectNoHorizontalOverflow(page);
});
