import { test, expect, navigateTo, selectTab, tableRows, type Page } from './fixtures';

// The presence view and the client edits are answered in the browser, so the shared e2e database
// (and other specs' counts) stay as they are.

const now = Date.now();
const iso = (minutesAgo: number) => new Date(now - minutesAgo * 60_000).toISOString();

const PRESENCE = {
  awayAfterMinutes: 10,
  from: iso(24 * 60),
  to: iso(0),
  people: [
    {
      key: 'person:alex', name: 'Alex', home: true, since: iso(120),
      intervals: [{ from: iso(600), to: iso(300) }, { from: iso(120), to: iso(0) }],
      devices: [
        { clientId: 2, name: 'iPhone 15 Pro', icon: 'phone', home: true, lastSeenAt: iso(0), isRandomizedMac: false, intervals: [{ from: iso(120), to: iso(0) }] },
        { clientId: 3, name: "Alex's Watch", icon: 'watch', home: false, lastSeenAt: iso(300), isRandomizedMac: false, intervals: [{ from: iso(600), to: iso(300) }] },
      ],
    },
    {
      key: 'person:bea', name: 'Bea', home: false, since: iso(90),
      intervals: [{ from: iso(400), to: iso(90) }],
      devices: [{ clientId: 4, name: 'Pixel 8', icon: 'phone', home: false, lastSeenAt: iso(90), isRandomizedMac: false, intervals: [{ from: iso(400), to: iso(90) }] }],
    },
  ],
};

async function stubPresence(page: Page, body: unknown = PRESENCE) {
  const settings: unknown[] = [];
  await page.route('**/api/v1/presence?**', route => route.fulfill({ json: body }));
  await page.route('**/api/v1/presence/settings', route => {
    settings.push(route.request().postDataJSON());
    return route.fulfill({ json: route.request().postDataJSON() });
  });
  return settings;
}

test("who's home lists people at home first, with their devices and a timeline", async ({ page }) => {
  await stubPresence(page);
  await navigateTo(page, '/presence');
  await expect(page.getByRole('heading', { name: "Who's home" })).toBeVisible();
  const people = page.locator('main ul').first().locator(':scope > li');
  await expect(people).toHaveCount(2);
  await expect(people.nth(0)).toContainText('Alex');
  await expect(people.nth(0)).toContainText(/Home since/);
  await expect(people.nth(1)).toContainText(/Away since/);
  // Device icons name their type for screen readers; devices link to the client
  await expect(people.nth(0).getByRole('img', { name: 'Watch' })).toBeVisible();
  await expect(people.nth(0).getByRole('link', { name: /iPhone 15 Pro/ })).toHaveAttribute('href', '/clients?client=2');
  // The timeline describes each person's time at home in words
  await expect(page.getByRole('img', { name: /^Alex: At home .* to now$/ })).toBeVisible();
  await expect(page.getByRole('img', { name: /^Bea: At home / })).toBeVisible();
});

/** Points at the time `minutesAgo` on a person's bar, `rangeMinutes` wide. */
async function hoverBar(page: Page, name: RegExp, minutesAgo: number, rangeMinutes = 1440) {
  const bar = page.getByRole('img', { name });
  await bar.scrollIntoViewIfNeeded();
  const { width, height } = (await bar.boundingBox())!;
  await bar.hover({ position: { x: (1 - minutesAgo / rangeMinutes) * width, y: height / 2 } });
}

/** The browser's "14:32" for each of the given moments. */
const clocks = (page: Page, ...minutesAgo: number[]) => page.evaluate(
  times => times.map(t => new Date(t).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })),
  minutesAgo.map(iso),
);

