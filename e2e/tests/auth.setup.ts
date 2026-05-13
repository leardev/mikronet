import { test as setup } from '@playwright/test';

/**
 * Global auth setup — fetches a test JWT token and stores it in localStorage
 * so all subsequent tests are authenticated as admin.
 */
setup('authenticate', async ({ page, baseURL }) => {
  const testJwtKey = process.env.TEST_JWT_KEY;
  if (!testJwtKey) {
    // No auth required in bootstrap mode
    return;
  }

  // Fetch a test admin token from the backend
  const res = await page.request.post(`${baseURL}/api/v1/auth/test-token`, {
    data: { username: 'e2e-admin', role: 'admin' },
  });

  if (!res.ok()) {
    throw new Error(`Failed to get test token: ${res.status()} ${await res.text()}`);
  }

  const { token } = await res.json();

  // Navigate to the app origin so we can set localStorage
  await page.goto('/');

  // Inject the token into localStorage
  await page.evaluate((t) => {
    localStorage.setItem('test_jwt_token', t);
  }, token);

  // Save storage state for reuse by all test projects
  await page.context().storageState({ path: './tests/.auth/storage-state.json' });
});
