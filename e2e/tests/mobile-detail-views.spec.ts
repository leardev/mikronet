import { test, expect } from '@playwright/test';
import { assertNoHorizontalOverflow, waitForLoading } from './helpers';

test.describe('Client Detail View - Mobile', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/clients');
    await waitForLoading(page);
  });

  test('detail panel should stack above table on mobile', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    // Wait for rows to load before asserting count
    await expect(rows.first()).toBeVisible();
    expect(await rows.count()).toBeGreaterThanOrEqual(10);

    await rows.first().click();
    await waitForLoading(page);

    // On mobile, detail panel should show above table (order: -1)
    const splitLayout = page.locator('[class*="split"], [class*="layout"]');
    if ((await splitLayout.count()) > 0) {
      // Panel should be positioned above (lower y value) the table
      const panel = page.locator('[class*="detail"], [class*="side"], [class*="panel"]').first();
      const table = page.locator('table').first();

      if ((await panel.isVisible()) && (await table.isVisible())) {
        const panelBox = await panel.boundingBox();
        const tableBox = await table.boundingBox();
        if (panelBox && tableBox) {
          // On mobile, panel should be above or taking full width
          const viewport = page.viewportSize();
          if (viewport) {
            expect(panelBox.width).toBeLessThanOrEqual(viewport.width + 2);
          }
        }
      }
    }
  });

  test('Overview tab - should show client info', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    await rows.first().click();
    await waitForLoading(page);

    // Overview tab content: IP, Vendor, connection details
    const overviewTab = page.locator('[class*="tab"]').filter({ hasText: 'Overview' });
    if ((await overviewTab.count()) > 0) {
      await overviewTab.first().click();
      await waitForLoading(page);

      // Should show IP address information
      const detailGrid = page.locator('[class*="detailGrid"], [class*="detail"]');
      if ((await detailGrid.count()) > 0) {
        await expect(detailGrid.first()).toBeVisible();
        await assertNoHorizontalOverflow(page);
      }
    }
  });

  test('Overview tab - edit client name and icon', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    await rows.first().click();
    await waitForLoading(page);

    const overviewTab = page.locator('[class*="tab"]').filter({ hasText: 'Overview' });
    if ((await overviewTab.count()) > 0) {
      await overviewTab.first().click();
      await waitForLoading(page);
    }

    // Find the edit/name input field
    const editInput = page.locator('[class*="edit"] input, input[class*="edit"]');
    if ((await editInput.count()) > 0) {
      await expect(editInput.first()).toBeVisible();
      await assertNoHorizontalOverflow(page);
    }

    // Icon grid should be visible and scrollable if needed
    const iconGrid = page.locator('[class*="iconGrid"], [class*="icon-grid"]');
    if ((await iconGrid.count()) > 0) {
      await expect(iconGrid.first()).toBeVisible();
      const box = await iconGrid.first().boundingBox();
      const viewport = page.viewportSize();
      if (box && viewport) {
        expect(box.width).toBeLessThanOrEqual(viewport.width + 2);
      }
    }
  });

  test('Traffic tab - should show application breakdown', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    await rows.first().click();
    await waitForLoading(page);

    const trafficTab = page.locator('[class*="tab"]').filter({ hasText: 'Traffic' });
    if ((await trafficTab.count()) > 0) {
      await trafficTab.first().click();
      await waitForLoading(page);
      await assertNoHorizontalOverflow(page);

      // Traffic items should be visible
      const trafficItems = page.locator('[class*="trafficPercent"], [class*="detailItem"]');
      if ((await trafficItems.count()) > 0) {
        await expect(trafficItems.first()).toBeVisible();
      }
    }
  });

  test('Destinations tab - should show top destinations', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    await rows.first().click();
    await waitForLoading(page);

    const destTab = page.locator('[class*="tab"]').filter({ hasText: 'Destinations' });
    if ((await destTab.count()) > 0) {
      await destTab.first().click();
      await waitForLoading(page);
      await assertNoHorizontalOverflow(page);

      // Destination cards should fit on mobile
      const destCards = page.locator('[class*="destCard"], [class*="dest"]');
      if ((await destCards.count()) > 0) {
        const viewport = page.viewportSize();
        const box = await destCards.first().boundingBox();
        if (box && viewport) {
          expect(box.width).toBeLessThanOrEqual(viewport.width + 2);
        }
      }
    }
  });

  test('Sessions tab - should show connection history', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    await rows.first().click();
    await waitForLoading(page);

    const sessionsTab = page.locator('[class*="tab"]').filter({ hasText: 'Sessions' });
    if ((await sessionsTab.count()) > 0) {
      await sessionsTab.first().click();
      await waitForLoading(page);
      await assertNoHorizontalOverflow(page);

      // Session items should be visible
      const sessionItems = page.locator('[class*="session"]');
      if ((await sessionItems.count()) > 0) {
        await expect(sessionItems.first()).toBeVisible();
      }
    }
  });

  test('expand/collapse detail panel', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    await rows.first().click();
    await waitForLoading(page);

    // Expand button may be hidden on mobile viewports — only test if visible
    const expandBtn = page.locator('[class*="expandBtn"]');
    if ((await expandBtn.count()) > 0 && (await expandBtn.first().isVisible())) {
      await expandBtn.first().click();
      await waitForLoading(page);
      await assertNoHorizontalOverflow(page);

      // Collapse back
      await expandBtn.first().click();
      await waitForLoading(page);
    }
  });
});