test('pointing at the timeline gives the time and the stay or absence there', async ({ page }) => {
  await stubPresence(page);
  await navigateTo(page, '/presence');
  const tooltip = page.getByTestId('presence-tooltip');
  const [arrived, left, back] = await clocks(page, 600, 300, 120);
  await expect(tooltip).toHaveCount(0);

  await hoverBar(page, /^Alex: At home/, 450);
  await expect(tooltip).toContainText(new RegExp(`AlexHome .*${arrived} to .*${left}$`));
  // A pixel is about a minute wide
  const near = await clocks(page, 453, 452, 451, 450, 449, 448, 447);
  await expect(tooltip.locator('div').first()).toHaveText(new RegExp(`(${near.join('|')})$`));

  await hoverBar(page, /^Alex: At home/, 200);
  await expect(tooltip).toContainText(new RegExp(`AlexAway .*${left} to .*${back}$`));
  await hoverBar(page, /^Alex: At home/, 60);
  await expect(tooltip).toContainText(new RegExp(`AlexHome since .*${back}$`));
  await hoverBar(page, /^Bea: At home/, 1000);
  await expect(tooltip).toContainText(/BeaAway until /);

  await page.getByRole('heading', { name: "Who's home" }).hover();
  await expect(tooltip).toHaveCount(0);
});

test('close and very short stays are told apart on the 7-day timeline', async ({ page }) => {
  // The 5-minute stays are drawn about 40 minutes wide, the second one over the start of the next stay
  const intervals = [[8000, 7995], [5000, 4995], [4980, 4880]].map(([from, to]) => ({ from: iso(from), to: iso(to) }));
  await stubPresence(page, { ...PRESENCE, from: iso(7 * 1440), people: [{ ...PRESENCE.people[1], intervals }] });
  await navigateTo(page, '/presence?range=7d');
  const tooltip = page.getByTestId('presence-tooltip');
  const [short, from, to] = await clocks(page, 8000, 4980, 4880);
  await hoverBar(page, /^Bea: At home/, 4965, 7 * 1440);
  await expect(tooltip).toContainText(new RegExp(`BeaHome .*${from} to .*${to}$`));
  await hoverBar(page, /^Bea: At home/, 7980, 7 * 1440);
  await expect(tooltip).toContainText(new RegExp(`BeaHome .*${short} to `));
});

test('the timeline axis has clock times for 24 hours and weekdays for 7 days', async ({ page }) => {
  await stubPresence(page);
  await navigateTo(page, '/presence');
  const axis = page.getByTestId('presence-axis');
  // Every 3 hours, less the ones that would run into "now"
  await expect.poll(() => axis.getByText(/^\d{2}:00/).count()).toBeGreaterThanOrEqual(6);
  await expect(axis.getByText('now')).toBeVisible();

  await stubPresence(page, { ...PRESENCE, from: iso(7 * 1440) });
  await page.getByRole('radio', { name: '7 days' }).click();
  await expect.poll(() => axis.getByText(/^(Mon|Tue|Wed|Thu|Fri|Sat|Sun)$/).count()).toBeGreaterThanOrEqual(6);
  await expect(axis.getByText(/:00/)).toHaveCount(0);
  // The same weekday was a week ago too, so the oldest day is given as a date
  await hoverBar(page, /^Alex: At home/, 7 * 1440 - 60, 7 * 1440);
  await expect(page.getByTestId('presence-tooltip')).toContainText(/\d.*\d{2}:\d{2}.*AlexAway until/);
});

test('two devices with the same name and no person are listed separately', async ({ page }) => {
  const lone = (clientId: number, home: boolean) => ({
    key: `client:${clientId}`, name: 'iPhone', home, since: iso(home ? 30 : 200), intervals: [{ from: iso(300), to: iso(home ? 0 : 200) }],
    devices: [{ clientId, name: 'iPhone', icon: 'phone', home, lastSeenAt: iso(home ? 0 : 200), isRandomizedMac: false, intervals: [] }],
  });
  await stubPresence(page, { ...PRESENCE, people: [lone(5, true), lone(6, false)] });
  await navigateTo(page, '/presence');
  const people = page.locator('main ul').first().locator(':scope > li');
  await expect(people).toHaveCount(2);
  await expect(people.nth(0).getByRole('link', { name: /iPhone/ })).toHaveAttribute('href', '/clients?client=5');
  await expect(people.nth(1).getByRole('link', { name: /iPhone/ })).toHaveAttribute('href', '/clients?client=6');
  await expect(page.getByRole('img', { name: /^iPhone: At home/ })).toHaveCount(2);
});

