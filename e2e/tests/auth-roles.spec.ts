import { test, expect, request as playwrightRequest } from '@playwright/test';

/**
 * Auth / role-based access E2E tests.
 *
 * These tests validate that:
 * 1. Admin role can access settings endpoints
 * 2. Viewer role cannot access settings endpoints
 * 3. Unauthenticated requests are rejected when TEST_JWT_KEY is set
 * 4. Settings nav item is hidden for viewers in the UI
 */

const TEST_JWT_KEY = process.env.TEST_JWT_KEY;

// Skip all auth tests if TEST_JWT_KEY is not set (e.g. running locally without auth)
test.describe('Auth — Role-Based Access', () => {
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let baseURL: string;
  let adminToken: string;
  let viewerToken: string;

  test.beforeAll(async () => {
    if (!TEST_JWT_KEY) {
      test.skip();
      return;
    }

    // Determine the backend API base URL
    // In E2E, the frontend proxies /api to the backend, so we use the frontend base URL
    baseURL = (process.env.BASE_URL || 'http://localhost:5173');

    // Get admin token
    const ctx = await playwrightRequest.newContext({ baseURL });
    const adminRes = await ctx.post('/api/v1/auth/test-token', {
      data: { username: 'e2e-admin', role: 'admin' },
    });
    expect(adminRes.ok()).toBeTruthy();
    const adminBody = await adminRes.json();
    adminToken = adminBody.token;

    // Get viewer token
    const viewerRes = await ctx.post('/api/v1/auth/test-token', {
      data: { username: 'e2e-viewer', role: 'viewer' },
    });
    expect(viewerRes.ok()).toBeTruthy();
    const viewerBody = await viewerRes.json();
    viewerToken = viewerBody.token;

    await ctx.dispose();
  });

  test('admin can access GET /api/v1/settings', async () => {
    test.skip(!TEST_JWT_KEY, 'TEST_JWT_KEY not set');
    const ctx = await playwrightRequest.newContext({ baseURL });
    const res = await ctx.get('/api/v1/settings', {
      headers: { Authorization: `Bearer ${adminToken}` },
    });
    expect(res.status()).toBe(200);
    const body = await res.json();
    expect(body).toHaveProperty('dnsEnrichment');
    await ctx.dispose();
  });

  test('viewer cannot access GET /api/v1/settings (403)', async () => {
    test.skip(!TEST_JWT_KEY, 'TEST_JWT_KEY not set');
    const ctx = await playwrightRequest.newContext({ baseURL });
    const res = await ctx.get('/api/v1/settings', {
      headers: { Authorization: `Bearer ${viewerToken}` },
    });
    expect(res.status()).toBe(403);
    await ctx.dispose();
  });

  test('unauthenticated cannot access GET /api/v1/settings (401)', async () => {
    test.skip(!TEST_JWT_KEY, 'TEST_JWT_KEY not set');
    const ctx = await playwrightRequest.newContext({ baseURL });
    const res = await ctx.get('/api/v1/settings');
    expect(res.status()).toBe(401);
    await ctx.dispose();
  });

  test('viewer can access GET /api/v1/dashboard', async () => {
    test.skip(!TEST_JWT_KEY, 'TEST_JWT_KEY not set');
    const ctx = await playwrightRequest.newContext({ baseURL });
    const res = await ctx.get('/api/v1/dashboard', {
      headers: { Authorization: `Bearer ${viewerToken}` },
    });
    expect(res.status()).toBe(200);
    await ctx.dispose();
  });

  test('admin can access GET /api/v1/dashboard', async () => {
    test.skip(!TEST_JWT_KEY, 'TEST_JWT_KEY not set');
    const ctx = await playwrightRequest.newContext({ baseURL });
    const res = await ctx.get('/api/v1/dashboard', {
      headers: { Authorization: `Bearer ${adminToken}` },
    });
    expect(res.status()).toBe(200);
    await ctx.dispose();
  });

  test('unauthenticated cannot access GET /api/v1/dashboard (401)', async () => {
    test.skip(!TEST_JWT_KEY, 'TEST_JWT_KEY not set');
    const ctx = await playwrightRequest.newContext({ baseURL });
    const res = await ctx.get('/api/v1/dashboard');
    expect(res.status()).toBe(401);
    await ctx.dispose();
  });

  test('viewer cannot access PUT /api/v1/auth/oidc-config (403)', async () => {
    test.skip(!TEST_JWT_KEY, 'TEST_JWT_KEY not set');
    const ctx = await playwrightRequest.newContext({ baseURL });
    const res = await ctx.put('/api/v1/auth/oidc-config', {
      headers: { Authorization: `Bearer ${viewerToken}` },
      data: { enabled: false },
    });
    expect(res.status()).toBe(403);
    await ctx.dispose();
  });

  test('admin can access GET /api/v1/auth/oidc-config/admin', async () => {
    test.skip(!TEST_JWT_KEY, 'TEST_JWT_KEY not set');
    const ctx = await playwrightRequest.newContext({ baseURL });
    const res = await ctx.get('/api/v1/auth/oidc-config/admin', {
      headers: { Authorization: `Bearer ${adminToken}` },
    });
    expect(res.status()).toBe(200);
    const body = await res.json();
    expect(body).toHaveProperty('enabled');
    expect(body).toHaveProperty('groupsClaim');
    await ctx.dispose();
  });

  test('anyone can access GET /api/v1/auth/status (AllowAnonymous)', async () => {
    test.skip(!TEST_JWT_KEY, 'TEST_JWT_KEY not set');
    const ctx = await playwrightRequest.newContext({ baseURL });
    const res = await ctx.get('/api/v1/auth/status');
    expect(res.status()).toBe(200);
    const body = await res.json();
    expect(body).toHaveProperty('authEnabled');
    expect(body.authEnabled).toBe(true);
    await ctx.dispose();
  });

  test('auth/status reflects admin role when admin token used', async () => {
    test.skip(!TEST_JWT_KEY, 'TEST_JWT_KEY not set');
    const ctx = await playwrightRequest.newContext({ baseURL });
    const res = await ctx.get('/api/v1/auth/status', {
      headers: { Authorization: `Bearer ${adminToken}` },
    });
    expect(res.status()).toBe(200);
    const body = await res.json();
    expect(body.authenticated).toBe(true);
    expect(body.role).toBe('admin');
    expect(body.username).toBe('e2e-admin');
    await ctx.dispose();
  });

  test('auth/status reflects viewer role when viewer token used', async () => {
    test.skip(!TEST_JWT_KEY, 'TEST_JWT_KEY not set');
    const ctx = await playwrightRequest.newContext({ baseURL });
    const res = await ctx.get('/api/v1/auth/status', {
      headers: { Authorization: `Bearer ${viewerToken}` },
    });
    expect(res.status()).toBe(200);
    const body = await res.json();
    expect(body.authenticated).toBe(true);
    expect(body.role).toBe('viewer');
    expect(body.username).toBe('e2e-viewer');
    await ctx.dispose();
  });
});

