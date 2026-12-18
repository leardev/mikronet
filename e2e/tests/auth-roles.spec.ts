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

  test('live updates need a signed-in user', async ({ request }) => {
    // Only the status: an accepted stream would never end
    expect((await request.get('/api/v1/events')).status()).toBe(401);
  });

  test('the app is served with security headers', async ({ request }) => {
    for (const path of ['/', '/clients', '/sw.js', '/version.json']) {
      const headers = (await request.get(path)).headers();
      expect(headers['content-security-policy'], path).toContain("script-src 'self'");
      expect(headers['x-content-type-options'], path).toBe('nosniff');
    }
  });

  test('the page and service worker are revalidated on every load, so an update is never mixed with old files', async ({ request }) => {
    for (const path of ['/', '/clients', '/sw.js']) {
      expect((await request.get(path)).headers()['cache-control'], path).toMatch(/no-cache/);
    }
  });

  test('live updates connect with the signed-in token, which stays out of the URL', async ({ page }) => {
    const stream = page.waitForResponse((r) => r.url().includes('/api/v1/events'));
    await page.reload();
    const res = await stream;
    expect(res.status()).toBe(200);
    expect(res.headers()['content-type']).toBe('text/event-stream');
    expect(res.url()).not.toContain('token');
    expect(await res.request().headerValue('authorization')).toMatch(/^Bearer /);
  });

  test('no page breaks the content security policy', async ({ page }) => {
    // 14 full page loads: on a busy CI runner the default 60 s budget is not enough.
    test.slow();
    // The live-updates stream never ends, so with it the page never reaches 'networkidle'
    await page.route('**/api/v1/events', (route) => route.abort());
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

test.describe('local accounts by role', () => {
  test('a viewer manages no users or API keys', async ({ request, authHeaders }) => {
    const headers = await authHeaders('viewer');
    for (const path of ['/api/v1/users', '/api/v1/api-keys']) {
      expect((await request.get(path, { headers })).status(), path).toBe(403);
    }
  });

  test('a viewer from the identity provider has no local account to manage', async ({ page, loginAsViewer }) => {
    await loginAsViewer();
    await navigateTo(page, '/account');
    await expect(page.locator('main')).toContainText('Managed by your identity provider');
    await expect(page.getByRole('button', { name: 'Change password' })).toHaveCount(0);
  });
});

// Through the web UI's nginx, which passes /metrics to the backend (METRICS_ENABLED in docker-compose.yml)
test.describe('Prometheus metrics', () => {
  test('unauthenticated scrapes are refused by the backend', async ({ request }) => {
    const response = await request.get('/metrics');
    expect(response.status()).toBe(401);
  });

  test('a viewer gets the text exposition format', async ({ request, authHeaders }) => {
    const response = await request.get('/metrics', { headers: await authHeaders('viewer') });
    expect(response.status()).toBe(200);
    expect(response.headers()['content-type']).toBe('text/plain; version=0.0.4; charset=utf-8');
    const body = await response.text();
    expect(body).toContain('# TYPE mikronet_device_up gauge');
    expect(body).toMatch(/^mikronet_device_up\{device="[^"]+",device_id="[0-9a-f-]{36}"\} [01]$/m);
    expect(body).toMatch(/^mikronet_clients_connected \d+$/m);
  });
});