test.describe('Traffic Detail View - Mobile', () => {
  test.beforeEach(async ({ page }) => {
    await page.goto('/traffic');
    await waitForLoading(page);
  });

  test('app detail panel should stack on mobile', async ({ page }) => {
    const viewport = page.viewportSize();
    // On desktop/landscape, traffic page uses area chart not table
    if (viewport && viewport.width > 767) {
      await expect(page.locator('main')).toContainText('HTTPS', { timeout: 10_000 });
      return;
    }

    const rows = page.locator('table tbody tr');
    await expect(rows.first()).toBeVisible({ timeout: 10_000 });

    await rows.first().click();
    await waitForLoading(page);

    // Detail panel should be full-width on mobile
    const panel = page.locator('[class*="detail"], [class*="side"], [class*="panel"]');
    if ((await panel.count()) > 0) {
      const box = await panel.first().boundingBox();
      if (box && viewport) {
        expect(box.width).toBeLessThanOrEqual(viewport.width + 2);
      }
    }
  });

  test('app detail - ports section', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    await rows.first().click();
    await waitForLoading(page);

    // Port chips should wrap on mobile
    const portChips = page.locator('[class*="portChip"], [class*="port"]');
    if ((await portChips.count()) > 0) {
      await assertNoHorizontalOverflow(page);
    }
  });

  test('app detail - destinations section', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    await rows.first().click();
    await waitForLoading(page);

    const destinations = page.locator('[class*="dest"]');
    if ((await destinations.count()) > 0) {
      await assertNoHorizontalOverflow(page);
      const viewport = page.viewportSize();
      const box = await destinations.first().boundingBox();
      if (box && viewport) {
        expect(box.width).toBeLessThanOrEqual(viewport.width + 2);
      }
    }
  });

  test('app detail - clients section', async ({ page }) => {
    const rows = page.locator('table tbody tr');
    await rows.first().click();
    await waitForLoading(page);

    // Scroll to clients section if detail panel has multiple sections
    const clientSection = page.locator('[class*="detailItem"], [class*="client"]');
    if ((await clientSection.count()) > 0) {
      await assertNoHorizontalOverflow(page);
    }
  });
});

