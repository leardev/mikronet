import { test, expect, bottomNav, expectNoHorizontalOverflow, openSettingsTab } from './fixtures';

test('the More sheet links to your account, which fits the screen', async ({ page }) => {
  await expect(bottomNav(page)).toBeVisible();
  await bottomNav(page).getByRole('button', { name: 'More' }).click();
  await page.getByRole('dialog').getByRole('link', { name: 'Your account' }).click();
  await expect(page.getByRole('heading', { level: 1, name: 'Your account' })).toBeVisible();
  // The test issuer stands in for an identity provider
  await expect(page.locator('main')).toContainText('Managed by your identity provider');
  await expectNoHorizontalOverflow(page);
});

test('the users and API keys cards fit the screen', async ({ page }) => {
  await openSettingsTab(page, 'Authentication');
  await expect(page.getByRole('button', { name: 'Add user', exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Create API key', exact: true })).toBeVisible();
  await expectNoHorizontalOverflow(page);
});

test('an API key with a long name keeps its revoke button on screen', async ({ page, request, authHeaders }) => {
  const headers = await authHeaders('admin');
  const name = `Home Assistant on the garage NAS ${Date.now().toString(36)}`;
  const created = await request.post('/api/v1/api-keys', { headers, data: { name, role: 'viewer', expiresInHours: 1 } });
  expect(created.status()).toBe(201);
  const { apiKey } = await created.json();
  try {
    await openSettingsTab(page, 'Authentication');
    await expect(page.getByRole('button', { name: `Revoke API key ${name}` })).toBeInViewport();
    await expectNoHorizontalOverflow(page);
  } finally {
    await request.delete(`/api/v1/api-keys/${apiKey.id}`, { headers });
  }
});
