import { test, expect, type Page } from './fixtures';

/**
 * Anonymous usage counters (common::usage): the app counts pages by route
 * and sends the counts, and Admin → Usage shows the totals.
 *
 * No bypass identity is an admin, so the page test stubs `/api/auth/me`
 * and the report, as admin_performance.spec.ts does. The send is real.
 */

const ME = '0a0a0a0a-0000-4000-8000-00000000000a';

// The window day by day, as the API sends it: the report's own "today"
// (the database's day), so nothing here depends on the browser's clock.
// 2026-12-22 is a Tuesday; its week starts on the 21st.
const DAILY = [
  { day: '2026-12-08', name: 'action:note_added', count: 3 },
  { day: '2026-12-08', name: 'page:notes', count: 2 },
  { day: '2026-12-09', name: 'action:task_done', count: 2 },
  { day: '2026-12-09', name: 'page:my_day', count: 4 },
  { day: '2026-12-16', name: 'api:calls', count: 300 },
  { day: '2026-12-22', name: 'page:my_day', count: 1 },
  { day: '2026-12-22', name: 'token_action:note_added', count: 9 },
  { day: '2026-12-22', name: 'token_action:task_done', count: 1 },
  { day: '2026-12-22', name: 'api:calls', count: 26 },
];

const REPORT = {
  days: 90,
  days_recorded: 12,
  today: '2026-12-22',
  daily: DAILY,
  events: [
    { name: 'page:node', total: 140, last_7: 30, days_used: 12 },
    { name: 'action:note_added', total: 25, last_7: 6, days_used: 9 },
    { name: 'token_action:note_added', total: 80, last_7: 21, days_used: 11 },
    { name: 'token_action:task_done', total: 5, last_7: 2, days_used: 3 },
    { name: 'action:palette_opened', total: 12, last_7: 0, days_used: 3 },
    { name: 'page:my_day', total: 20, last_7: 4, days_used: 10 },
    { name: 'api:ok:PUT /nodes/{id}', total: 60, last_7: 15, days_used: 7 },
    { name: 'api:refused:PUT /nodes/{id}', total: 4, last_7: 1, days_used: 2 },
  ],
  paths: [{ from: 'my_day', to: 'node', total: 18 }],
};

async function stubAdmin(page: Page) {
  const asked: string[] = [];
  await page.route('**/api/auth/me', (route) =>
    route.fulfill({ json: { sub: ME, email: 'me@example.com', name: 'Me', roles: ['admin'] } }),
  );
  await page.route('**/api/admin/usage?**', (route) => {
    asked.push(new URL(route.request().url()).searchParams.get('days') ?? '');
    return route.fulfill({ json: REPORT });
  });
  return asked;
}

function usagePost(page: Page) {
  return page.waitForRequest(
    (r) => r.method() === 'POST' && new URL(r.url()).pathname === '/api/usage',
  );
}

test('pages are counted by route and sent once a minute', async ({ page }) => {
  await page.clock.install();
  await page.goto('/tasks/my-day');
  await expect(page.locator('main')).toBeVisible();
  await page.getByRole('button', { name: /Notes$/ }).first().click();
  await expect(page).toHaveURL(/\/notes/);

  const sent = usagePost(page);
  await page.clock.runFor(61_000);
  const body = (await sent).postDataJSON();
  const names = body.events.map((e: { name: string }) => e.name);
  expect(names).toContain('page:my_day');
  expect(names).toContain('page:notes');
  expect(body.paths).toContainEqual({ from: 'my_day', to: 'notes', count: 1 });
  // Nothing but route names: no path, id or query in what is sent.
  expect(JSON.stringify(body)).not.toMatch(/\/|[0-9a-f]{8}-/);
});

test('what is waiting goes out when the page is left', async ({ page }) => {
  await page.goto('/tasks/my-day');
  await expect(page.locator('main')).toBeVisible();
  const sent = usagePost(page);
  await page.evaluate(() => window.dispatchEvent(new Event('pagehide')));
  await sent;
});

test('only an admin reads the report', async ({ request }) => {
  const resp = await request.get('/api/admin/usage');
  expect(resp.status()).toBe(403);
});

