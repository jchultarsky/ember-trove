import {
  test,
  expect,
  createNode,
  createProject,
  addTask,
  shareNode,
  localISO,
  deleteNodesByPrefix,
  type APIRequestContext,
  type Page,
} from './fixtures';

/**
 * The Calendar (S11b, #383; ONTOLOGY §11): a view over events, task due
 * dates and birthdays. Its day composer (#234) makes a task, an event or a
 * capture, by an explicit choice (owner decision, 2026-11-30).
 */

const MARK = 'e2e cal';
const NODE_PREFIX = 'e2e cal node ';

type Listed = { id: string; title: string; on_day: string; at_time: string | null; node_id: string | null };
type Person = { id: string; display_name: string };

async function eventsOf(who: APIRequestContext): Promise<Listed[]> {
  const resp = await who.get(`/api/events?from=${localISO(-40)}&to=${localISO(80)}`);
  expect(resp.ok()).toBeTruthy();
  return (await resp.json()).events;
}

/** Everything this spec makes, for one identity: a retry starts clean. */
async function wipe(who: APIRequestContext) {
  for (const e of await eventsOf(who)) {
    if (e.title.includes(MARK)) await who.delete(`/api/events/${e.id}`);
  }
  const people: Person[] = await (await who.post('/api/people/search', { data: { q: MARK, limit: 500 } })).json();
  for (const p of people) await who.delete(`/api/people/${p.id}`);
  const captures: { id: string; body: string }[] = await (await who.get('/api/captures')).json();
  for (const c of captures) if (c.body.includes(MARK)) await who.delete(`/api/captures/${c.id}`);
  await deleteNodesByPrefix(who, NODE_PREFIX);
}

test.beforeEach(async ({ request }) => {
  await wipe(request);
});

test.afterEach(async ({ request }) => {
  await wipe(request);
});

const cellOf = (page: Page, day: string) => page.locator(`[data-date="${day}"]`);

/** Opens today's composer and returns it with its title box. */
async function compose(page: Page) {
  await page.goto('/tasks/calendar');
  await expect(page.locator('main')).toBeVisible();
  await cellOf(page, localISO(0)).click({ position: { x: 4, y: 4 } });
  const composer = page.getByTestId('calendar-composer');
  await expect(composer).toBeVisible();
  return { composer, title: composer.getByRole('textbox', { name: 'Title' }) };
}

test('the composer: a task goes to its Project, due that day, and needs one', async ({ page, request }) => {
  const stamp = Date.now();
  const title = `${MARK} task ${stamp}`;
  const project = await createProject(request, `${NODE_PREFIX}project ${stamp}`);
  const { composer, title: input } = await compose(page);
  // Task is the choice it opens on.
  await expect(composer.getByRole('radio', { name: 'Task' })).toHaveAttribute('aria-checked', 'true');
  await input.fill(title);

  // With no Project it says why, and makes nothing.
  await input.press('Enter');
  await expect(composer.getByRole('alert')).toContainText('A task needs a Project');
  await expect(composer).toBeVisible();

  const picker = composer.getByRole('combobox', { name: 'Project…' });
  await picker.fill(`${NODE_PREFIX}project ${stamp}`);
  await page.getByRole('option', { name: new RegExp(`project ${stamp}`) }).click();
  // What was typed is still there.
  await expect(input).toHaveValue(title);
  await composer.getByRole('button', { name: 'Add' }).click();

  await expect(page.locator('[role="status"]').getByText(/Task added to/)).toBeVisible();
  await expect(composer).toBeHidden();
  await expect(cellOf(page, localISO(0)).getByTestId('calendar-task').filter({ hasText: title })).toBeVisible();
  const tasks: { title: string; due_date: string }[] = await (await request.get(`/api/nodes/${project.id}/tasks`)).json();
  expect(tasks.find((t) => t.title === title)?.due_date).toBe(localISO(0));
});

