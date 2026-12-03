import { expect, navigateTo, test } from './fixtures';

test('toasts appear at the lower right and stay while pointed at', async ({ page }) => {
  // Answered here: the name is shared with the other tests
  await page.route('**/api/v1/settings/branding', route =>
    route.request().method() === 'PUT' ? route.fulfill({ json: { instanceName: 'Home Lab' } }) : route.fallback());
  await page.clock.install();
  await navigateTo(page, '/settings');
  await page.getByLabel('Instance name').fill('Home Lab');
  await page.getByRole('button', { name: 'Save', exact: true }).click();

  const toast = page.locator('[class*="_toast_"]').filter({ hasText: 'Instance name saved' });
  await toast.hover();
  const box = (await toast.boundingBox())!;
  const { width, height } = page.viewportSize()!;
  expect(box.x + box.width).toBeCloseTo(width - 20, 0);
  expect(box.y + box.height).toBeCloseTo(height - 20, 0);

  await page.clock.fastForward(11_000);
  await expect(toast).toBeVisible();
  await page.mouse.move(0, 0);
  await page.clock.fastForward(11_000);
  await expect(toast).toHaveCount(0);
});

test('failed requests are explained in plain words', async ({ page }) => {
  const responses = [
    { status: 400, contentType: 'text/plain; charset=utf-8', body: 'The name is too long' },
    { status: 500, contentType: 'application/problem+json', body: JSON.stringify({ title: 'An error occurred while processing your request.', status: 500 }) },
    { status: 502, contentType: 'text/html', body: '<html><h1>502 Bad Gateway</h1></html>' },
  ];
  await page.route('**/api/v1/settings/branding', route => {
    if (route.request().method() !== 'PUT') return route.fallback();
    const next = responses.shift();
    return next ? route.fulfill(next) : route.abort();
  });
  await navigateTo(page, '/settings');
  await page.getByLabel('Instance name').fill('Home Lab');
  for (const text of ['The name is too long', /^Something went wrong on the server/, /^The server isn't available right now/, /^Can't reach the server/]) {
    await page.getByRole('button', { name: 'Save', exact: true }).click();
    await expect(page.locator('[class*="_toast_"] [class*="_message_"]').filter({ hasText: text })).toBeVisible();
  }
});
