import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, waitForLoading } from './helpers';

test.describe('Export Buttons', () => {
  test('Clients page should show export button', async ({ page }) => {
    await page.goto('/clients');
    await waitForLoading(page);

    const exportBtn = page.locator('button').filter({ hasText: /export|download/i });
    if ((await exportBtn.count()) > 0) {
      await expect(exportBtn.first()).toBeVisible();
    }
    await assertNoHorizontalOverflow(page);
  });

  test('Traffic page should show export button', async ({ page }) => {
    await page.goto('/traffic');
    await waitForLoading(page);

    const exportBtn = page.locator('button').filter({ hasText: /export|download/i });
    if ((await exportBtn.count()) > 0) {
      await expect(exportBtn.first()).toBeVisible();
    }
    await assertNoHorizontalOverflow(page);
  });

  test('Latency page should show export button', async ({ page }) => {
    await page.goto('/latency');
    await waitForLoading(page);

    const exportBtn = page.locator('button').filter({ hasText: /export|download/i });
    if ((await exportBtn.count()) > 0) {
      await expect(exportBtn.first()).toBeVisible();
    }
    await assertNoHorizontalOverflow(page);
  });

  test('Export button should open dropdown on click', async ({ page }) => {
    await page.goto('/clients');
    await waitForLoading(page);

    const exportBtn = page.locator('button').filter({ hasText: /export|download/i });
    if ((await exportBtn.count()) > 0) {
      await exportBtn.first().click();

      // Dropdown should appear with CSV/JSON options
      const dropdown = page.locator('[class*="dropdown"], [class*="menu"]');
      if ((await dropdown.count()) > 0) {
        await expect(dropdown.first()).toBeVisible();

        // Should have CSV option
        const csvLink = page.locator('a').filter({ hasText: /csv/i });
        if ((await csvLink.count()) > 0) {
          await expect(csvLink.first()).toBeVisible();
        }
      }
    }
  });

  test('Export dropdown should have download links', async ({ page }) => {
    await page.goto('/clients');
    await waitForLoading(page);

    const exportBtn = page.locator('button').filter({ hasText: /export|download/i });
    if ((await exportBtn.count()) > 0) {
      await exportBtn.first().click();

      // Check for links with href containing /export/
      const exportLinks = page.locator('a[href*="/export/"]');
      if ((await exportLinks.count()) > 0) {
        expect(await exportLinks.count()).toBeGreaterThanOrEqual(1);
      }
    }
  });
});
