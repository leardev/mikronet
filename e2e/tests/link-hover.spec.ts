import { test, expect, navigateTo, tableRows } from './fixtures';

const underline = (el: Element) => getComputedStyle(el).textDecorationLine;

test('items in a table change colour on hover instead of being underlined', async ({ page }) => {
  await navigateTo(page, '/clients');
  const name = tableRows(page).first().getByRole('button').first();
  const before = await name.evaluate(el => getComputedStyle(el).color);
  await name.hover();
  await expect.poll(() => name.evaluate(underline)).toBe('none');
  await expect.poll(() => name.evaluate(el => getComputedStyle(el).color)).not.toBe(before);
});

test('links in text are underlined on hover', async ({ page }) => {
  await navigateTo(page, '/settings?tab=modules');
  const link = page.getByRole('link', { name: /Learn more about modules/ });
  expect(await link.evaluate(underline)).toBe('none');
  await link.hover();
  await expect.poll(() => link.evaluate(underline)).toBe('underline');
});
