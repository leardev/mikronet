import type { Page } from '@playwright/test';
import { test, expect, selectTab, expectNoHorizontalOverflow, navigateTo, waitForLoading } from './fixtures';

/** The first retention input, once the settings query has populated it. */
async function loadedRetentionInput(page: Page) {
  const input = page.locator("input[type='number']").first();
  await expect(input).toHaveValue(/^\d+$/);
  return input;
}

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/settings');
});

test('shows the Data Retention tab', async ({ page }) => {
  await expect(page.getByRole('tab', { name: 'Data Retention', exact: true })).toBeVisible();
});

test('switches to the Data Retention tab', async ({ page }) => {
  await selectTab(page, 'Data Retention');
  await expectNoHorizontalOverflow(page);
});

test('shows the router logs retention field', async ({ page }) => {
  await selectTab(page, 'Data Retention');
  await expect(page.locator('main')).toContainText(/router logs|log/i);
});

test('displays a retention input with a positive number', async ({ page }) => {
  await selectTab(page, 'Data Retention');
  const value = await (await loadedRetentionInput(page)).inputValue();
  expect(Number.parseInt(value, 10), `Expected positive number, got '${value}'`).toBeGreaterThan(0);
});

test('shows custom spinner buttons', async ({ page }) => {
  await selectTab(page, 'Data Retention');
  await expect(page.locator("button[aria-label='Increase'], button[aria-label='Decrease']").first()).toBeVisible();
});

test('increments the value with the up spinner', async ({ page }) => {
  await selectTab(page, 'Data Retention');
  const input = await loadedRetentionInput(page);
  const before = Number.parseInt(await input.inputValue(), 10);

  await page.locator("button[aria-label='Increase']").first().click();

  await expect(input).toHaveValue(String(before + 1));
});

test('persists the retention value after save', async ({ page }) => {
  await selectTab(page, 'Data Retention');
  // A field no other test writes: the stepper tests change theirs while this one runs in parallel
  const input = page.getByRole('spinbutton', { name: 'Icon Cache' });
  await expect(input).toHaveValue(/^\d+$/);

  await input.fill('45');
  await input.press('Tab');
  await page.waitForTimeout(1000);

  await page.reload();
  await waitForLoading(page);
  await selectTab(page, 'Data Retention');

  await expect(input).toHaveValue('45');
});

test('shows the days label', async ({ page }) => {
  await selectTab(page, 'Data Retention');
  await expect(page.locator('main')).toContainText(/days/i);
});

test('renders without horizontal overflow', async ({ page }) => {
  await selectTab(page, 'Data Retention');
  await expectNoHorizontalOverflow(page);
});