test('the composer: an event on that day, with a time, on no node or on a Project', async ({ page, request }) => {
  const stamp = Date.now();
  const project = await createProject(request, `${NODE_PREFIX}project ${stamp}`);
  const priv = `${MARK} dentist ${stamp}`;
  const shared = `${MARK} launch ${stamp}`;

  // On no node, with a time.
  let { composer, title } = await compose(page);
  await composer.getByRole('radio', { name: 'Event' }).click();
  await title.fill(priv);
  await composer.getByTestId('composer-time').fill('09:05');
  await title.press('Enter');
  await expect(page.locator('[role="status"]').getByText(/Event added for/)).toBeVisible();
  const cell = cellOf(page, localISO(0));
  const chip = cell.getByTestId('calendar-event').filter({ hasText: priv });
  await expect(chip).toHaveText(new RegExp(`09:05 ${priv}`));
  // An event on no node is changed on the Events page.
  await expect(chip).toHaveAttribute('href', '/events');

  // On a Project, with no time. A corner of the day: its middle is a chip.
  await cell.click({ position: { x: 4, y: 4 } });
  composer = page.getByTestId('calendar-composer');
  title = composer.getByRole('textbox', { name: 'Title' });
  await composer.getByRole('radio', { name: 'Event' }).click();
  await title.fill(shared);
  const picker = composer.getByRole('combobox', { name: 'A Project or an Area (optional)…' });
  await picker.fill(`${NODE_PREFIX}project ${stamp}`);
  await page.getByRole('option', { name: new RegExp(`project ${stamp}`) }).click();
  await composer.getByRole('button', { name: 'Add' }).click();
  await expect(composer).toBeHidden();
  const onNode = cell.getByTestId('calendar-event').filter({ hasText: shared });
  await expect(onNode).toHaveAttribute('href', `/nodes/${project.id}`);

  const made = (await eventsOf(request)).filter((e) => e.title.includes(`${stamp}`));
  expect(made.map((e) => [e.title, e.on_day, e.at_time, e.node_id]).sort()).toEqual(
    [
      [priv, localISO(0), '09:05:00', null],
      [shared, localISO(0), null, project.id],
    ].sort(),
  );

  // The chip is a link: it opens the event's place and not the composer.
  await onNode.click();
  await expect(page).toHaveURL(new RegExp(`/nodes/${project.id}$`));
});

test('the composer: a capture is led by the date', async ({ page, request }) => {
  const title = `${MARK} capture ${Date.now()}`;
  const { composer, title: input } = await compose(page);
  await composer.getByRole('radio', { name: 'Capture' }).click();
  await input.fill(title);
  await input.press('Enter');

  await expect(page.locator('[role="status"]').getByText(/Added to Captures, dated/)).toBeVisible();
  const captures: { id: string; body: string }[] = await (await request.get('/api/captures')).json();
  const made = captures.find((c) => c.body.endsWith(`: ${title}`));
  expect(made?.body).toMatch(/^(Mon|Tue|Wed|Thu|Fri|Sat|Sun) \d{1,2} [A-Z][a-z]{2}: /);
});

test('the composer: Escape and Cancel make nothing, and a second click keeps what was typed', async ({
  page,
  request,
}) => {
  const typed = `${MARK} never ${Date.now()}`;
  const { composer, title } = await compose(page);
  await title.fill(typed);
  // Clicking the same day again is not a new composer.
  await cellOf(page, localISO(0)).click({ position: { x: 4, y: 4 } });
  await expect(title).toHaveValue(typed);
  await composer.getByRole('radio', { name: 'Capture' }).click();
  await title.press('Escape');
  await expect(composer).toBeHidden();
  await expect(cellOf(page, localISO(0))).toBeFocused();

  await cellOf(page, localISO(0)).click({ position: { x: 4, y: 4 } });
  // A fresh one: nothing of the last is in it.
  await expect(page.getByTestId('calendar-composer').getByRole('textbox', { name: 'Title' })).toHaveValue('');
  await page.getByTestId('calendar-composer').getByRole('button', { name: 'Cancel' }).click();
  await expect(page.getByTestId('calendar-composer')).toBeHidden();

  const captures = await (await request.get('/api/captures')).json();
  expect(captures.some((c: { body: string }) => c.body.includes(typed))).toBe(false);
  expect((await eventsOf(request)).some((e) => e.title.includes(typed))).toBe(false);
});

test('a day shows birthdays, then events by time, then tasks due', async ({ page, request }) => {
  const stamp = Date.now();
  const today = new Date();
  const project = await createProject(request, `${NODE_PREFIX}project ${stamp}`);
  const person: Person = await (
    await request.post('/api/people', {
      data: {
        display_name: `${MARK} Ada ${stamp}`,
        birthday: { month: today.getMonth() + 1, day: today.getDate(), year: today.getFullYear() - 40 },
      },
    })
  ).json();
  for (const [title, at_time] of [
    [`${MARK} late ${stamp}`, '17:00:00'],
    [`${MARK} all day ${stamp}`, null],
    [`${MARK} early ${stamp}`, '08:30:00'],
  ]) {
    const made = await request.post('/api/events', { data: { title, on_day: localISO(0), at_time } });
    expect(made.status()).toBe(201);
  }
  await addTask(request, project.id, { title: `${MARK} pay ${stamp}`, due_date: localISO(0) });

  await page.goto('/tasks/calendar');
  const cell = cellOf(page, localISO(0));
  const birthday = cell.getByTestId('calendar-birthday').filter({ hasText: `${stamp}` });
  await expect(birthday).toHaveText(new RegExp(`${MARK} Ada ${stamp} turns 40`));
  // Told apart without colour: each kind says what it is.
  await expect(birthday).toHaveAttribute('aria-label', /^Birthday: /);
  await expect(cell.getByTestId('calendar-event').first()).toHaveAttribute('aria-label', /^Event: /);

  // In order, among this test's own.
  const order = await cell
    .locator('[data-testid="calendar-birthday"], [data-testid="calendar-event"], [data-testid="calendar-task"]')
    .filter({ hasText: `${stamp}` })
    .allInnerTexts();
  expect(order.map((t) => t.replace(/^(cake|event)\s*/, '').trim())).toEqual([
    `${MARK} Ada ${stamp} turns 40`,
    `${MARK} all day ${stamp}`,
    `08:30 ${MARK} early ${stamp}`,
    `17:00 ${MARK} late ${stamp}`,
    `${MARK} pay ${stamp}`,
  ]);

  // A birthday opens the person, and is no event anywhere.
  expect((await eventsOf(request)).some((e) => e.title.includes('Ada'))).toBe(false);
  await birthday.click();
  await expect(page).toHaveURL(new RegExp(`/people/${person.id}$`));
});

