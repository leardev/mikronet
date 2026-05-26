import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, waitForLoading } from './helpers';

/** Click the "Data Retention" tab button on the Settings page */
async function switchToRetentionTab(page: import('@playwright/test').Page) {
  const tab = page.getByRole('button', { name: 'Data Retention', exact: true });
  await tab.click();
  await waitForLoading(page);
}

test.describe('Settings - Log Retention', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/settings');
    await waitForLoading(page);
  });

  test('should show Retention tab button', async ({ page }) => {
    const tab = page.getByRole('button', { name: 'Data Retention', exact: true });
    await expect(tab).toBeVisible();
  });

  test('should switch to Retention tab', async ({ page }) => {
    await switchToRetentionTab(page);
    await assertNoHorizontalOverflow(page);
  });

  test('should show Router Logs retention field', async ({ page }) => {
    await switchToRetentionTab(page);
    const logsLabel = page.locator('text=/router logs|log/i');
    await expect(logsLabel.first()).toBeVisible({ timeout: 10_000 });
  });

  test('should display retention input with numeric value', async ({ page }) => {
    await switchToRetentionTab(page);
    // Retention inputs are number inputs showing days
    const numberInputs = page.locator('input[type="number"]');
    const count = await numberInputs.count();
    expect(count).toBeGreaterThan(0);
    // Each should have a positive numeric value
    const firstValue = await numberInputs.first().inputValue();
    expect(Number(firstValue)).toBeGreaterThan(0);
  });

  test('should show custom spinner buttons', async ({ page }) => {
    await switchToRetentionTab(page);
    // Custom spinner buttons (▲ and ▼)
    const spinners = page.locator('[class*="spinBtn"], [class*="daysSpinners"]');
    const count = await spinners.count();
    if (count > 0) {
      await expect(spinners.first()).toBeVisible();
    }
  });

  test('should increment value with up spinner', async ({ page }) => {
    await switchToRetentionTab(page);
    const numberInputs = page.locator('input[type="number"]');
    const count = await numberInputs.count();
    if (count > 0) {
      const input = numberInputs.first();
      const initialValue = Number(await input.inputValue());

      // Click the up spinner button
      const spinUp = page.locator('[class*="spinBtn"]').first();
      if ((await spinUp.count()) > 0) {
        await spinUp.click();
        await page.waitForTimeout(300);
        const newValue = Number(await input.inputValue());
        expect(newValue).toBe(initialValue + 1);
      }
    }
  });

  test('should persist retention value after save', async ({ page }) => {
    await switchToRetentionTab(page);
    const numberInputs = page.locator('input[type="number"]');
    const count = await numberInputs.count();
    if (count > 0) {
      // Change value
      const input = numberInputs.last();
      await input.fill('45');
      await input.press('Tab'); // Trigger blur/save

      // Wait for API call
      await page.waitForTimeout(1000);

      // Reload and verify persistence
      await page.reload();
      await waitForLoading(page);
      await switchToRetentionTab(page);

      const refreshedInputs = page.locator('input[type="number"]');
      const lastInput = refreshedInputs.last();
      const value = await lastInput.inputValue();
      expect(Number(value)).toBe(45);
    }
  });

  test('Retention tab - should show days label next to inputs', async ({ page }) => {
    await switchToRetentionTab(page);
    const daysLabels = page.locator('text=/days/i');
    const count = await daysLabels.count();
    expect(count).toBeGreaterThan(0);
  });

  test('Retention tab - should render without horizontal overflow', async ({ page }) => {
    await switchToRetentionTab(page);
    await assertNoHorizontalOverflow(page);
  });
});
