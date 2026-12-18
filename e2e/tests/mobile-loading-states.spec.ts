import { test, expect, waitForContent, expectNoHorizontalOverflow, holdPageData, waitForPageSkeletons, expectSkeletonGaps } from './fixtures';

// Phones: the same rules as on the desktop, and the skeletons fit the screen.
for (const [name, path] of [['Dashboard', '/'], ['Connections', '/connections'], ['Clients', '/clients'], ['DNS', '/dns']]) {
  test(`${name}: skeletons keep the page's gaps and fit the screen`, async ({ page }) => {
    const release = await holdPageData(page);
    await page.goto(path);
    await waitForPageSkeletons(page);
    await expectSkeletonGaps(page);
    await expectNoHorizontalOverflow(page);
    release();
    await waitForContent(page);
    await expect(page.locator('main [class*="_skeletonBlock_"]')).toHaveCount(0);
  });
}

// Lists on phones: each skeleton row has a list row's shape, with bars wide enough to see
for (const path of ['/connections', '/clients', '/devices']) {
  test(`${path}: list skeleton bars are wide enough to see`, async ({ page }) => {
    const release = await holdPageData(page);
    await page.goto(path);
    await waitForPageSkeletons(page);
    const widths = await page.locator('main [class*="_skeletonTable_"] [class*="_skeleton_"]').evaluateAll(els =>
      els.filter(el => (el as HTMLElement).offsetParent !== null).map(el => Math.round(el.getBoundingClientRect().width)));
    expect(widths.length, 'visible bars').toBeGreaterThan(0);
    expect(Math.min(...widths), `narrowest bar of ${widths.join(', ')}`).toBeGreaterThanOrEqual(40);
    // A list row's shape: no column header, rows at least as high as the list's (56px)
    await expect(page.locator('main [class*="_skeletonTableHeader_"]').first()).toBeHidden();
    const rowHeights = await page.locator('main [class*="_skeletonTableRow_"]').evaluateAll(els => els.map(el => el.getBoundingClientRect().height));
    expect(Math.min(...rowHeights), 'lowest skeleton row').toBeGreaterThanOrEqual(56);
    release();
  });
}

// Stat tiles: the skeleton tile is as high as the loaded tile. On phones the strip's tiles take the tallest
// one's height; the Dashboard's always has a second line (a hint), the height the skeletons are made for. (On
// pages with live rates it depends on whether a rate wraps, so those pages can't be compared reliably.)
for (const path of ['/']) {
  test(`${path}: stat skeletons are as high as the stat cards`, async ({ page }) => {
    const release = await holdPageData(page);
    await page.goto(path);
    await waitForPageSkeletons(page);
    const skeleton = await page.locator('main [class*="_skeletonStatCard_"]').first().boundingBox();
    release();
    await waitForContent(page);
    const loaded = await page.locator('main [class*="_statCard_"]').first().boundingBox();
    expect(skeleton && loaded, 'both tiles measured').toBeTruthy();
    expect(Math.abs(skeleton!.height - loaded!.height), `skeleton ${skeleton!.height}px vs loaded ${loaded!.height}px`).toBeLessThanOrEqual(4);
  });
}
