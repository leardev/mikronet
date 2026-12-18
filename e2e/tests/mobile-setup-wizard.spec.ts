import { test, expect, expectNoHorizontalOverflow, type Page } from './fixtures';

// As in setup-wizard.spec.ts, the devices and the setup state are answered in the browser.
async function firstRun(page: Page) {
  await page.route('**/api/v1/devices', route => (route.request().method() === 'GET' ? route.fulfill({ json: [] }) : route.fallback()));
  await page.route('**/api/v1/settings/setup', route =>
    route.fulfill({ json: { state: route.request().method() === 'PUT' ? route.request().postDataJSON().state : 'pending' } }));
}

test('the guided setup fits the phone and says which step it is on', async ({ page }) => {
  await firstRun(page);
  await page.goto('/');
  await expect(page).toHaveURL(/\/setup$/);
  await expect(page.getByText('Step 1 of 5: Welcome')).toBeVisible();
  await expect(page.getByRole('heading', { level: 2, name: 'Welcome to MikroNet' })).toBeVisible();
  await expectNoHorizontalOverflow(page);

  const start = page.getByRole('button', { name: 'Get started' });
  const later = page.getByRole('button', { name: 'Set up later' });
  await expect(later).toBeVisible();
  for (const button of [start, later]) {
    // The app's touch-target height for buttons (ui.module.css)
    expect((await button.boundingBox())?.height ?? 0, 'touch target height').toBeGreaterThanOrEqual(40);
  }

  await start.click();
  await expect(page.getByText('Step 2 of 5: First device')).toBeVisible();
  await expect(page.getByRole('heading', { level: 2, name: 'Add your first device' })).toBeFocused();
  await expect(page.getByText('Add a device to continue, or choose Set up later.')).toBeVisible();
  await expectNoHorizontalOverflow(page);

  await page.getByRole('button', { name: 'Back' }).click();
  await expect(page.getByText('Step 1 of 5: Welcome')).toBeVisible();
});