test('the range is kept in the URL and admins set the away grace period', async ({ page }) => {
  const settings = await stubPresence(page);
  await navigateTo(page, '/presence');
  await page.getByRole('radio', { name: '7 days' }).click();
  await expect(page).toHaveURL(/range=7d/);
  await expect(page.getByText('Last 7 days')).toBeVisible();
  await page.getByRole('combobox', { name: 'Count a device as away after' }).selectOption('30');
  await expect.poll(() => settings).toEqual([{ awayAfterMinutes: 30 }]);
});

test('with nobody chosen, admins learn how to add a device', async ({ page }) => {
  await stubPresence(page, { ...PRESENCE, people: [] });
  await navigateTo(page, '/presence');
  await expect(page.getByText("No devices on Who's home yet")).toBeVisible();
  await expect(page.getByText(/turn on .Show this device on Who's home./)).toBeVisible();
});

test("viewers see who's home but can't change who is on it", async ({ page, loginAsViewer }) => {
  await loginAsViewer();
  await stubPresence(page, { ...PRESENCE, people: [] });
  await navigateTo(page, '/presence');
  await expect(page.getByText('An administrator chooses the devices shown here.')).toBeVisible();
  await expect(page.getByRole('combobox', { name: 'Count a device as away after' })).toHaveCount(0);
});

test('client icons name their type and the editor offers the automatic type and presence', async ({ page }) => {
  const puts: Record<string, unknown>[] = [];
  await page.route(/\/api\/v1\/clients\/\d+$/, route => {
    if (route.request().method() !== 'PUT') return route.fallback();
    puts.push(route.request().postDataJSON());
    return route.fulfill({ status: 500, json: { error: 'not saved in this test' } });
  });
  await navigateTo(page, '/clients');
  const iphone = tableRows(page).filter({ hasText: 'iPhone 15 Pro' });
  await expect(iphone.getByRole('img', { name: 'Phone' })).toBeVisible();
  await iphone.getByRole('button', { name: 'iPhone 15 Pro' }).click();

  // The demo's types come from the rules, so "Automatic" (with the guess) is chosen, not "Phone" itself
  const types = page.getByRole('group', { name: 'Device type' });
  await expect(types.getByRole('button', { name: 'Automatic: Phone' })).toHaveAttribute('aria-pressed', 'true');
  await expect(types.getByRole('button', { name: 'Phone', exact: true })).toHaveAttribute('aria-pressed', 'false');
  await types.getByRole('button', { name: 'Tablet' }).click();
  // The demo iPhone is on Who's home already, as Alex's
  await expect(page.getByRole('switch')).toHaveAttribute('aria-checked', 'true');
  await expect(page.getByText(/owner.s consent/)).toBeVisible();
  const person = page.getByRole('textbox', { name: 'Person' });
  await expect(person).toHaveValue('Alex');
  await person.fill('Alex M');
  await page.getByRole('button', { name: 'Save', exact: true }).click();
  await expect.poll(() => puts.at(-1)).toMatchObject({ icon: 'tablet', trackPresence: true, person: 'Alex M' });
});

const stay = (clientId: number, name: string, from: number, to: number | null, person: string | null = null) => ({
  clientId, name, icon: 'phone', macAddress: `AA:BB:CC:00:00:0${clientId}`, person, from: iso(from), to: to === null ? null : iso(to),
});

/** Answers the history from `items` per scope and collects the requests' parameters. */
async function stubStays(page: Page, items: { tracked: unknown[]; all: unknown[] }, total?: number) {
  const requests: Record<string, string>[] = [];
  await page.route('**/api/v1/presence/stays?**', route => {
    const params = Object.fromEntries(new URL(route.request().url()).searchParams);
    requests.push(params);
    const found = params.search ? [] : items[params.scope as 'tracked' | 'all'];
    return route.fulfill({ json: { items: found, total: params.search ? 0 : total ?? found.length, page: Number(params.page), pageSize: 25 } });
  });
  return requests;
}

test('the history lists arrivals and departures of the chosen devices, or of every known one', async ({ page }) => {
  await stubPresence(page);
  const alex = [stay(2, 'iPhone 15 Pro', 125, null, 'Alex'), stay(2, 'iPhone 15 Pro', 600, 300, 'Alex')];
  const requests = await stubStays(page, { tracked: alex, all: [...alex, stay(7, 'Office printer', 900, 840)] });
  await navigateTo(page, '/presence');
  await selectTab(page, 'History');
  await expect(page).toHaveURL(/tab=history/);
  await expect(page.getByText('Last 24 hours')).toHaveCount(0);

  const rows = tableRows(page);
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(0)).toContainText('Alex');
  await expect(rows.nth(0)).toContainText('Still home');
  await expect(rows.nth(0)).toContainText('2h 5m');
  await expect(page.getByText("Gaps of up to 10 minutes don't count as leaving.")).toBeVisible();
  await expect(rows.nth(1)).toContainText('5h 0m');
  await expect(rows.nth(1)).not.toContainText('Still home');
  await expect(rows.nth(0).getByRole('link', { name: /iPhone 15 Pro/ })).toHaveAttribute('href', '/clients?client=2&tab=sessions');

  await page.getByRole('radio', { name: 'All devices' }).click();
  await expect(rows).toHaveCount(3);
  // A printer isn't "home"
  await expect(rows.nth(0)).toContainText('Connected');
  await page.getByRole('radio', { name: '30 days' }).click();
  await expect(page).toHaveURL(/scope=all/);
  await expect(page).toHaveURL(/days=30/);
  await expect.poll(() => requests.at(-1)).toMatchObject({ scope: 'all', hours: '720', page: '1' });
});

test('the history is paged and searched on the server', async ({ page }) => {
  await stubPresence(page);
  const requests = await stubStays(page, { tracked: [stay(2, 'iPhone 15 Pro', 120, null, 'Alex')], all: [] }, 60);
  await navigateTo(page, '/presence?tab=history');
  await expect(page.getByText('Page 1 of 3 · 60 stays')).toBeVisible();
  await page.getByRole('button', { name: 'Next page' }).click();
  await expect.poll(() => requests.at(-1)?.page).toBe('2');
  await expect(page.getByText('Page 2 of 3')).toBeVisible();

  await page.getByRole('searchbox', { name: 'Search the history' }).fill('nobody');
  await expect(page.getByText('Nothing matches "nobody"')).toBeVisible();
  expect(requests.at(-1)).toMatchObject({ search: 'nobody', page: '1' });
});

test('the history says when nothing was recorded, and when it could not be loaded', async ({ page }) => {
  await stubPresence(page);
  await stubStays(page, { tracked: [], all: [] });
  await navigateTo(page, '/presence?tab=history');
  await expect(page.getByText('Nothing recorded in the last 7 days')).toBeVisible();
  await expect(page.getByText(/Switch to All devices/)).toBeVisible();

  await page.route('**/api/v1/presence/stays?**', route => route.fulfill({ status: 500, json: { error: 'database is down' } }));
  await page.reload();
  await expect(page.getByText("Couldn't load the presence history")).toBeVisible({ timeout: 15_000 });
});

test('viewers read the recorded history of every known device', async ({ page, loginAsViewer }) => {
  await loginAsViewer();
  await navigateTo(page, '/presence?tab=history&days=30');
  // The demo has Alex's and Sam's devices on Who's home, and sessions of all its clients
  await expect(tableRows(page).filter({ hasText: 'Alex' }).first()).toBeVisible();
  await page.getByRole('radio', { name: 'All devices' }).click();
  await page.getByRole('searchbox', { name: 'Search the history' }).fill('DE:AD:BE:EF:00:01');
  await expect(tableRows(page).filter({ hasNotText: 'DE:AD:BE:EF:00:01' })).toHaveCount(0);
  await expect(tableRows(page).first()).toBeVisible();
});