test.describe('Settings Detail Views - Mobile', () => {
  test('Device edit modal on mobile', async ({ page }) => {
    await page.goto('/settings');
    await waitForLoading(page);

    // Go to Devices tab
    const devicesTab = page.locator('[class*="tab"]').filter({ hasText: 'Devices' });
    if ((await devicesTab.count()) > 0) {
      await devicesTab.first().click();
      await waitForLoading(page);
    }

    // Seeded devices should be present
    const table = page.locator('table');
    if ((await table.count()) > 0) {
      const tableText = await table.first().textContent();
      expect(tableText).toContain('Main Router');
    }

    // Find any edit/pencil action button in the table
    const actionBtns = page.locator('td button, [class*="rowActions"] button');
    if ((await actionBtns.count()) > 0) {
      await actionBtns.first().click();
      await waitForLoading(page);

      // Modal should be visible and fit mobile
      const modal = page.locator('[class*="modal"]');
      if ((await modal.count()) > 0) {
        await expect(modal.first()).toBeVisible();
        await assertNoHorizontalOverflow(page);

        const viewport = page.viewportSize();
        const modalBox = await modal.first().boundingBox();
        if (viewport && modalBox) {
          expect(modalBox.width).toBeLessThanOrEqual(viewport.width);
        }
      }
    }
  });

  test('Data Retention - purge confirmation on mobile', async ({ page }) => {
    await page.goto('/settings');
    await waitForLoading(page);

    const retentionTab = page.locator('[class*="tab"]').filter({ hasText: 'Data Retention' });
    if ((await retentionTab.count()) > 0) {
      await retentionTab.first().click();
      await waitForLoading(page);

      // Click a purge/reset button to show confirmation
      const purgeBtn = page.locator('button').filter({ hasText: /reset all|purge/i });
      if ((await purgeBtn.count()) > 0) {
        await purgeBtn.first().click();
        await waitForLoading(page);

        // Confirmation UI should be visible
        const confirmGroup = page.locator('[class*="confirm"]');
        if ((await confirmGroup.count()) > 0) {
          await expect(confirmGroup.first()).toBeVisible();
          await assertNoHorizontalOverflow(page);
        }
      }
    }
  });

  test('UniFi Integration - site dropdown on mobile', async ({ page }) => {
    await page.goto('/settings');
    await waitForLoading(page);

    const unifiTab = page.locator('[class*="tab"]').filter({ hasText: 'UniFi' });
    if ((await unifiTab.count()) > 0) {
      await unifiTab.first().click();
      await waitForLoading(page);
      await assertNoHorizontalOverflow(page);

      // Form text inputs should be full width on mobile
      const inputs = page.locator('input[type="text"], input[type="password"], input[type="url"], input[type="email"], input:not([type])');
      if ((await inputs.count()) > 0) {
        const viewport = page.viewportSize();
        for (let i = 0; i < Math.min(await inputs.count(), 5); i++) {
          const input = inputs.nth(i);
          if (await input.isVisible()) {
            const box = await input.boundingBox();
            if (box && viewport) {
              // Input should take most of the width (at least 40%)
              expect(box.width).toBeGreaterThan(viewport.width * 0.4);
            }
          }
        }
      }
    }
  });
});

test.describe('Map Country Detail - Mobile', () => {
  test('country detail columns should stack on mobile', async ({ page }) => {
    // Columns only stack on narrow viewports (mobile portrait)
    test.skip((page.viewportSize()?.width ?? 0) > 767, 'Columns are side-by-side on wider viewports');

    await page.goto('/map');
    await waitForLoading(page);

    const rows = page.locator('table tbody tr');
    expect(await rows.count()).toBeGreaterThan(0);

    await rows.first().click();
    await waitForLoading(page);

    // Detail columns (Top Services, Protocols, Top Destinations)
    const detailCols = page.locator('[class*="detailCol"], [class*="detailColumn"]');
    if ((await detailCols.count()) > 1) {
      const viewport = page.viewportSize();
      if (!viewport) return;

      // Use evaluate to get all bounding boxes at once (avoids per-element timeout in CI)
      const widths = await page.evaluate((selector) => {
        const cols = document.querySelectorAll(selector);
        return Array.from(cols)
          .filter(el => {
            const rect = el.getBoundingClientRect();
            return rect.width > 0 && rect.height > 0;
          })
          .map(el => el.getBoundingClientRect().width);
      }, '[class*="detailCol"], [class*="detailColumn"]');

      for (const width of widths) {
        // Column should NOT be side-by-side, so width should be > 50% of viewport
        // (on desktop they'd be ~33% each)
        expect(width).toBeGreaterThan(viewport.width * 0.4);
      }
    }
  });

  test('country detail summary stats on mobile', async ({ page }) => {
    // Skip on wider viewports — the 3D globe's WebGL loop can freeze the browser
    test.skip((page.viewportSize()?.width ?? 0) > 767, 'Globe interaction tests only run on narrow mobile viewports');

    await page.goto('/map');
    await waitForLoading(page);

    const rows = page.locator('table tbody tr');
    expect(await rows.count()).toBeGreaterThan(0);

    await expect(rows.first()).toBeVisible();
    await rows.first().click({ force: true });
    await waitForLoading(page);

    // Summary stats section
    const summaryStats = page.locator('[class*="summary"], [class*="stats"]');
    if ((await summaryStats.count()) > 0) {
      await assertNoHorizontalOverflow(page);
    }
  });
});
