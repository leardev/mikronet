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

test.describe('hardening', () => {
  test('viewers cannot change devices or clients', async ({ request, authHeaders }) => {
    const headers = await authHeaders('viewer');
    const devices = await (await request.get('/api/v1/devices', { headers })).json();
    const path = `/api/v1/devices/${devices[0].id}`;
    expect((await request.put(path, { headers, data: { host: '203.0.113.1' } })).status()).toBe(403);
    expect((await request.delete(path, { headers })).status()).toBe(403);
    expect((await request.delete('/api/v1/clients', { headers })).status()).toBe(403);
  });

  test('Cloudflare settings and the live-updates hub need a signed-in user', async ({ request, authHeaders }) => {
    expect((await request.get('/api/v1/cloudflare/config')).status()).toBe(401);
    expect((await request.put('/api/v1/cloudflare/config', { data: { accountId: 'a', apiToken: 'b' } })).status()).toBe(401);
    expect((await request.post('/hubs/network/negotiate')).status()).toBe(401);
    expect((await request.post('/hubs/network/negotiate', { headers: await authHeaders('viewer') })).status()).toBe(200);
  });

  test('the app is served with security headers', async ({ request }) => {
    for (const path of ['/', '/clients', '/sw.js', '/version.json']) {
      const headers = (await request.get(path)).headers();
      expect(headers['content-security-policy'], path).toContain("script-src 'self'");
      expect(headers['x-content-type-options'], path).toBe('nosniff');
    }
  });

  test('live updates connect with the signed-in token', async ({ page }) => {
    const socket = page.waitForEvent('websocket', (ws) => ws.url().includes('/hubs/network'));
    await page.reload();
    // The hub answers the handshake with an empty object once the user is accepted
    await (await socket).waitForEvent('framereceived', (f) => String(f.payload).startsWith('{}'));
  });

  test('no page breaks the content security policy', async ({ page }) => {
    // 14 full page loads: on a busy CI runner the default 60 s budget is not enough.
    test.slow();
    const violations: string[] = [];
    page.on('console', (m) => { if (/Content Security Policy/i.test(m.text())) violations.push(`${page.url()}: ${m.text()}`); });
    for (const path of ['/', '/devices', '/clients', '/traffic', '/connections', '/security', '/problems', '/map', '/topology', '/dns', '/watchdog', '/logs', '/reports', '/settings']) {
      await test.step(path, async () => {
        await page.goto(path);
        await expect(page.getByRole('heading', { level: 1 })).toBeVisible({ timeout: 15_000 });
        // Violations are reported while chunks, fonts, images and tiles load: wait until they have.
        await page.waitForLoadState('networkidle', { timeout: 10_000 });
        // Observation window, not a sync wait: also catch violations from timers after loading.
        await page.waitForTimeout(500);
      });
    }
    expect(violations).toEqual([]);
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
