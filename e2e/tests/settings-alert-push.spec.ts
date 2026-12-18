import type { Page } from '@playwright/test';
import { test, expect, dialog, openSettingsTab } from './fixtures';

// The settings and test endpoints are answered here: the saved settings are shared with other tests, and
// a test message must never reach a real push service.
async function stubChannels(page: Page, saved: Record<string, string>, onPut?: (body: Record<string, string>) => { status: number; json?: unknown }) {
  const puts: Record<string, string>[] = [];
  const tests: string[] = [];
  await page.route('**/api/v1/alerts/settings', (route) => {
    if (route.request().method() !== 'PUT') return route.fulfill({ json: saved });
    const body = route.request().postDataJSON() as Record<string, string>;
    puts.push(body);
    const answer = onPut?.(body) ?? { status: 204 };
    return answer.json === undefined ? route.fulfill({ status: answer.status }) : route.fulfill({ status: answer.status, json: answer.json });
  });
  await page.route('**/api/v1/alerts/test', (route) => {
    const channel = (route.request().postDataJSON() as { channel: string }).channel;
    tests.push(channel);
    return route.fulfill({ json: { message: `Test alert sent via ${channel === 'Ntfy' ? 'ntfy' : channel}` } });
  });
  return { puts, tests };
}

test('alerts: ntfy, Gotify and Pushover sections save and test', async ({ page }) => {
  const { puts, tests } = await stubChannels(page, { 'alert.ntfy.topic': '***', 'alert.gotify.url': 'https://gotify.example.org', 'alert.gotify.token': '***' });
  await openSettingsTab(page, 'Alerts');

  await page.getByRole('button', { name: 'ntfy', exact: true }).click();
  await expect(page.getByLabel('Topic')).toHaveValue('***');
  await page.getByLabel('Server URL').fill('https://ntfy.example.org');
  await page.getByLabel('Topic').fill('mikronet-e2e');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect.poll(() => puts.length).toBe(1);
  expect(puts[0]).toMatchObject({ 'alert.ntfy.url': 'https://ntfy.example.org', 'alert.ntfy.topic': 'mikronet-e2e', 'alert.gotify.token': '***' });
  await page.getByRole('button', { name: 'Test', exact: true }).click();
  await expect(page.getByText('Test alert sent via ntfy')).toBeVisible();

  // Only one section is open at a time
  await page.getByRole('button', { name: 'Gotify', exact: true }).click();
  await expect(page.getByLabel('Topic')).toHaveCount(0);
  await expect(page.getByLabel('Application token')).toHaveValue('***');
  await page.getByRole('button', { name: 'Test', exact: true }).click();

  await page.getByRole('button', { name: 'Pushover', exact: true }).click();
  await page.getByLabel('User key').fill('u-e2e');
  await page.getByLabel('Critical alerts').selectOption('true');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect.poll(() => puts.length).toBe(2);
  expect(puts[1]).toMatchObject({ 'alert.pushover.userKey': 'u-e2e', 'alert.pushover.emergency': 'true' });
  await page.getByRole('button', { name: 'Test', exact: true }).click();
  await expect.poll(() => tests).toEqual(['Ntfy', 'Gotify', 'Pushover']);
});

test('alerts: a new push server asks for its token next to the field', async ({ page }) => {
  const message = 'You changed the server: enter this again.';
  await stubChannels(page, { 'alert.gotify.url': 'https://gotify.example.org', 'alert.gotify.token': '***' },
    () => ({ status: 400, json: { field: 'alert.gotify.token', message, error: message } }));
  await openSettingsTab(page, 'Alerts');
  await page.getByRole('button', { name: 'Gotify', exact: true }).click();
  await page.getByLabel('Server URL').fill('http://gotify.lan');
  // A server without TLS is pointed out before saving
  await expect(page.getByText(/This server address isn't encrypted/)).toBeVisible();
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  const token = page.getByLabel('Application token');
  await expect(token).toBeFocused();
  await expect(token).toHaveAccessibleDescription(message);
  await token.fill('new-token');
  await expect(token).toHaveAccessibleDescription('');
});

test('alerts: rules can use the push services', async ({ page }) => {
  await openSettingsTab(page, 'Alerts');
  await page.getByRole('button', { name: 'Add Rule' }).click();
  const channel = dialog(page, 'Add Alert Rule').getByLabel('Channel');
  await expect(channel.locator('option')).toHaveText(['Email', 'Webhook', 'Telegram', 'ntfy', 'Gotify', 'Pushover']);
  await dialog(page, 'Add Alert Rule').getByRole('button', { name: 'Cancel' }).click();
});
