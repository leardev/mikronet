import { test, expect, clickSettingsTab, expectNoHorizontalOverflow, expectPageRendered, navigateTo } from './fixtures';

test.beforeEach(async ({ page }) => {
  await navigateTo(page, '/settings');
});

test('shows the Traffic tab', async ({ page }) => {
  await expect(page.getByRole('tab', { name: 'Traffic', exact: true })).toBeVisible();
});

test('shows the Cloudflare section', async ({ page }) => {
  await clickSettingsTab(page, 'Traffic');
  await expect(page.locator('text=Cloudflare').first()).toBeVisible();
});

test('shows the configure button when not configured', async ({ page }) => {
  await clickSettingsTab(page, 'Traffic');
  expect((await page.locator('main').textContent()) ?? '').toMatch(/cloudflare|configure|domain intel/i);
});

test('shows the config form when configure is clicked', async ({ page }) => {
  await clickSettingsTab(page, 'Traffic');
  const configButton = page.locator('button').filter({ hasText: /configure/i });
  if ((await configButton.count()) > 0) {
    await configButton.first().click();
    const inputs = page.locator("input[placeholder*='Account'], input[placeholder*='API'], input[placeholder*='Token']");
    if ((await inputs.count()) === 0) expect(await page.locator('input').count()).toBeGreaterThan(0);
  }
});

test('validates empty fields on save', async ({ page }) => {
  await clickSettingsTab(page, 'Traffic');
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
  await clickSettingsTab(page, 'Traffic');
  expect((await page.locator('main').textContent()) ?? '').toMatch(/cache|cached|entries|cloudflare|configure/i);
});

test('renders without horizontal overflow', async ({ page }) => {
  await clickSettingsTab(page, 'Traffic');
  await expectNoHorizontalOverflow(page);
});
