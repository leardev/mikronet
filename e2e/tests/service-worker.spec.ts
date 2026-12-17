import { test, expect, navigateTo } from './fixtures';

// Service workers only run in a secure context. The e2e stack serves plain http://frontend, so the
// browser reaches the same container as http://localhost, which always counts as secure.
test.use({
  baseURL: 'http://localhost',
  launchOptions: { args: ['--host-resolver-rules=MAP localhost frontend'] },
});

test('the service worker stores only the app itself: no API data, files or sign-in URLs', async ({ page }) => {
  await navigateTo(page, '/');
  await page.evaluate(() => navigator.serviceWorker.ready);
  // A second page load goes through the now active worker
  await navigateTo(page, '/clients?code=one-time-code');
  await expect(page.getByRole('table').first()).toBeVisible();
  expect(await page.evaluate(() => navigator.serviceWorker.controller?.scriptURL)).toMatch(/\/sw\.js$/);
  // The hidden sign-in renewal frame must not replace the stored app
  await page.evaluate(() => new Promise<void>(resolve => {
    const frame = document.createElement('iframe');
    frame.hidden = true;
    frame.onload = () => resolve();
    frame.src = '/silent-renew.html?code=renewal-code&state=x';
    document.body.append(frame);
  }));
  // Neither must another file opened in the tab
  await page.goto('/version.json');
  expect(await page.evaluate(async () => (await (await caches.match('/'))?.text()) ?? '')).toContain('<div id="root">');

  const cached = await page.evaluate(async () => {
    const entries: string[] = [];
    for (const name of await caches.keys()) {
      for (const req of await (await caches.open(name)).keys()) {
        const url = new URL(req.url);
        entries.push(`${name} ${url.pathname}${url.search}`);
      }
    }
    return entries;
  });
  expect(cached).toEqual(['mikronet-v3 /']);
});