test('a task due on a shared Project is on its viewer’s calendar, as its events are', async ({
  page,
  request,
  otherRequest,
}) => {
  const stamp = Date.now();
  const project = await createProject(request, `${NODE_PREFIX}shared ${stamp}`);
  await addTask(request, project.id, { title: `${MARK} shared due ${stamp}`, due_date: localISO(0) });
  const now = new Date();
  const month = `/api/calendar?year=${now.getFullYear()}&month=${now.getMonth() + 1}`;
  const titles = async () =>
    ((await (await otherRequest.get(month)).json()) as { title: string }[]).map((t) => t.title);

  // Not shared: not theirs to see.
  expect(await titles()).not.toContain(`${MARK} shared due ${stamp}`);
  await shareNode(request, project.id, 'e2e-other-user', 'viewer');
  expect(await titles()).toContain(`${MARK} shared due ${stamp}`);

  await page.setExtraHTTPHeaders({ 'x-e2e-subject': 'other' });
  try {
    await page.goto('/tasks/calendar');
    const chip = cellOf(page, localISO(0))
      .getByTestId('calendar-task')
      .filter({ hasText: `${stamp}` });
    await expect(chip).toHaveText(`${MARK} shared due ${stamp}`);
    // It opens the Project, which they may read.
    await chip.click();
    await expect(page).toHaveURL(new RegExp(`/nodes/${project.id}$`));
  } finally {
    await page.setExtraHTTPHeaders({});
  }
});

test('a read that failed says so for its own kind, and the rest stays on screen', async ({ page, request }) => {
  const stamp = Date.now();
  const project = await createProject(request, `${NODE_PREFIX}project ${stamp}`);
  const task = `${MARK} still here ${stamp}`;
  await addTask(request, project.id, { title: task, due_date: localISO(0) });
  const event = `${MARK} hidden by the failure ${stamp}`;
  expect((await request.post('/api/events', { data: { title: event, on_day: localISO(0) } })).status()).toBe(201);

  let fail = true;
  await page.route(
    (url) => url.pathname === '/api/events',
    (route) => (fail && route.request().method() === 'GET' ? route.fulfill({ status: 500, body: '{}' }) : route.fallback()),
  );
  await page.goto('/tasks/calendar');
  const cell = cellOf(page, localISO(0));
  const failed = page.getByTestId('load-error');
  await expect(failed).toHaveCount(1);
  await expect(failed).toContainText('this calendar’s events');
  // The tasks are there all the same.
  await expect(cell.getByTestId('calendar-task').filter({ hasText: task })).toBeVisible();
  await expect(cell.getByTestId('calendar-event')).toHaveCount(0);

  fail = false;
  await failed.getByRole('button').click();
  await expect(page.getByTestId('load-error')).toHaveCount(0);
  await expect(cell.getByTestId('calendar-event').filter({ hasText: event })).toBeVisible();
  await page.unroute((url) => url.pathname === '/api/events');
});

test('an event of the month after shows there, and the days keep to the phone’s width', async ({ page, request }) => {
  const stamp = Date.now();
  const title = `${MARK} next month ${stamp}`;
  // Some day of the next month: the second grid shows it.
  const now = new Date();
  const next = new Date(now.getFullYear(), now.getMonth() + 1, 15);
  const day = `${next.getFullYear()}-${String(next.getMonth() + 1).padStart(2, '0')}-15`;
  expect((await request.post('/api/events', { data: { title, on_day: day } })).status()).toBe(201);
  const article = await createNode(request, `${NODE_PREFIX}article ${stamp}`);
  expect(article.id).toBeTruthy();

  await page.setViewportSize({ width: 375, height: 812 });
  await page.goto('/tasks/calendar');
  await expect(cellOf(page, day).getByTestId('calendar-event').filter({ hasText: title })).toBeVisible();
  // The open composer does not push the page sideways either.
  await cellOf(page, localISO(0)).click({ position: { x: 3, y: 3 } });
  const composer = page.getByTestId('calendar-composer');
  await expect(composer).toBeVisible();
  await composer.getByRole('radio', { name: 'Event' }).click();
  const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  expect(overflow).toBeLessThanOrEqual(0);
  // The choice is not cut off inside its own box.
  const kinds = composer.getByTestId('compose-kind');
  expect(await kinds.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
});
