import { test, expect, navigateTo } from './fixtures';

test.describe('API authorization by role', () => {
  test('admin can access settings', async ({ request, authHeaders }) => {
    const response = await request.get('/api/v1/settings', { headers: await authHeaders('admin') });
    expect(response.status()).toBe(200);
    expect(await response.text()).toContain('dnsEnrichment');
  });

  test('viewer cannot access settings', async ({ request, authHeaders }) => {
    const response = await request.get('/api/v1/settings', { headers: await authHeaders('viewer') });
    expect(response.status()).toBe(403);
  });

  test('unauthenticated cannot access settings', async ({ request }) => {
    const response = await request.get('/api/v1/settings');
    expect(response.status()).toBe(401);
  });

  test('viewer can access dashboard', async ({ request, authHeaders }) => {
    const response = await request.get('/api/v1/dashboard', { headers: await authHeaders('viewer') });
    expect(response.status()).toBe(200);
  });

  test('admin can access dashboard', async ({ request, authHeaders }) => {
    const response = await request.get('/api/v1/dashboard', { headers: await authHeaders('admin') });
    expect(response.status()).toBe(200);
  });

  test('unauthenticated cannot access dashboard', async ({ request }) => {
    const response = await request.get('/api/v1/dashboard');
    expect(response.status()).toBe(401);
  });

  test('viewer cannot change OIDC config', async ({ request, authHeaders }) => {
    const response = await request.put('/api/v1/auth/oidc-config', {
      headers: await authHeaders('viewer'),
      data: {},
    });
    expect(response.status()).toBe(403);
  });

  test('admin can read OIDC admin config', async ({ request, authHeaders }) => {
    const response = await request.get('/api/v1/auth/oidc-config/admin', { headers: await authHeaders('admin') });
    expect(response.status()).toBe(200);
    const body = await response.text();
    expect(body).toContain('enabled');
    expect(body).toContain('groupsClaim');
  });

  test('anyone can read auth status', async ({ request }) => {
    const response = await request.get('/api/v1/auth/status');
    expect(response.status()).toBe(200);
    expect(await response.text()).toContain('authEnabled');
  });

  test('auth status reflects admin role', async ({ request, authHeaders }) => {
    const response = await request.get('/api/v1/auth/status', { headers: await authHeaders('admin') });
    const body = await response.text();
    expect(body).toContain('"authenticated"');
    expect(body).toContain('"admin"');
    expect(body).toContain('e2e-admin');
  });

  test('auth status reflects viewer role', async ({ request, authHeaders }) => {
    const response = await request.get('/api/v1/auth/status', { headers: await authHeaders('viewer') });
    const body = await response.text();
    expect(body).toContain('"authenticated"');
    expect(body).toContain('"viewer"');
    expect(body).toContain('e2e-viewer');
  });
});

test.describe('navigation by role', () => {
  test('admin sees Settings in nav', async ({ page }) => {
    await navigateTo(page, '/');
    await expect(page.getByRole('link', { name: 'Settings' })).toBeVisible({ timeout: 5000 });
  });

  test('viewer does not see Settings in nav', async ({ page, loginAsViewer }) => {
    await loginAsViewer();
    await navigateTo(page, '/');
    await expect(page.getByRole('link', { name: 'Settings' })).toHaveCount(0);
  });
});
