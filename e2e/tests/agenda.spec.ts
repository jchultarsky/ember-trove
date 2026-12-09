import {
  test,
  expect,
  createNode,
  createProject,
  deleteNodesByPrefix,
  localISO,
  type APIRequestContext,
} from './fixtures';

/**
 * The Agenda on My Day (readiness, slice 4; #453): the reader's events
 * for today and the next two working days, each one click from its
 * Project's prep sheet. No empty state: with nothing in the window the
 * strip is not there.
 */

const PREFIX = 'e2e agenda ';
const MARK = 'e2e agenda';

type Listed = { id: string; title: string; may_edit: boolean };

async function wipe(who: APIRequestContext) {
  await deleteNodesByPrefix(who, PREFIX);
  const list: { events: Listed[] } = await (
    await who.get(`/api/events?from=${localISO(-30)}&to=${localISO(30)}`)
  ).json();
  for (const e of list.events.filter((e) => e.title.includes(MARK) && e.may_edit)) {
    await who.delete(`/api/events/${e.id}`);
  }
}

test.beforeEach(async ({ request }) => wipe(request));
test.afterEach(async ({ request }) => wipe(request));

/** The browser's offset of the Agenda's last day: two working days on. */
function lastOffset(): number {
  let n = 0;
  let counted = 0;
  while (counted < 2) {
    n += 1;
    const d = new Date();
    d.setDate(d.getDate() + n);
    if (d.getDay() !== 0 && d.getDay() !== 6) counted += 1;
  }
  return n;
}

async function add(request: APIRequestContext, data: Record<string, unknown>) {
  const made = await request.post('/api/events', { data });
  expect(made.status(), await made.text()).toBe(201);
  return made.json();
}

async function myDay(page: import('@playwright/test').Page) {
  await page.goto('/tasks/my-day');
  await expect(page.getByRole('heading', { name: 'My Day' })).toBeVisible();
}

test('the agenda lists the window, in order, with Prep on a Project only', async ({ page, request }) => {
  const stamp = Date.now();
  const project = await createProject(request, `${PREFIX}${stamp} project`);
  const area = await createNode(request, `${PREFIX}${stamp} area`, { node_type: 'area' });
  const last = lastOffset();

  await add(request, { title: `${MARK} call ${stamp}`, on_day: localISO(0), at_time: '23:59', node_id: project.id, label: 'call' });
  await add(request, { title: `${MARK} all day ${stamp}`, on_day: localISO(0), node_id: area.id });
  await add(request, { title: `${MARK} private ${stamp}`, on_day: localISO(last) });
  await add(request, { title: `${MARK} too late ${stamp}`, on_day: localISO(last + 1) });
  await add(request, { title: `${MARK} yesterday ${stamp}`, on_day: localISO(-1) });

  await myDay(page);
  const agenda = page.getByTestId('agenda');
  await expect(agenda).toBeVisible();
  const ours = agenda.getByTestId('agenda-event').filter({ hasText: String(stamp) });
  await expect(ours).toHaveCount(3);

  const today = agenda.locator(`[data-testid="agenda-day"][data-date="${localISO(0)}"]`);
  await expect(today.getByRole('heading', { name: 'Today' })).toBeVisible();
  const todays = today.getByTestId('agenda-event').filter({ hasText: String(stamp) });
  await expect(todays.nth(0)).toContainText('all day');
  await expect(todays.nth(1)).toContainText('call');
  await expect(todays.nth(1).getByTestId('agenda-time')).toHaveText('23:59');
  await expect(todays.nth(1).getByTestId('agenda-label')).toHaveText('call');

  // Prep on the Project's event, not on the Area's or the private one.
  await expect(todays.nth(1).getByTestId('agenda-prep')).toHaveAttribute('href', `/nodes/${project.id}/prep`);
  await expect(todays.nth(0).getByTestId('agenda-prep')).toHaveCount(0);
  await expect(todays.nth(0).getByTestId('agenda-node')).toHaveText(area.title);
  const priv = ours.filter({ hasText: 'private' });
  await expect(priv.getByTestId('agenda-prep')).toHaveCount(0);
  await expect(priv.getByTestId('agenda-node')).toHaveCount(0);
  await expect(agenda.locator(`[data-date="${localISO(last)}"]`)).toBeVisible();

  // One click to the prep sheet.
  await todays.nth(1).getByTestId('agenda-prep').click();
  await expect(page).toHaveURL(new RegExp(`/nodes/${project.id}/prep$`));
});

// #457: once a Project's call has taken place, Prep becomes Debrief.
// 00:00 today has always passed; 23:59 (almost) never has.
test('a call that has taken place offers its debrief instead of Prep', async ({ page, request }) => {
  const stamp = Date.now();
  const project = await createProject(request, `${PREFIX}${stamp} project`);
  await add(request, { title: `${MARK} early ${stamp}`, on_day: localISO(0), at_time: '00:00', node_id: project.id });
  await add(request, { title: `${MARK} late ${stamp}`, on_day: localISO(0), at_time: '23:59', node_id: project.id });

  await myDay(page);
  const ours = page.getByTestId('agenda').getByTestId('agenda-event').filter({ hasText: String(stamp) });
  const early = ours.filter({ hasText: 'early' });
  const late = ours.filter({ hasText: 'late' });
  await expect(early.getByTestId('agenda-prep')).toHaveCount(0);
  await expect(late.getByTestId('agenda-debrief')).toHaveCount(0);
  await expect(late.getByTestId('agenda-prep')).toBeVisible();
  await early.getByTestId('agenda-debrief').click();
  await expect(page.getByRole('dialog', { name: 'Debrief' }).getByRole('heading')).toContainText(
    `Debrief: ${MARK} early ${stamp}`,
  );
});

const isEvents = (url: URL) => url.pathname === '/api/events';

test('the agenda is absent when the window is empty, and a failed read says so', async ({ page }) => {
  // Fake an empty window, so other specs' events can't fill it.
  const empty = (route: import('@playwright/test').Route) =>
    route.fulfill({ json: { events: [], more: false, may_add: true } });
  await page.route(isEvents, empty);
  await myDay(page);
  await page.waitForLoadState('networkidle');
  await expect(page.getByTestId('agenda')).toHaveCount(0);
  await page.unroute(isEvents, empty);

  const failed = (route: import('@playwright/test').Route) => route.fulfill({ status: 500, body: '' });
  await page.route(isEvents, failed);
  await myDay(page);
  await expect(page.getByTestId('agenda').getByRole('alert')).toBeVisible();
  // The tasks below are untouched.
  await expect(page.getByTestId('zone-today')).toBeVisible();
  await page.unroute(isEvents, failed);
});
