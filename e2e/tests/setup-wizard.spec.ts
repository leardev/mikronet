import { test, expect, navigateTo, openSettingsTab, waitForLoading, type Page } from './fixtures';

// The e2e database has demo devices, so most tests answer GET /devices with an empty list (or one
// device) in the browser, and the setup state as well, so they don't depend on each other. Only
// "Set up later is remembered" saves the state on the server.

type SetupState = 'pending' | 'completed' | 'dismissed';

async function withoutDevices(page: Page) {
  await page.route('**/api/v1/devices', route => (route.request().method() === 'GET' ? route.fulfill({ json: [] }) : route.fallback()));
}

/** Only the first demo device, as if the admin had just added it. */
async function withOneDevice(page: Page) {
  await page.route('**/api/v1/devices', async route => {
    if (route.request().method() !== 'GET') return route.fallback();
    const all = await (await route.fetch()).json();
    await route.fulfill({ json: all.slice(0, 1) });
  });
}

/** Answers the setup state in the browser; returns the states the page saved. */
async function withSetupState(page: Page, state: SetupState): Promise<SetupState[]> {
  const saved: SetupState[] = [];
  await page.route('**/api/v1/settings/setup', async route => {
    if (route.request().method() === 'PUT') {
      const next = route.request().postDataJSON().state as SetupState;
      saved.push(next);
      return route.fulfill({ json: { state: next } });
    }
    return route.fulfill({ json: { state } });
  });
  return saved;
}

const stepHeading = (page: Page, name: string | RegExp) => page.getByRole('heading', { level: 2, name });
const progress = (page: Page) => page.getByRole('list', { name: 'Setup progress' });

test('an admin without devices lands on the guided setup', async ({ page }) => {
  await withoutDevices(page);
  await withSetupState(page, 'pending');
  await page.goto('/');
  await expect(page).toHaveURL(/\/setup$/);
  await expect(stepHeading(page, 'Welcome to MikroNet')).toBeVisible();
  await expect(progress(page).getByRole('listitem')).toHaveCount(5);
  await expect(progress(page).locator('[aria-current="step"]')).toContainText('Welcome');
  await expect(page.getByRole('button', { name: 'Set up later' })).toBeVisible();
});

test('the guided setup stays away once finished or put off', async ({ page }) => {
  await withoutDevices(page);
  await withSetupState(page, 'dismissed');
  await page.goto('/');
  await waitForLoading(page);
  await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible();
  await expect(page).not.toHaveURL(/\/setup/);
});

test('the dashboard shows when the setup state cannot be loaded', async ({ page }) => {
  await withoutDevices(page);
  await page.route('**/api/v1/settings/setup', route => route.fulfill({ status: 500, json: { title: 'Internal Server Error' } }));
  await page.goto('/');
  await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible();
  await expect(page).not.toHaveURL(/\/setup/);
});

test('running the setup again offers Exit setup, which keeps the saved state', async ({ page }) => {
  await withOneDevice(page);
  const saved = await withSetupState(page, 'completed');
  await navigateTo(page, '/setup');
  await page.getByRole('button', { name: 'Exit setup' }).click();
  await expect(page).not.toHaveURL(/\/setup/);
  expect(saved).toEqual([]);
});

test('an admin with devices sees the dashboard, not the setup', async ({ page }) => {
  const setupRequests: string[] = [];
  page.on('request', r => { if (r.url().includes('/api/v1/settings/setup')) setupRequests.push(r.url()); });
  await navigateTo(page, '/');
  await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible();
  await expect(page).not.toHaveURL(/\/setup/);
  expect(setupRequests, 'the setup state is only asked for when there are no devices').toEqual([]);
});

test('a viewer without devices is told an admin has to set up MikroNet', async ({ page, loginAsViewer }) => {
  await withoutDevices(page);
  await withSetupState(page, 'pending');
  await loginAsViewer();
  await expect(page.getByText("MikroNet isn't set up yet")).toBeVisible();
  await expect(page.getByText('An administrator needs to add the first router or switch.', { exact: false })).toBeVisible();
  await expect(page).not.toHaveURL(/\/setup/);
  // The setup page itself is for admins only
  await page.goto('/setup');
  await expect(page).not.toHaveURL(/\/setup/);
  await expect(page.getByText("MikroNet isn't set up yet")).toBeVisible();
});