test.describe('Auth — UI Role Visibility', () => {
  test('admin sees Settings in nav', async ({ page }) => {
    test.skip(!TEST_JWT_KEY, 'TEST_JWT_KEY not set');

    // Inject admin token before page load
    const baseURL = process.env.BASE_URL || 'http://localhost:5173';

    // Get admin token
    const ctx = await playwrightRequest.newContext({ baseURL });
    const adminRes = await ctx.post('/api/v1/auth/test-token', {
      data: { username: 'e2e-admin', role: 'admin' },
    });
    const { token } = await adminRes.json();
    await ctx.dispose();

    // Set token in localStorage before navigating
    await page.goto('/');
    await page.evaluate((t) => {
      localStorage.setItem('test_jwt_token', t);
    }, token);
    await page.reload();
    await page.waitForLoadState('domcontentloaded');

    // On mobile, open the hamburger menu if present
    const menuBtn = page.locator('header button').first();
    if (await menuBtn.isVisible({ timeout: 2000 }).catch(() => false)) {
      await menuBtn.click();
    }

    // Check Settings link is visible
    const settingsLink = page.getByRole('link', { name: 'Settings' });
    await expect(settingsLink).toBeVisible();
  });

  test('viewer does not see Settings in nav', async ({ page }) => {
    test.skip(!TEST_JWT_KEY, 'TEST_JWT_KEY not set');

    const baseURL = process.env.BASE_URL || 'http://localhost:5173';

    // Get viewer token
    const ctx = await playwrightRequest.newContext({ baseURL });
    const viewerRes = await ctx.post('/api/v1/auth/test-token', {
      data: { username: 'e2e-viewer', role: 'viewer' },
    });
    const { token } = await viewerRes.json();
    await ctx.dispose();

    // Set token in localStorage before navigating
    await page.goto('/');
    await page.evaluate((t) => {
      localStorage.setItem('test_jwt_token', t);
    }, token);
    await page.reload();
    await page.waitForLoadState('domcontentloaded');

    // On mobile, open the hamburger menu if present
    const menuBtn = page.locator('header button').first();
    if (await menuBtn.isVisible({ timeout: 2000 }).catch(() => false)) {
      await menuBtn.click();
    }

    // Settings link should NOT be visible
    const settingsLink = page.getByRole('link', { name: 'Settings' });
    await expect(settingsLink).toHaveCount(0);
  });
});
