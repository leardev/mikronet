import { test, expect } from '@playwright/test';
import { expectNoHorizontalOverflow, waitForLoading } from './fixtures';

// The demo build in its own container, see demo.spec.ts
test.use({ baseURL: process.env.DEMO_URL });

test('the demo badge fits next to the page title', async ({ page }) => {
  await page.goto('/connections');
  await waitForLoading(page);
  await expect(page.getByTitle("Sample data, changes aren't saved")).toBeVisible();
  await expectNoHorizontalOverflow(page);
});