test('Admin → Usage shows pages, actions, token calls and steps', async ({ page }) => {
  const asked = await stubAdmin(page);
  await page.goto('/admin/usage');
  await expect(page.getByTestId('usage-pages')).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId('usage-days')).toHaveText('12 of the last 90 days have counts.');
  const pages = page.getByTestId('usage-pages').getByTestId('usage-row');
  await expect(pages.first()).toContainText('Opened Node');
  await expect(pages.first()).toContainText('140');
  await expect(page.getByTestId('usage-actions')).toContainText('note added');
  // An action is one row: the app's count beside the tokens'.
  const actions = page.getByTestId('usage-actions').getByTestId('usage-row');
  await expect(actions).toHaveCount(3);
  const notes = page.locator('[data-name="action:note_added"]');
  await expect(notes.getByTestId('in-app')).toHaveText('25');
  await expect(notes.getByTestId('with-token')).toHaveText('80');
  // Done only with a token: the app's side is a zero.
  const done = page.locator('[data-name="action:task_done"]');
  await expect(done.getByTestId('in-app')).toHaveText('0');
  await expect(done.getByTestId('with-token')).toHaveText('5');
  // No token can open the palette: said, not shown as a zero.
  const palette = page.locator('[data-name="action:palette_opened"]');
  await expect(palette.getByTestId('with-token')).toContainText('not open to tokens');
  // Token calls (#470) have their own table, by route and outcome.
  await expect(page.getByTestId('usage-actions')).not.toContainText('/nodes');
  const api = page.getByTestId('usage-api').getByTestId('usage-row');
  await expect(api).toHaveCount(2);
  await expect(api.first()).toContainText('PUT /nodes/{id} (ok)');
  await expect(api.nth(1)).toContainText('PUT /nodes/{id} (refused)');
  await expect(page.getByTestId('usage-path')).toContainText('My day');

  await page.getByRole('button', { name: '30 days' }).click();
  await expect.poll(() => asked).toContain('30');
});

test('the report over time: weeks, rhythm and features', async ({ page }) => {
  await stubAdmin(page);
  await page.goto('/admin/usage');
  const weeks = page.getByTestId('usage-weeks');
  await expect(weeks).toBeVisible({ timeout: 15_000 });

  // Actions per week, the app's beside the tokens': every week of the
  // window is there, and a week says its numbers in words.
  await expect(weeks.getByTestId('usage-week')).toHaveCount(14);
  const readout = weeks.getByTestId('usage-weeks-readout');
  await expect(readout).toHaveText('5 actions in the app and 10 with a token in this window.');
  const thisWeek = weeks.locator('[data-week="2026-12-21"]');
  await expect(thisWeek).toHaveAttribute(
    'aria-label',
    'Week of 21 Dec: 0 in the app, 10 with a token',
  );
  // An SVG child: focus it rather than hover (a positional action can hang).
  await thisWeek.focus();
  await expect(readout).toHaveText('Week of 21 Dec: 0 in the app, 10 with a token');
  await weeks.locator('[data-week="2026-12-07"]').focus();
  await expect(readout).toHaveText('Week of 7 Dec: 5 in the app, 0 with a token');

  // Rhythm: the days of use, a person's and a token's apart.
  const rhythm = page.getByTestId('usage-rhythm');
  const row = (name: string) =>
    rhythm.getByTestId('usage-rhythm-row').and(rhythm.locator(`[data-row="${name}"]`));
  await expect(row('In the app')).toContainText('3 of 90 days');
  await expect(row('With a token')).toContainText('2 of 90 days');
  const cells = rhythm.getByTestId('usage-rhythm-cells');
  await expect(cells.first().locator('[data-used="true"]')).toHaveCount(3);
  await expect(cells.nth(1).locator('[data-used="true"]')).toHaveCount(2);

  // Features by purpose: both sides, and when last.
  const features = page.getByTestId('usage-features');
  const notes = features.locator('[data-feature="Notes"]');
  await expect(notes.getByTestId('in-app')).toHaveText('5');
  await expect(notes.getByTestId('with-token')).toHaveText('9');
  await expect(notes).toContainText('today');
  await expect(notes).toHaveAttribute('data-quiet', 'false');
  // Never used in the window: said, and marked quiet.
  const graph = features.locator('[data-feature="Graph"]');
  await expect(graph).toContainText('not in this window');
  await expect(graph.getByTestId('feature-quiet')).toBeVisible();
  // A page no token can open: a dash, not a zero.
  await expect(
    features.locator('[data-feature="Weekly review"]').getByTestId('with-token'),
  ).toContainText('not open to tokens');
  // The tables are still there, under the report.
  await expect(page.getByTestId('usage-pages')).toBeVisible();
});

test('an answer with no series shows the tables alone', async ({ page }) => {
  await page.route('**/api/auth/me', (route) =>
    route.fulfill({ json: { sub: ME, email: 'me@example.com', name: 'Me', roles: ['admin'] } }),
  );
  await page.route('**/api/admin/usage?**', (route) =>
    route.fulfill({ json: { ...REPORT, today: undefined, daily: undefined } }),
  );
  await page.goto('/admin/usage');
  await expect(page.getByTestId('usage-pages')).toBeVisible({ timeout: 15_000 });
  await expect(page.getByTestId('usage-weeks')).toHaveCount(0);
  await expect(page.getByTestId('usage-features')).toHaveCount(0);
});
