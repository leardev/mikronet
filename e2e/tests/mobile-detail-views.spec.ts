import type { Page } from '@playwright/test';
import {
  test,
  expect,
  deviceId,
  selectTab,
  expectAllFitViewport,
  expectFitsViewport,
  expectNoHorizontalOverflow,
  listRows,
  navigateTo,
  rowButton,
  sheet,
  withoutUnifiConsole,
} from './fixtures';

async function openFirstClient(page: Page) {
  await navigateTo(page, '/clients');
  await rowButton(listRows(page, 'Clients').first()).click();
  await expect(sheet(page)).toBeVisible();
}

/** A detail tab, rendered either as a real tab or as a plain button. */
const detailTab = (page: Page, name: string) =>
  sheet(page).getByRole('tab', { name }).or(sheet(page).locator('button').filter({ hasText: name }));

test.describe('client detail', () => {
  test('opens as a full-screen sheet', async ({ page }) => {
    await openFirstClient(page);
    await expectFitsViewport(page, sheet(page), 'Sheet');
    await expect(sheet(page).getByRole('button', { name: 'Back' })).toBeInViewport();
  });

  test('overview tab shows client info', async ({ page }) => {
    await openFirstClient(page);
    await expect(page.locator("[class*='detail'], [class*='grid']").first()).toBeVisible();
    await expectNoHorizontalOverflow(page);
  });

  test('overview tab has name and icon editing', async ({ page }) => {
    await openFirstClient(page);
    const editInput = page.locator('input, [contenteditable]');
    if ((await editInput.count()) > 0) await expect(editInput.first()).toBeVisible();

    const iconGrid = page.locator("[class*='icon']");
    if ((await iconGrid.count()) > 0) await expectFitsViewport(page, iconGrid.first(), 'Icon grid');
  });

  test('traffic tab shows the application breakdown', async ({ page }) => {
    await openFirstClient(page);
    const tab = detailTab(page, 'Traffic');
    if ((await tab.count()) > 0) {
      await tab.first().click();
      await expectNoHorizontalOverflow(page);
    }
  });

  test('traffic and details tabs keep long addresses and bytes inside their cards', async ({ page }) => {
    const ip = '2a02:26f0:6d00:1234:5678:9abc:def0:1234';
    const domain = 'a-very-long-edge-node-name.cluster-017.eu-central-1.compute.internal.example.net';
    await page.route(/\/api\/v1\/traffic\/clients\/[^/]+\/applications/, async (route) => {
      const response = await route.fetch();
      const data = await response.json();
      const dest = (d: string | null) => ({ ip, domain: d, port: 443, protocol: 'tcp', asn: 'AS20940 Akamai International B.V. Long Name', countryCode: 'DE', rxBytes: 123456789, txBytes: 98765432, totalBytes: 222222221 });
      data.applications = [{ application: 'HTTPS', percentage: 100, totalBytes: 222222221, rxBytes: 123456789, txBytes: 98765432, topDestinations: [dest(domain), dest(null)] }];
      data.topDestinations = [dest(domain), dest(null)];
      await route.fulfill({ response, json: data });
    });
    await openFirstClient(page);
    for (const [tab, card] of [['Traffic', 'trafficServiceCard'], ['Details', 'destCard_']]) {
      await detailTab(page, tab).first().click();
      const cards = sheet(page).locator(`[class*="${card}"]`);
      await expect(cards.first()).toContainText(domain);
      const outside = await cards.evaluateAll((els) => els.flatMap((el) => {
        const right = el.getBoundingClientRect().right;
        return [...el.querySelectorAll('*')].filter((c) => c.getBoundingClientRect().right > right).map((c) => c.className.toString());
      }));
      expect(outside, `${tab}: content outside its card`).toEqual([]);
      await expectNoHorizontalOverflow(page);
    }
  });

  test('download and upload have their own colours', async ({ page }) => {
    await openFirstClient(page);
    for (const [label, variable] of [['Download', '--color-download'], ['Upload', '--color-upload']]) {
      const value = sheet(page).locator('[class*="summaryCard"]').filter({ hasText: label }).locator('[class*="summaryValue"]');
      const expected = await page.evaluate((v) => {
        const probe = document.body.appendChild(document.createElement('i'));
        probe.style.color = `var(${v})`;
        const color = getComputedStyle(probe).color;
        probe.remove();
        return color;
      }, variable);
      await expect(value).toHaveCSS('color', expected);
    }
  });

  test('destinations tab shows top destinations', async ({ page }) => {
    await openFirstClient(page);
    const tab = detailTab(page, 'Destinations');
    if ((await tab.count()) > 0) {
      await tab.first().click();
      const cards = page.locator("[class*='destination'], [class*='card']");
      if ((await cards.count()) > 0) await expectFitsViewport(page, cards.first(), 'Destination card');
    }
  });

  test('sessions tab shows connection history', async ({ page }) => {
    await openFirstClient(page);
    const tab = detailTab(page, 'Sessions');
    if ((await tab.count()) > 0) {
      await tab.first().click();
      await expectNoHorizontalOverflow(page);
    }
  });
});

