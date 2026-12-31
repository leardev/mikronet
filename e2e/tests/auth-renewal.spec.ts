import type { Page } from '@playwright/test';
import { test, expect } from './fixtures';

/**
 * Signing in again on load with OIDC on, when the stored sign-in has expired. With a refresh token it is
 * renewed at the token endpoint; without one the page must not try a hidden-iframe renewal (identity
 * providers that forbid framing make it wait for a 10 s timeout) and shows the sign-in screen at once.
 */
const AUTHORITY = 'https://id.invalid';
const CLIENT_ID = 'mikronet';
const USER_KEY = `oidc.user:${AUTHORITY}:${CLIENT_ID}`;

/** Points the app at a scripted identity provider and stores an expired OIDC sign-in. Returns the provider's requests. */
async function expiredOidcUser(page: Page, refreshToken: string | null): Promise<string[]> {
  const idpRequests: string[] = [];
  await page.route('**/api/v1/auth/oidc-config', r => r.fulfill({ json: { enabled: true, authority: AUTHORITY, clientId: CLIENT_ID } }));
  await page.route(`${AUTHORITY}/**`, r => {
    idpRequests.push(new URL(r.request().url()).pathname);
    return r.abort();
  });
  await page.addInitScript(([key, refresh]) => {
    // Runs after the fixture's script: no test token, only the OIDC sign-in
    localStorage.removeItem('test_jwt_token');
    if (sessionStorage.getItem('seeded')) return; // only on the first load
    sessionStorage.setItem('seeded', '1');
    localStorage.setItem(key, JSON.stringify({
      access_token: 'expired-access-token',
      ...(refresh ? { refresh_token: refresh } : {}),
      token_type: 'Bearer',
      scope: 'openid profile email groups offline_access',
      profile: { sub: 'e2e-oidc-user', iss: 'https://id.invalid', aud: 'mikronet', exp: 0, iat: 0 },
      expires_at: Math.floor(Date.now() / 1000) - 600,
    }));
  }, [USER_KEY, refreshToken] as const);
  return idpRequests;
}

const signInPrompt = (page: Page) => page.getByText('Sign in to access the network dashboard.');

test('an expired sign-in without a refresh token shows the sign-in screen at once and is forgotten', async ({ page }) => {
  const idpRequests = await expiredOidcUser(page, null);
  const started = Date.now();
  await page.goto('/');
  // Well below oidc-client-ts's 10 s iframe timeout
  await expect(signInPrompt(page)).toBeVisible({ timeout: 5_000 });
  expect(Date.now() - started).toBeLessThan(5_000);
  // Not even the provider's metadata: nothing is tried that could only end in the iframe
  expect(idpRequests).toEqual([]);
  expect(await page.evaluate(key => localStorage.getItem(key), USER_KEY)).toBeNull();
});

test('an expired sign-in with a refresh token is renewed at the token endpoint', async ({ page, token }) => {
  const idpRequests = await expiredOidcUser(page, 'e2e-refresh-token');
  const renewed = await token('admin'); // the backend accepts the e2e test token like any access token
  let grant: string | null = null;
  await page.route(`${AUTHORITY}/.well-known/openid-configuration`, r => r.fulfill({
    json: {
      issuer: AUTHORITY,
      authorization_endpoint: `${AUTHORITY}/authorize`,
      token_endpoint: `${AUTHORITY}/token`,
      jwks_uri: `${AUTHORITY}/jwks`,
    },
  }));
  await page.route(`${AUTHORITY}/token`, r => {
    grant = new URLSearchParams(r.request().postData() ?? '').get('grant_type');
    return r.fulfill({ json: { access_token: renewed, token_type: 'Bearer', expires_in: 300, scope: 'openid profile email groups offline_access' } });
  });
  await page.goto('/');
  await expect(page.getByRole('heading', { level: 1, name: 'Dashboard' })).toBeVisible();
  expect(grant).toBe('refresh_token');
  expect(idpRequests.filter(p => p.includes('authorize'))).toEqual([]);
});

test('a refresh token the identity provider rejects leads to the sign-in screen', async ({ page }) => {
  await expiredOidcUser(page, 'revoked-refresh-token');
  await page.route(`${AUTHORITY}/.well-known/openid-configuration`, r => r.fulfill({
    json: { issuer: AUTHORITY, authorization_endpoint: `${AUTHORITY}/authorize`, token_endpoint: `${AUTHORITY}/token`, jwks_uri: `${AUTHORITY}/jwks` },
  }));
  await page.route(`${AUTHORITY}/token`, r => r.fulfill({ status: 400, json: { error: 'invalid_grant' } }));
  await page.goto('/');
  await expect(signInPrompt(page)).toBeVisible({ timeout: 5_000 });
});

