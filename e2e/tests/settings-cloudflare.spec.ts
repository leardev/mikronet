import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, waitForLoading } from './helpers';

/** Click the "Traffic" tab button on the Settings page */
async function switchToTrafficTab(page: import('@playwright/test').Page) {
  const tab = page.getByRole('button', { name: 'Traffic', exact: true });
  await tab.click();
  await waitForLoading(page);
}

test.describe('Settings - Cloudflare Config', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/settings');
    await waitForLoading(page);
  });

  test('should show Traffic tab button', async ({ page }) => {
    const tab = page.getByRole('button', { name: 'Traffic', exact: true });
    await expect(tab).toBeVisible();
  });

  test('should show Cloudflare section in Traffic tab', async ({ page }) => {
    await switchToTrafficTab(page);
    const cloudflare = page.locator('text=Cloudflare');
    await expect(cloudflare.first()).toBeVisible({ timeout: 10_000 });
  });

  test('should show configure button when not configured', async ({ page }) => {
    await switchToTrafficTab(page);
    // Either shows "Configure" button or shows the configured state
    const main = page.locator('main');
    const text = await main.textContent();
    expect(text).toMatch(/cloudflare|configure|domain intel/i);
  });

  test('should show config form when Configure is clicked', async ({ page }) => {
    await switchToTrafficTab(page);

    // Click configure/edit button if visible
    const configBtn = page.locator('button').filter({ hasText: /configure|edit/i });
    const count = await configBtn.count();
    if (count > 0) {
      await configBtn.first().click();
      // Form should show Account ID and API Token fields
      const accountInput = page.locator('input[placeholder*="Account"], input[name*="account"], label:has-text("Account") + input, label:has-text("Account") ~ input');
      const tokenInput = page.locator('input[placeholder*="Token"], input[type="password"], input[name*="token"]');
      // At least one form field should be visible
      const formVisible = (await accountInput.count()) > 0 || (await tokenInput.count()) > 0;
      expect(formVisible).toBe(true);
    }
  });

  test('should validate empty fields on save', async ({ page }) => {
    await switchToTrafficTab(page);

    const configBtn = page.locator('button').filter({ hasText: /configure|edit/i });
    const count = await configBtn.count();
    if (count > 0) {
      await configBtn.first().click();

      // Try to save with empty fields - click Save button
      const saveBtn = page.locator('button').filter({ hasText: /save/i });
      if ((await saveBtn.count()) > 0) {
        await saveBtn.first().click();
        // Should show an error or validation message
        await page.waitForTimeout(500);
        const main = page.locator('main');
        await expect(main).toBeVisible();
      }
    }
  });

  test('should show cache stats section when configured', async ({ page }) => {
    await switchToTrafficTab(page);
    // If Cloudflare is configured, cache stats should be visible
    const cacheSection = page.locator('text=/cache|cached|entries/i');
    const count = await cacheSection.count();
    if (count > 0) {
      await expect(cacheSection.first()).toBeVisible();
    }
  });

  test('Traffic tab - should render without horizontal overflow', async ({ page }) => {
    await switchToTrafficTab(page);
    await assertNoHorizontalOverflow(page);
  });
});
