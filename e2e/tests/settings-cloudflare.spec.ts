import { test, expect, selectTab, expectNoHorizontalOverflow, expectPageRendered, navigateTo } from './fixtures';
import type { Page } from '@playwright/test';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/settings');
});

test('shows the Traffic tab', async ({ page }) => {
  await expect(page.getByRole('tab', { name: 'Traffic', exact: true })).toBeVisible();
});

test('shows the Cloudflare section', async ({ page }) => {
  await selectTab(page, 'Traffic');
  await expect(page.locator('text=Cloudflare').first()).toBeVisible();
});

test('shows the configure button when not configured', async ({ page }) => {
  await selectTab(page, 'Traffic');
  expect((await page.locator('main').textContent()) ?? '').toMatch(/cloudflare|configure|domain intel/i);
});

test('shows the config form when configure is clicked', async ({ page }) => {
  await selectTab(page, 'Traffic');
  const configButton = page.locator('button').filter({ hasText: /configure/i });
  if ((await configButton.count()) > 0) {
    await configButton.first().click();
    const inputs = page.locator("input[placeholder*='Account'], input[placeholder*='API'], input[placeholder*='Token']");
    if ((await inputs.count()) === 0) expect(await page.locator('input').count()).toBeGreaterThan(0);
  }
});

test('validates empty fields on save', async ({ page }) => {
  await selectTab(page, 'Traffic');
  const configButton = page.locator('button').filter({ hasText: /configure/i });
  if ((await configButton.count()) > 0) {
    await configButton.first().click();
    const saveButton = page.locator('button').filter({ hasText: /save/i });
    if ((await saveButton.count()) > 0) {
      await saveButton.first().click();
      await expectPageRendered(page);
    }
  }
});

test('shows cache stats or the configure button', async ({ page }) => {
  await selectTab(page, 'Traffic');
  expect((await page.locator('main').textContent()) ?? '').toMatch(/cache|cached|entries|cloudflare|configure/i);
});

test('renders without horizontal overflow', async ({ page }) => {
  await selectTab(page, 'Traffic');
  await expectNoHorizontalOverflow(page);
});

test.describe('when Cloudflare refuses lookups', () => {
  const config = (pause: boolean) => ({
    configured: true,
    accountId: 'e2e-account',
    enabled: true,
    createdAt: '2026-01-01T00:00:00Z',
    lookupsPausedUntil: pause ? new Date(Date.now() + 3_600_000).toISOString() : null,
    lookupsPausedReason: pause ? "The account's Intel lookup quota is used up. Check the Intel plan and usage in Cloudflare." : null,
  });

  // The header row of the setting: its label and the status chip
  const card = (page: Page) => page.locator('div').filter({ has: page.getByText('Domain Categorization', { exact: true }) }).last();

  async function mockConfig(page: Page, pause: boolean) {
    await page.route('**/api/v1/cloudflare/config', route =>
      route.request().method() === 'GET' ? route.fulfill({ json: config(pause) }) : route.fallback());
    await page.route('**/api/v1/cloudflare/cache/stats', route => route.fulfill({ json: { total: 0, expired: 0, valid: 0 } }));
    await navigateTo(page, '/settings');
    await selectTab(page, 'Traffic');
  }

  test('shows Paused and the reason', async ({ page }) => {
    await mockConfig(page, true);
    await expect(card(page).getByText('Paused', { exact: true })).toBeVisible();
    const notice = page.getByRole('status').filter({ hasText: 'Cloudflare is refusing lookups' });
    await expect(notice).toContainText('quota is used up');
    await expect(notice).toContainText('tries again at');
    await expect(notice).toContainText('built-in list');
  });

  test('shows Active without a pause', async ({ page }) => {
    await mockConfig(page, false);
    await expect(card(page).getByText('Active', { exact: true })).toBeVisible();
    await expect(page.getByText('Cloudflare is refusing lookups')).toHaveCount(0);
  });

  test('a failed connection test says why', async ({ page }) => {
    await mockConfig(page, false);
    await page.route('**/api/v1/cloudflare/config/test', route =>
      route.fulfill({ json: { success: false, error: "The account's Intel lookup quota is used up. Check the Intel plan and usage in Cloudflare." } }));
    await page.getByRole('button', { name: 'Edit' }).click();
    await page.getByLabel('API Token').fill('e2e-token');
    await page.getByRole('button', { name: 'Test Connection' }).click();
    await expect(page.getByRole('alert').filter({ hasText: 'Connection failed' })).toContainText('quota is used up');
  });
});