test('the device step needs a device and shows why a connection test failed', async ({ page }) => {
  await withoutDevices(page);
  await withSetupState(page, 'pending');
  await navigateTo(page, '/setup?step=device');
  await expect(stepHeading(page, 'Add your first device')).toBeVisible();
  const next = page.getByRole('button', { name: 'Next' });
  await expect(next).toBeDisabled();
  await expect(next).toHaveAccessibleDescription('Add a device to continue, or choose Set up later.');

  // The Devices page's own form, with its connection test
  await page.getByRole('button', { name: 'Add Device' }).click();
  await page.getByRole('button', { name: 'RouterOS', exact: true }).click();
  const dialog = page.getByRole('dialog', { name: 'Add RouterOS Device' });
  await expect(dialog).toBeVisible();
  await dialog.getByLabel('Host / IP').fill('127.0.0.1');
  await dialog.getByRole('radio', { name: 'Unencrypted (API)' }).click();
  await dialog.getByLabel('API Port').fill('1');
  await dialog.getByLabel('Password').fill('not-a-real-password');
  await dialog.getByRole('button', { name: 'Test connection' }).click();
  const failure = dialog.getByRole('alert');
  await expect(failure).toBeVisible({ timeout: 20_000 });
  await expect(failure).toContainText(/Connection refused|Couldn't|timed out|No route/i);
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog).toBeHidden();
  await expect(next).toBeDisabled();
});

test('optional steps can be skipped, focus follows each step, and finishing is saved', async ({ page }) => {
  await withOneDevice(page);
  const saved = await withSetupState(page, 'pending');
  await navigateTo(page, '/setup');

  await page.getByRole('button', { name: 'Get started' }).click();
  await expect(stepHeading(page, 'Add your first device')).toBeFocused();
  await expect(page.getByRole('list', { name: 'Added devices' }).getByRole('listitem')).toHaveCount(1);

  await page.getByRole('button', { name: 'Next' }).click();
  await expect(stepHeading(page, /Turn on the world map/)).toBeFocused();
  await expect(page.getByLabel('IPinfo token')).toBeVisible();
  await page.getByRole('button', { name: /^(Skip for now|Next)$/ }).click();

  await expect(stepHeading(page, /Get alerts/)).toBeFocused();
  await expect(page.getByRole('link', { name: 'Open alert settings' })).toHaveAttribute('href', '/settings?tab=alerts');
  // A new tab, so the setup stays where it is
  await expect(page.getByRole('link', { name: 'Open alert settings' })).toHaveAttribute('target', '_blank');

  // The browser's Back goes to the step before, as does the page's Back button
  await page.goBack();
  await expect(stepHeading(page, /Turn on the world map/)).toBeVisible();
  await page.getByRole('button', { name: /^(Skip for now|Next)$/ }).click();
  await expect(stepHeading(page, /Get alerts/)).toBeFocused();
  await page.getByRole('button', { name: 'Back' }).click();
  await expect(stepHeading(page, /Turn on the world map/)).toBeFocused();
  await page.getByRole('button', { name: /^(Skip for now|Next)$/ }).click();
  await page.getByRole('button', { name: 'Next' }).click();

  await expect(stepHeading(page, "You're all set")).toBeFocused();
  await expect(page.getByText('1 added')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Set up later' })).toHaveCount(0);
  await page.getByRole('button', { name: 'Finish and open Dashboard' }).click();
  await expect(page).not.toHaveURL(/\/setup/);
  await expect(page.getByText('Setup complete')).toBeVisible();
  expect(saved).toEqual(['completed']);
});

test('the last step asks for a device before finishing', async ({ page }) => {
  await withoutDevices(page);
  await withSetupState(page, 'pending');
  await navigateTo(page, '/setup?step=done');
  await expect(page.getByRole('button', { name: 'Finish and open Dashboard' })).toBeDisabled();
  await expect(page.getByRole('button', { name: 'Finish and open Devices' })).toBeDisabled();
  await page.getByRole('status').filter({ hasText: 'No device yet' }).getByRole('button', { name: 'Add a device' }).click();
  await expect(stepHeading(page, 'Add your first device')).toBeFocused();
});

test('Settings → General opens the guided setup again', async ({ page }) => {
  await openSettingsTab(page, 'General');
  await page.getByRole('button', { name: 'Run setup again' }).click();
  await expect(page).toHaveURL(/\/setup$/);
  await expect(stepHeading(page, 'Welcome to MikroNet')).toBeVisible();
});

// The only test that changes the server's setup state: it puts the previous state back afterwards
test('Set up later is remembered on the server', async ({ page, request, authHeaders }) => {
  const headers = await authHeaders('admin');
  const before = (await (await request.get('/api/v1/settings/setup', { headers })).json()).state;
  expect((await request.put('/api/v1/settings/setup', { headers, data: { state: 'pending' } })).ok()).toBe(true);
  try {
    await withoutDevices(page);
    await page.goto('/');
    await expect(page).toHaveURL(/\/setup$/);

    await page.getByRole('button', { name: 'Set up later' }).click();
    await expect(page).not.toHaveURL(/\/setup/);
    await expect(page.getByText('Setup put off.', { exact: false })).toBeVisible();

    await page.reload();
    await waitForLoading(page);
    await expect(page.getByRole('heading', { name: 'Dashboard' })).toBeVisible();
    await expect(page).not.toHaveURL(/\/setup/);
    const state = await (await request.get('/api/v1/settings/setup', { headers })).json();
    expect(state.state).toBe('dismissed');
  } finally {
    await request.put('/api/v1/settings/setup', { headers, data: { state: before } });
  }
});