test.describe('traffic app detail', () => {
  async function openFirstApp(page: Page) {
    await navigateTo(page, '/traffic');
    await rowButton(listRows(page, 'Applications').first()).click();
    await expect(sheet(page)).toBeVisible();
  }

  test('opens as a full-screen sheet', async ({ page }) => {
    await openFirstApp(page);
    await expectFitsViewport(page, sheet(page), 'Sheet');
    await expectNoHorizontalOverflow(page);
  });

  test('destinations fit the viewport', async ({ page }) => {
    await openFirstApp(page);
    const destinations = sheet(page).locator("[class*='destination']");
    if ((await destinations.count()) > 0) await expectFitsViewport(page, destinations.first(), 'Destinations');
  });

  test("the phone's Back button closes it", async ({ page }) => {
    await openFirstApp(page);
    await page.goBack();
    await expect(sheet(page)).toHaveCount(0);
    await expect(page).toHaveURL(/\/traffic$/);
  });
});

test.describe('settings detail', () => {
  test('device edit modal fits the viewport', async ({ page }) => {
    // Phones edit a device from its page, which deep-links to the Devices page's edit dialog
    const id = await deviceId(page, 'Main Router');
    await navigateTo(page, `/devices?edit=${id}`);
    const modal = page.getByRole('dialog', { name: /Edit .* — Main Router/ });
    await expect(modal).toBeVisible();
    await expectFitsViewport(page, modal, 'Modal');
  });

  test('data retention purge confirmation fits', async ({ page }) => {
    await navigateTo(page, '/settings');
    await selectTab(page, 'Data Retention');
    const purgeButton = page.locator('button').filter({ hasText: /purge/i });
    if ((await purgeButton.count()) > 0) {
      await purgeButton.first().click();
      await expectNoHorizontalOverflow(page);
    }
  });

  test('UniFi controller inputs use the available width', async ({ page }) => {
    await withoutUnifiConsole(page);
    await navigateTo(page, '/devices');
    await page.getByRole('button', { name: 'Add Device' }).click();
    await page.getByRole('button', { name: 'UniFi Controller' }).click();
    const inputs = page.getByRole('dialog', { name: 'Add UniFi Controller' }).locator('input, select');
    const viewport = page.viewportSize()!;
    const count = Math.min(await inputs.count(), 3);
    for (let i = 0; i < count; i++) {
      const box = await inputs.nth(i).boundingBox();
      if (box && box.width > 0)
        expect(box.width, `Input ${i} width ${box.width} is less than 40% of viewport`).toBeGreaterThanOrEqual(
          viewport.width * 0.4,
        );
    }
  });
});

test.describe('map country detail', () => {
  test('columns stack', async ({ page }) => {
    await navigateTo(page, '/map');
    await rowButton(listRows(page, 'Countries').first()).click();
    await page.waitForTimeout(300);
    await expectAllFitViewport(page, page.locator("[class*='detail'] [class*='col'], [class*='detail'] > div"), 'Column', 3);
  });

  test('summary stats fit', async ({ page }) => {
    await navigateTo(page, '/map');
    await rowButton(listRows(page, 'Countries').first()).click();
    await page.waitForTimeout(300);
    await expectNoHorizontalOverflow(page);
  });
});

test.describe('problem from an alert link', () => {
  test('opens as a full-screen sheet', async ({ page }) => {
    await navigateTo(page, '/problems');
    const id = await deviceId(page, 'Office Switch');
    // As alert messages link: the problem's key and the alert's Unix time
    await navigateTo(page, `/problems?key=${encodeURIComponent(`device:${id}`)}&at=${Math.floor(Date.now() / 1000)}`);
    // The first comparison runs 15 s after the backend starts
    await expect(sheet(page)).toContainText('Office Switch cannot be read', { timeout: 30_000 });
    await expectFitsViewport(page, sheet(page), 'Sheet');
    await expect(page).toHaveURL(/\/problems\?problem=\d+$/);
  });
});