/** Answers a sign-in at the scripted provider like a real one. Returns the redirect address the app asked for. */
async function scriptSignIn(page: Page, answer: { status?: number; json: object }): Promise<() => string> {
  await expiredOidcUser(page, null);
  // oidc-client-ts hashes the PKCE verifier, which browsers only offer over HTTPS; the scripted provider doesn't check it
  await page.addInitScript(() => {
    if (!crypto.subtle) Object.defineProperty(crypto, 'subtle', { value: { digest: () => Promise.resolve(new ArrayBuffer(32)) } });
  });
  await page.route(`${AUTHORITY}/.well-known/openid-configuration`, r => r.fulfill({
    json: { issuer: AUTHORITY, authorization_endpoint: `${AUTHORITY}/authorize`, token_endpoint: `${AUTHORITY}/token`, jwks_uri: `${AUTHORITY}/jwks` },
  }));
  let redirectUri = '';
  await page.route(`${AUTHORITY}/authorize?**`, r => {
    const params = new URL(r.request().url()).searchParams;
    redirectUri = params.get('redirect_uri')!;
    const back = `${redirectUri}?${new URLSearchParams({ code: 'e2e-code', state: params.get('state')! })}`;
    return r.fulfill({ contentType: 'text/html', body: `<script>location.replace(${JSON.stringify(back)})</script>` });
  });
  await page.route(`${AUTHORITY}/token`, r => r.fulfill(answer));
  return () => redirectUri;
}

function signedIn(accessToken: string) {
  const part = (o: object) => Buffer.from(JSON.stringify(o)).toString('base64url');
  const idToken = `${part({ alg: 'none' })}.${part({ sub: 'e2e-oidc-user', iss: AUTHORITY, aud: CLIENT_ID })}.x`;
  return { json: { access_token: accessToken, id_token: idToken, token_type: 'Bearer', expires_in: 300 } };
}

async function signInFrom(page: Page, path: string) {
  await page.goto(path);
  await expect(signInPrompt(page)).toBeVisible();
  await page.getByRole('button', { name: /^Sign in/ }).click();
}

const pathOf = (page: Page) => { const url = new URL(page.url()); return url.pathname + url.search; };

test('signing in returns to the page an alert linked to', async ({ page, token }) => {
  const redirectUri = await scriptSignIn(page, signedIn(await token('admin')));
  await signInFrom(page, '/security?incident=1&status=all');
  await expect(page.getByRole('heading', { level: 1, name: 'Security' })).toBeVisible();
  // The provider only knows the one registered address
  expect(redirectUri()).toBe(`${new URL(page.url()).origin}/`);
  expect(pathOf(page)).toBe('/security?incident=1&status=all');
  // The incident's panel is open, and the router knows the page: going on and back works
  await expect(page.getByRole('button', { name: 'Close' }).first()).toBeVisible();
  await page.getByRole('navigation').getByRole('link', { name: 'Devices' }).first().click();
  await expect(page).toHaveURL(/\/devices$/);
  await page.goBack();
  await expect(page.getByRole('heading', { level: 1, name: 'Security' })).toBeVisible();
});

test('a sign-in the identity provider rejects leads back to the sign-in screen', async ({ page }) => {
  await scriptSignIn(page, { status: 400, json: { error: 'invalid_grant' } });
  const rejected = page.waitForResponse(`${AUTHORITY}/token`);
  await signInFrom(page, '/security?incident=1');
  await rejected;
  await expect(signInPrompt(page)).toBeVisible();
  // Without the used-up code, which a reload would send again
  expect(pathOf(page)).toBe('/');
});

for (const elsewhere of ['//evil.example', '/\\evil.example', 'https://evil.example/', { path: '/security' }]) {
  test(`signing in never leads to ${JSON.stringify(elsewhere)}`, async ({ page, token }) => {
    await scriptSignIn(page, signedIn(await token('admin')));
    // Swapped in the browser's storage while the provider signs in
    await page.addInitScript(target => {
      const key = `oidc.${new URLSearchParams(location.search).get('state')}`;
      const stored = localStorage.getItem(key);
      if (!stored) return;
      localStorage.setItem(key, JSON.stringify({ ...JSON.parse(stored), data: target }));
      sessionStorage.setItem('swapped', '1');
    }, elsewhere);
    await signInFrom(page, '/security?incident=1');
    await expect(page.getByRole('heading', { level: 1, name: 'Dashboard' })).toBeVisible();
    expect(pathOf(page)).toBe('/');
    expect(await page.evaluate(() => sessionStorage.getItem('swapped'))).toBe('1');
  });
}
